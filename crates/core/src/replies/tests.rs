//! The hub over a real store, with fake mailboxes.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use my_mail_auth::AccessToken;
use my_mail_graph::{AccessTokens, TokenProblem, TokenUnavailable};
use serde_json::{Value, json};
use tokio::task::JoinHandle;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

use my_mail_model::{AccountId, Timestamp};

use super::*;
use crate::Events;
use crate::ParentWindow;
use crate::reading::ProblemReason;
use crate::reading::tests::{Desk, Fake, Tokens, add_account, error, graph};
use crate::test_server::own_server;

const PATIENCE: Duration = Duration::from_secs(20);
const SETTING: &str = "/mailboxSettings/automaticRepliesSetting";
const PATCH: &str = "PATCH /mailboxSettings";

/// Only a failure asks again on its own, and nothing is given up before a test does.
const PACE: Pace = Pace {
    every: Duration::from_hours(1),
    again: Duration::from_millis(200),
    read_last: PATIENCE,
    send_last: PATIENCE,
};

/// Longer than any test waits.
const NEVER: Duration = Duration::from_mins(10);

struct Bench {
    fake: Fake,
    server: MockServer,
    store: Store,
    account: AccountId,
    mailboxes: watch::Sender<Mailboxes<Tokens>>,
    network: watch::Sender<Connectivity>,
    desk: Desk,
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    pace: Pace,
    hub: JoinHandle<()>,
    /// The form as the page has it.
    shown: std::sync::Mutex<Option<RepliesForm>>,
    _dir: tempfile::TempDir,
}

type Running = (mpsc::UnboundedSender<Input>, Events, JoinHandle<()>);

fn setting(status: &str, from: &str, until: &str) -> Value {
    json!({
        "status": status,
        "externalAudience": "all",
        "scheduledStartDateTime": {"dateTime": from, "timeZone": "UTC"},
        "scheduledEndDateTime": {"dateTime": until, "timeZone": "UTC"},
        "internalReplyMessage": "<p>Colleagues</p>",
        "externalReplyMessage": "<p>Others</p>",
    })
}

fn off() -> Value {
    setting("disabled", "2020-01-01T00:00:00", "2020-01-02T00:00:00")
}

fn always() -> Value {
    setting(
        "alwaysEnabled",
        "2020-01-01T00:00:00",
        "2020-01-02T00:00:00",
    )
}

impl Bench {
    async fn new(at_microsoft: &Value) -> Self {
        Self::at_pace(at_microsoft, PACE).await
    }

    async fn at_pace(at_microsoft: &Value, pace: Pace) -> Self {
        let fake = Fake::default();
        let server = own_server().await;
        Mock::given(matchers::any())
            .respond_with(fake.clone())
            .mount(&server)
            .await;
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(dir.path().join("data")).await.unwrap();
        let account = add_account(&store, 1).await;
        fake.json(SETTING, at_microsoft);
        fake.json(
            "/mailboxSettings/timeZone",
            &json!({"value": "Turkey Standard Time"}),
        );
        let mailboxes = watch::Sender::new(vec![(account, Tokens::default())]);
        let network = watch::Sender::new(Connectivity::Online);
        let desk = Desk::default();
        let (inputs, events, hub) = start(&store, &server, &mailboxes, &network, &desk, pace);
        Self {
            fake,
            server,
            store,
            account,
            mailboxes,
            network,
            desk,
            inputs,
            events,
            pace,
            hub,
            shown: std::sync::Mutex::default(),
            _dir: dir,
        }
    }

    async fn restart(&mut self) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        done.await.unwrap();
        (&mut self.hub).await.unwrap();
        (self.inputs, self.events, self.hub) = start(
            &self.store,
            &self.server,
            &self.mailboxes,
            &self.network,
            &self.desk,
            self.pace,
        );
    }

    fn send(&self, command: RepliesCommand) {
        self.inputs.send(Input::Command(command)).unwrap();
    }

    async fn find<T>(&mut self, wanted: impl Fn(RepliesEvent) -> Option<T>) -> T {
        loop {
            let event = tokio::time::timeout(PATIENCE, self.events.recv()).await;
            match event.expect("an event in time").unwrap() {
                Event::Replies(event) => {
                    if let RepliesEvent::Page(page) = &event
                        && let Some(form) = &page.form
                    {
                        self.shown.lock().unwrap().replace(form.clone());
                    }
                    if let Some(found) = wanted(event) {
                        return found;
                    }
                }
                other => panic!("{other:?}"),
            }
        }
    }

    async fn page(&mut self, wanted: impl Fn(&RepliesPage) -> bool) -> RepliesPage {
        self.find(|event| match event {
            RepliesEvent::Page(page) if wanted(&page) => Some(*page),
            _ => None,
        })
        .await
    }

    async fn current(&mut self) -> RepliesPage {
        self.page(|page| page.state == RepliesState::Current && !page.saving)
            .await
    }

    async fn on(&mut self, wanted: impl Fn(&[ReminderOf]) -> bool) -> Vec<ReminderOf> {
        self.find(|event| match event {
            RepliesEvent::On(on) if wanted(&on) => Some(on),
            _ => None,
        })
        .await
    }

    fn open(&self) {
        let account = self.account;
        self.send(RepliesCommand::Open { account });
    }

    fn edit(&self, form: &RepliesForm) {
        let (account, form) = (self.account, form.clone());
        let before = self.shown.lock().unwrap().replace(form.clone());
        let before = before.expect("a page with a form was told");
        self.send(RepliesCommand::Edit {
            account,
            before,
            form,
        });
    }

    fn save(&self) {
        let account = self.account;
        self.send(RepliesCommand::Save { account });
    }

    /// The server keeps `setting` from the next change on, whatever is asked.
    fn keeps(&self, setting: &Value) {
        let answer = json!({ "automaticRepliesSetting": setting });
        let answer = ResponseTemplate::new(200).set_body_json(answer);
        self.fake.serve("PATCH", "/mailboxSettings", answer);
        self.fake.json(SETTING, setting);
    }

    /// The server takes the question for `path` and keeps the answer to itself.
    fn silent(&self, method: &str, path: &str) {
        let answer = ResponseTemplate::new(200).set_delay(NEVER);
        self.fake.serve(method, path, answer);
    }

    async fn asked(&self, wanted: &str, times: usize) {
        let asked = async {
            while self.fake.asked(wanted) < times {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        tokio::time::timeout(PATIENCE, asked)
            .await
            .expect("it is asked");
    }

    fn sent(&self) -> Value {
        let sent = self.fake.sent(PATCH);
        sent.last().unwrap()["automaticRepliesSetting"].clone()
    }
}

fn start(
    store: &Store,
    server: &MockServer,
    mailboxes: &watch::Sender<Mailboxes<Tokens>>,
    network: &watch::Sender<Connectivity>,
    desk: &Desk,
    pace: Pace,
) -> Running {
    let (parts, events) = parts(store, server, mailboxes, network, desk, pace);
    let opened = open(parts);
    (opened.inputs, events, tokio::spawn(opened.run))
}

fn parts<M: Mailbox>(
    store: &Store,
    server: &MockServer,
    mailboxes: &watch::Sender<Mailboxes<M>>,
    network: &watch::Sender<Connectivity>,
    desk: &Desk,
    pace: Pace,
) -> (Parts<M, Desk>, Events) {
    let (tx, rx) = mpsc::unbounded_channel();
    let parts = Parts {
        store: store.clone(),
        clients: Clients::new(graph(server), store.clone()),
        mailboxes: mailboxes.subscribe(),
        network: network.subscribe(),
        desktop: desk.clone(),
        pace,
        events: EventSink::new(tx),
    };
    (parts, Events::new(rx))
}

#[tokio::test]
async fn they_are_turned_on_with_dates_and_texts() {
    let mut bench = Bench::new(&off()).await;
    assert_eq!(bench.on(|_| true).await, []);
    bench.open();
    let page = bench.current().await;
    assert_eq!(
        (page.on, page.changed, page.one_text),
        (RepliesOn::Off, false, false)
    );
    let mut form = page.form.unwrap();
    assert!(form.organisation.contains("Colleagues") && form.everyone_else.contains("Others"));
    form.mode = RepliesMode::Between;
    (form.zone, form.outside) = ("Europe/Istanbul".to_owned(), Outside::Contacts);
    form.from.year = 2090;
    form.until.year = 2091;
    form.organisation = "<p>Away</p>".to_owned();
    bench.edit(&form);
    let changed = bench.page(|page| page.changed).await;
    assert_eq!(changed.revision, page.revision, "the editor has it already");
    assert_eq!(changed.form.as_ref(), Some(&form));
    let mut kept = setting("scheduled", "2090-01-01T00:00:00", "2091-01-01T00:00:00");
    kept["externalAudience"] = json!("contactsOnly");
    bench.keeps(&kept);
    bench.save();
    let saved = bench.page(|page| !page.changed && !page.saving).await;
    assert!(matches!(saved.on, RepliesOn::Scheduled { .. }), "{saved:?}");
    assert_eq!(
        saved.form.unwrap().zone,
        "Europe/Istanbul",
        "the zone that was chosen"
    );
    let sent = bench.sent();
    assert_eq!(
        (&sent["status"], &sent["externalAudience"]),
        (&json!("scheduled"), &json!("contactsOnly"))
    );
    assert_eq!(sent["scheduledStartDateTime"]["timeZone"], "UTC");
    assert!(
        sent["internalReplyMessage"]
            .as_str()
            .unwrap()
            .contains("Away")
    );
    // What was not touched does not go along: another device may have changed it.
    assert_eq!(sent.get("externalReplyMessage"), None);
}

#[tokio::test]
async fn mistakes_are_said_and_nothing_is_sent() {
    let mut bench = Bench::new(&off()).await;
    bench.open();
    let mut form = bench.current().await.form.unwrap();
    form.mode = RepliesMode::Between;
    form.until = form.from;
    bench.edit(&form);
    bench.save();
    let page = bench.page(|page| page.mistake.is_some()).await;
    assert_eq!(page.mistake, Some(RepliesMistake::EndBeforeStart));
    (form.from.year, form.until.year) = (2001, 2002);
    bench.edit(&form);
    assert_eq!(
        bench.page(|page| page.mistake.is_none()).await.mistake,
        None
    );
    bench.save();
    let page = bench.page(|page| page.mistake.is_some()).await;
    assert_eq!(page.mistake, Some(RepliesMistake::Over));
    form.zone = "Nowhere".to_owned();
    bench.edit(&form);
    bench.save();
    let page = bench.page(|page| page.problem.is_some()).await;
    assert_eq!(page.problem.unwrap().reason, ProblemReason::Unexpected);
    assert_eq!(bench.fake.asked(PATCH), 0);
}

#[tokio::test]
async fn what_is_not_saved_survives_a_restart_and_can_be_discarded() {
    let mut bench = Bench::new(&off()).await;
    bench.open();
    let page = bench.current().await;
    let mut form = page.form.clone().unwrap();
    form.mode = RepliesMode::On;
    bench.edit(&form);
    bench.page(|page| page.changed).await;
    bench.restart().await;
    bench.open();
    let again = bench.current().await;
    assert!(again.changed);
    assert_eq!(again.form, Some(form));
    let account = bench.account;
    bench.send(RepliesCommand::Discard { account });
    let back = bench.page(|page| !page.changed).await;
    assert_eq!(back.form.unwrap().mode, RepliesMode::Off);
    assert_ne!(back.revision, again.revision, "the editor loads it");
    // Changing it back by hand is no change either.
    let mut form = page.form.unwrap();
    form.outside = Outside::Nobody;
    bench.edit(&form);
    bench.page(|page| page.changed).await;
    form.outside = Outside::Anyone;
    bench.edit(&form);
    bench.page(|page| !page.changed).await;
}

#[tokio::test]
async fn a_failed_save_keeps_the_form_and_can_be_repeated() {
    let mut bench = Bench::new(&off()).await;
    bench.open();
    let mut form = bench.current().await.form.unwrap();
    form.mode = RepliesMode::On;
    bench.edit(&form);
    let refused = error(400, "ErrorInvalidRequest");
    bench.fake.serve("PATCH", "/mailboxSettings", refused);
    bench.save();
    let page = bench.page(|page| page.problem.is_some()).await;
    assert_eq!((page.on, page.changed), (RepliesOn::Off, true));
    let mut kept = always();
    kept["externalAudience"] = json!("none");
    bench.keeps(&kept);
    let account = bench.account;
    bench.send(RepliesCommand::TryAgain { account });
    let page = bench.page(|page| !page.changed && !page.saving).await;
    assert_eq!(page.problem, None);
    assert!(page.outside_refused, "the organisation left the others out");
    assert!(matches!(page.on, RepliesOn::On { since: Some(_) }));
}

#[tokio::test]
async fn offline_they_are_shown_as_they_were() {
    let mut bench = Bench::new(&always()).await;
    bench.open();
    bench.current().await;
    bench.network.send_replace(Connectivity::Offline);
    let page = bench.page(|page| page.state != RepliesState::Current).await;
    assert!(matches!(page.state, RepliesState::AsOf { .. }), "{page:?}");
    assert!(page.form.is_some());
    // The same after a restart.
    bench.restart().await;
    let account = bench.account;
    let until = None;
    assert_eq!(bench.on(|_| true).await, [ReminderOf { account, until }]);
    bench.open();
    let page = bench.page(|_| true).await;
    assert!(matches!(page.state, RepliesState::AsOf { .. }), "{page:?}");
    let asked = bench.fake.asked(&format!("GET {SETTING}"));
    bench.network.send_replace(Connectivity::Online);
    bench.current().await;
    assert!(bench.fake.asked(&format!("GET {SETTING}")) > asked);
}

#[tokio::test]
async fn offline_what_was_never_read_is_not_made_up() {
    let mut bench = Bench::new(&always()).await;
    let account = add_account(&bench.store, 2).await;
    bench.network.send_replace(Connectivity::Offline);
    bench
        .mailboxes
        .send_modify(|mailboxes| mailboxes.push((account, Tokens::default())));
    loop {
        // The hub hears of the account in its own time.
        bench.send(RepliesCommand::Open { account });
        let page = bench.page(|_| true).await;
        match page.state {
            RepliesState::Unavailable(problem) if problem.reason == ProblemReason::Offline => {
                assert_eq!(page.form, None);
                break;
            }
            RepliesState::Unavailable(_) => tokio::task::yield_now().await,
            other => panic!("{other:?}"),
        }
    }
    bench.network.send_replace(Connectivity::Online);
    bench.current().await;
}

#[tokio::test]
async fn what_cannot_be_read_is_never_an_empty_form() {
    let mut bench = Bench::new(&off()).await;
    bench
        .fake
        .serve("GET", SETTING, error(500, "InternalServerError"));
    bench.open();
    let failed = |page: &RepliesPage| matches!(page.state, RepliesState::Unavailable(_));
    let page = bench.page(failed).await;
    assert_eq!(page.form, None);
    bench
        .fake
        .serve("GET", SETTING, error(403, "ErrorAccessDenied"));
    let account = bench.account;
    bench.send(RepliesCommand::TryAgain { account });
    let page = bench
        .page(|page| page.state == RepliesState::NotAllowed)
        .await;
    assert_eq!(page.form, None);
    bench.fake.json(
        SETTING,
        &setting("scheduled", "2090-01-01T00:00:00", "2091-01-01T00:00:00"),
    );
    bench.send(RepliesCommand::TryAgain { account });
    bench.current().await;
}

#[tokio::test]
async fn the_reminder_turns_them_off_and_undo_brings_them_back() {
    let mut bench = Bench::new(&always()).await;
    let account = bench.account;
    let until = None;
    assert_eq!(
        bench.on(|on| !on.is_empty()).await,
        [ReminderOf { account, until }]
    );
    bench.fake.serve(
        "PATCH",
        "/mailboxSettings",
        error(400, "ErrorInvalidRequest"),
    );
    bench.send(RepliesCommand::TurnOff { account });
    let failed = |event| matches!(event, RepliesEvent::TurnOffFailed { .. }).then_some(());
    bench.find(failed).await;
    bench.keeps(&off());
    bench.send(RepliesCommand::TurnOff { account });
    let turned_off = |event| matches!(event, RepliesEvent::TurnedOff { .. }).then_some(());
    bench.find(turned_off).await;
    assert_eq!(bench.sent(), json!({"status": "disabled"}));
    assert_eq!(bench.on(|_| true).await, []);
    bench.keeps(&always());
    bench.send(RepliesCommand::UndoTurnOff { account });
    assert_eq!(bench.on(|_| true).await.len(), 1);
    assert_eq!(bench.sent(), json!({"status": "alwaysEnabled"}));
    // There is nothing left to undo.
    let asked = bench.fake.asked(PATCH);
    bench.send(RepliesCommand::UndoTurnOff { account });
    bench.send(RepliesCommand::Query);
    bench.on(|_| true).await;
    assert_eq!(bench.fake.asked(PATCH), asked);
}

#[tokio::test]
async fn the_reminder_goes_when_the_time_is_over() {
    // On a busy machine the first may be over before it is read.
    for left in [5000, 15_000] {
        let end = Timestamp::now().unix_millis() + left;
        let end = jiff::Timestamp::from_millisecond(end).unwrap();
        let end = end.strftime("%Y-%m-%dT%H:%M:%S").to_string();
        let mut bench = Bench::new(&setting("scheduled", "2020-01-01T00:00:00", &end)).await;
        bench.asked(&format!("GET {SETTING}"), 1).await;
        bench.open();
        bench.current().await;
        bench.send(RepliesCommand::Query);
        let on = bench.on(|_| true).await;
        if on.is_empty() {
            continue;
        }
        assert!(on[0].until.is_some());
        bench.on(<[_]>::is_empty).await;
        return;
    }
    panic!("the time was over before it was read, twice");
}

#[tokio::test]
async fn zones_are_found_and_outlook_opens() {
    let mut bench = Bench::new(&off()).await;
    bench.open();
    bench.current().await;
    let text = String::new();
    bench.send(RepliesCommand::FindZone { text });
    let zones = |event| match event {
        RepliesEvent::Zones(zones) => Some(zones),
        _ => None,
    };
    let found = bench.find(zones).await;
    let own = found.iter().find(|zone| zone.is_mailboxes).unwrap();
    assert_eq!(
        (own.id.as_str(), own.city.as_str()),
        ("Europe/Istanbul", "Istanbul")
    );
    let (account, window) = (bench.account, ParentWindow::none());
    let outlook = RepliesCommand::OpenOnTheWeb { account, window };
    bench.send(outlook.clone());
    *bench.desk.refuses.lock().unwrap() = Some(2);
    bench.send(outlook);
    let failed = |event| match event {
        RepliesEvent::LinkFailed { url } => Some(url),
        _ => None,
    };
    let url = bench.find(failed).await;
    assert!(url.starts_with("https://outlook.office.com/"));
}

#[test]
fn each_provider_has_a_page_of_its_own() {
    use my_mail_model::AccountKind;
    for (kind, host) in [
        (AccountKind::WorkOrSchool, "https://outlook.office.com/"),
        (AccountKind::Personal, "https://outlook.live.com/"),
        (AccountKind::Gmail, "https://mail.google.com/"),
        (AccountKind::GoogleWorkspace, "https://mail.google.com/"),
    ] {
        assert!(hub::page_on_the_web(kind).starts_with(host), "{kind:?}");
    }
}

#[tokio::test]
async fn an_account_that_goes_takes_its_reminder_along() {
    let mut bench = Bench::new(&always()).await;
    bench.on(|on| !on.is_empty()).await;
    bench.open();
    bench.current().await;
    bench.mailboxes.send_replace(Vec::new());
    assert_eq!(bench.on(|_| true).await, []);
    bench.open();
    let page = bench.page(|_| true).await;
    assert!(matches!(page.state, RepliesState::Unavailable(_)));
}

// ----- The page never waits for ever -----

fn failed(page: &RepliesPage, reason: ProblemReason) -> bool {
    matches!(&page.state, RepliesState::Unavailable(problem) if problem.reason == reason)
}

#[tokio::test]
async fn a_question_without_an_answer_ends_and_can_be_asked_again() {
    let timing = Pace {
        again: NEVER,
        read_last: Duration::from_millis(300),
        ..PACE
    };
    let mut bench = Bench::at_pace(&off(), timing).await;
    bench.silent("GET", SETTING);
    bench.open();
    bench
        .page(|page| failed(page, ProblemReason::NoAnswer))
        .await;
    bench.fake.json(SETTING, &off());
    let account = bench.account;
    bench.send(RepliesCommand::TryAgain { account });
    bench.current().await;
}

#[tokio::test]
async fn a_change_without_an_answer_ends_and_what_is_true_is_read() {
    let timing = Pace {
        send_last: Duration::from_millis(300),
        ..PACE
    };
    let mut bench = Bench::at_pace(&off(), timing).await;
    bench.open();
    let mut form = bench.current().await.form.unwrap();
    form.mode = RepliesMode::On;
    bench.edit(&form);
    bench.silent("PATCH", "/mailboxSettings");
    bench.save();
    let told = bench.page(|page| page.problem.is_some()).await;
    assert_eq!(told.problem.unwrap().reason, ProblemReason::NoAnswer);
    assert!(told.changed && !told.saving, "it can be tried again");
    bench.asked(&format!("GET {SETTING}"), 2).await;
}

#[tokio::test]
async fn the_page_does_not_wait_for_the_time_zone() {
    let mut bench = Bench::new(&off()).await;
    bench.silent("GET", "/mailboxSettings/timeZone");
    // The first reading may have had the zone already.
    bench.restart().await;
    bench.open();
    // Much sooner than the question for the zone ends.
    bench.current().await;
}

#[tokio::test]
async fn an_account_that_goes_while_the_page_waits_is_told_and_comes_back() {
    let mut bench = Bench::new(&off()).await;
    bench.silent("GET", SETTING);
    bench.open();
    bench.page(|page| page.state == RepliesState::Loading).await;
    bench.mailboxes.send_replace(Vec::new());
    bench
        .page(|page| failed(page, ProblemReason::SignInAgain))
        .await;
    bench.fake.json(SETTING, &off());
    let mailboxes = vec![(bench.account, Tokens::default())];
    bench.mailboxes.send_replace(mailboxes);
    // Nobody asked for the page again.
    bench.current().await;
}

#[tokio::test]
async fn a_page_opened_before_its_account_is_here_is_told_when_it_comes() {
    let mut bench = Bench::new(&off()).await;
    let account = add_account(&bench.store, 2).await;
    bench.send(RepliesCommand::Open { account });
    bench
        .page(|page| failed(page, ProblemReason::SignInAgain))
        .await;
    let come = (account, Tokens::default());
    bench.mailboxes.send_modify(|here| here.push(come));
    assert_eq!(bench.current().await.account, account);
}

#[tokio::test]
async fn a_new_sign_in_or_connection_asks_again_what_hangs() {
    let mut bench = Bench::new(&off()).await;
    bench.silent("GET", SETTING);
    bench.open();
    let asked = format!("GET {SETTING}");
    bench.asked(&asked, 1).await;
    let mailboxes = vec![(bench.account, Tokens::default())];
    bench.mailboxes.send_replace(mailboxes);
    bench.asked(&asked, 2).await;
    bench.network.send_replace(Connectivity::Offline);
    bench
        .page(|page| failed(page, ProblemReason::Offline))
        .await;
    bench.fake.json(SETTING, &off());
    bench.network.send_replace(Connectivity::Online);
    bench.current().await;
}

#[tokio::test]
async fn a_page_opened_during_a_save_that_fails_offline_is_told() {
    let mut bench = Bench::new(&off()).await;
    bench.open();
    let mut form = bench.current().await.form.unwrap();
    form.mode = RepliesMode::On;
    bench.edit(&form);
    bench.page(|page| page.changed).await;
    let tokens = bench.mailboxes.borrow()[0].1.clone();
    tokens.problem(Some(TokenProblem::Offline));
    bench.save();
    bench.open();
    let page = bench
        .page(|page| page.problem.is_some() && page.state != RepliesState::Loading)
        .await;
    assert!(matches!(page.state, RepliesState::AsOf { .. }), "{page:?}");
}

/// The connection went and came back between two looks of the hub.
#[tokio::test]
async fn a_lost_connection_that_only_a_question_saw_is_made_up_for() {
    let bench = Bench::new(&off()).await;
    let (parts, mut events) = parts(
        &bench.store,
        &bench.server,
        &bench.mailboxes,
        &bench.network,
        &bench.desk,
        PACE,
    );
    let mut hub = hub::Hub::new(parts);
    bench.network.send_replace(Connectivity::Offline);
    let account = bench.account;
    hub.follow_accounts().await;
    // The round at the start.
    hub.read_all();
    hub.command(RepliesCommand::Open { account }).await;
    bench.network.send_replace(Connectivity::Online);
    let (_inputs, receiver) = mpsc::unbounded_channel();
    let running = tokio::spawn(hub.run(receiver));
    let current = async {
        loop {
            if let Some(Event::Replies(RepliesEvent::Page(page))) = events.recv().await
                && page.state == RepliesState::Current
            {
                return;
            }
        }
    };
    tokio::time::timeout(PATIENCE, current)
        .await
        .expect("they are read");
    running.abort();
}

/// Tokens that break the request while `broken` is set.
#[derive(Clone)]
struct Breaking {
    tokens: Tokens,
    broken: Arc<AtomicBool>,
}

impl AccessTokens for Breaking {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        assert!(!self.broken.load(Ordering::SeqCst), "synthetic");
        self.tokens.access_token()
    }

    fn reject(&self, refused: &AccessToken) -> impl Future<Output = ()> + Send {
        self.tokens.reject(refused)
    }
}

impl Mailbox for Breaking {
    fn is_same(&self, other: &Self) -> bool {
        self.tokens.is_same(&other.tokens)
    }

    fn refused(&self, claims: Option<String>) {
        self.tokens.refused(claims);
    }
}

#[tokio::test]
async fn a_request_that_breaks_off_is_told() {
    let bench = Bench::new(&always()).await;
    let broken = Arc::new(AtomicBool::new(true));
    let breaking = Breaking {
        tokens: Tokens::default(),
        broken: Arc::clone(&broken),
    };
    let account = bench.account;
    let mailboxes = watch::Sender::new(vec![(account, breaking)]);
    let (parts, mut events) = parts(
        &bench.store,
        &bench.server,
        &mailboxes,
        &bench.network,
        &bench.desk,
        PACE,
    );
    let (inputs, receiver) = mpsc::unbounded_channel();
    let running = tokio::spawn(hub::Hub::new(parts).run(receiver));
    let mut until = async |wanted: &dyn Fn(&RepliesEvent) -> bool| {
        let found = async {
            loop {
                if let Some(Event::Replies(event)) = events.recv().await
                    && wanted(&event)
                {
                    return;
                }
            }
        };
        tokio::time::timeout(PATIENCE, found)
            .await
            .expect("it is told");
    };
    let command = |command| inputs.send(Input::Command(command)).unwrap();
    command(RepliesCommand::Open { account });
    until(&|event| {
        matches!(event, RepliesEvent::Page(page) if failed(page, ProblemReason::Unexpected))
    })
    .await;
    broken.store(false, Ordering::SeqCst);
    command(RepliesCommand::TryAgain { account });
    until(
        &|event| matches!(event, RepliesEvent::Page(page) if page.state == RepliesState::Current),
    )
    .await;
    broken.store(true, Ordering::SeqCst);
    command(RepliesCommand::TurnOff { account });
    // The question what became of it breaks off as well.
    until(&|event| matches!(event, RepliesEvent::Unsure { off: true, .. })).await;
    broken.store(false, Ordering::SeqCst);
    command(RepliesCommand::TryAgain { account });
    until(&|event| matches!(event, RepliesEvent::TurnOffFailed { .. })).await;
    running.abort();
}

// ----- What became of a change nobody answered -----

/// Nothing that is sent is answered in time.
const NO_ANSWER: Pace = Pace {
    send_last: Duration::from_millis(300),
    ..PACE
};

/// As Exchange gives a text back.
fn rewritten(text: &str) -> String {
    format!(
        "<html>\r\n<head>\r\n<meta http-equiv=\"Content-Type\" content=\"text/html; charset=utf-8\">\r\n\
         </head>\r\n<body>\r\n<div style=\"font-size:12pt\">{text}</div>\r\n</body>\r\n</html>\r\n"
    )
}

impl Bench {
    /// The next events about the result of a change, until `last` is told.
    async fn until(&mut self, last: impl Fn(&RepliesEvent) -> bool) -> Vec<RepliesEvent> {
        let told = std::cell::RefCell::new(Vec::new());
        self.find(|event| {
            let found = last(&event);
            told.borrow_mut().push(event);
            found.then_some(())
        })
        .await;
        told.into_inner()
    }

    async fn turned_on_in_the_form(&mut self) -> RepliesForm {
        self.open();
        let mut form = self.current().await.form.unwrap();
        form.mode = RepliesMode::Between;
        form.zone = "Europe/Istanbul".to_owned();
        (form.from.year, form.until.year) = (2090, 2091);
        form.organisation = "<p>Away until <b>Monday</b></p>".to_owned();
        self.edit(&form);
        self.page(|page| page.changed).await;
        form
    }
}

fn is_failure(event: &RepliesEvent) -> bool {
    match event {
        RepliesEvent::Page(page) => page.problem.is_some(),
        RepliesEvent::TurnOffFailed { .. } | RepliesEvent::UndoFailed { .. } => true,
        _ => false,
    }
}

#[tokio::test]
async fn a_save_that_arrived_without_an_answer_is_saved() {
    let mut bench = Bench::at_pace(&off(), NO_ANSWER).await;
    bench.turned_on_in_the_form().await;
    bench.silent("PATCH", "/mailboxSettings");
    bench.save();
    bench.asked(PATCH, 1).await;
    // It is made, and written in the server's way.
    let sent = bench.sent();
    let time = |end: &str| {
        let time = sent[end]["dateTime"].as_str().unwrap();
        time.split('.').next().unwrap().to_owned() + ".0000000"
    };
    let (from, until) = (time("scheduledStartDateTime"), time("scheduledEndDateTime"));
    let mut stored = setting("scheduled", &from, &until);
    stored["internalReplyMessage"] = json!(rewritten("Away\r\n until <b>Monday</b>"));
    stored["externalReplyMessage"] = json!(rewritten("Others"));
    bench.fake.json(SETTING, &stored);
    let told = bench
        .until(|event| {
            matches!(event, RepliesEvent::Page(page)
                if !page.changed && !page.saving && !page.in_doubt)
        })
        .await;
    assert!(!told.iter().any(is_failure), "{told:?}");
    let Some(RepliesEvent::Page(page)) = told.last() else {
        panic!("a page");
    };
    assert!(matches!(page.on, RepliesOn::Scheduled { .. }), "{page:?}");
    assert_eq!(page.form.as_ref().unwrap().zone, "Europe/Istanbul");
    // Nothing is left to send again.
    let asked = bench.fake.asked(&format!("GET {SETTING}"));
    let account = bench.account;
    bench.send(RepliesCommand::TryAgain { account });
    bench.asked(&format!("GET {SETTING}"), asked + 1).await;
    assert_eq!(bench.fake.asked(PATCH), 1);
}

#[tokio::test]
async fn a_change_is_in_doubt_until_it_is_read_what_became_of_it() {
    let timing = Pace {
        again: NEVER,
        read_last: Duration::from_secs(1),
        ..NO_ANSWER
    };
    let mut bench = Bench::at_pace(&off(), timing).await;
    let form = bench.turned_on_in_the_form().await;
    bench.silent("PATCH", "/mailboxSettings");
    bench.silent("GET", SETTING);
    bench.save();
    let page = bench.page(|page| page.in_doubt).await;
    assert_eq!((page.saving, page.problem), (false, None));
    assert_eq!(page.form, Some(form), "the text stays");
    // The reading ends without an answer too: still nobody knows.
    let asked = bench.fake.asked(&format!("GET {SETTING}"));
    tokio::time::sleep(Duration::from_millis(1300)).await;
    bench.fake.json(SETTING, &off());
    let account = bench.account;
    bench.send(RepliesCommand::TryAgain { account });
    let told = bench
        .until(|event| matches!(event, RepliesEvent::Page(page) if !page.in_doubt))
        .await;
    let Some(RepliesEvent::Page(page)) = told.last() else {
        panic!("a page");
    };
    let reason = page.problem.as_ref().map(|problem| problem.reason);
    assert_eq!(reason, Some(ProblemReason::NoAnswer));
    assert!(page.changed);
    assert_eq!(
        bench.fake.asked(PATCH),
        1,
        "it was looked for, not sent again"
    );
    assert!(bench.fake.asked(&format!("GET {SETTING}")) > asked);
}

#[tokio::test]
async fn a_change_the_server_makes_late_is_found_all_the_same() {
    let mut bench = Bench::at_pace(&off(), NO_ANSWER).await;
    bench.open();
    let mut form = bench.current().await.form.unwrap();
    form.mode = RepliesMode::On;
    bench.edit(&form);
    bench.silent("PATCH", "/mailboxSettings");
    bench.save();
    bench.page(|page| page.problem.is_some()).await;
    bench.fake.json(SETTING, &always());
    let page = bench.page(|page| page.problem.is_none()).await;
    assert!(!page.changed && matches!(page.on, RepliesOn::On { .. }));
}

#[tokio::test]
async fn turning_off_and_its_undo_that_arrived_without_an_answer_are_told_as_done() {
    let mut bench = Bench::at_pace(&always(), NO_ANSWER).await;
    bench.on(|on| !on.is_empty()).await;
    let account = bench.account;
    bench.silent("PATCH", "/mailboxSettings");
    bench.send(RepliesCommand::TurnOff { account });
    bench.asked(PATCH, 1).await;
    bench.fake.json(SETTING, &off());
    let told = bench
        .until(|event| is_failure(event) || matches!(event, RepliesEvent::TurnedOff { .. }))
        .await;
    assert!(!told.iter().any(is_failure), "{told:?}");
    // Undo knows what to bring back.
    bench.send(RepliesCommand::UndoTurnOff { account });
    bench.asked(PATCH, 2).await;
    assert_eq!(bench.sent()["status"], "alwaysEnabled");
    bench.fake.json(SETTING, &always());
    let told = bench
        .until(|event| is_failure(event) || matches!(event, RepliesEvent::On(on) if !on.is_empty()))
        .await;
    assert!(!told.iter().any(is_failure), "{told:?}");
}

#[tokio::test]
async fn turning_off_that_nobody_can_look_for_is_not_called_failed() {
    let timing = Pace {
        read_last: Duration::from_millis(300),
        ..NO_ANSWER
    };
    let mut bench = Bench::at_pace(&always(), timing).await;
    bench.on(|on| !on.is_empty()).await;
    let account = bench.account;
    bench.silent("PATCH", "/mailboxSettings");
    bench.silent("GET", SETTING);
    bench.send(RepliesCommand::TurnOff { account });
    let told = bench
        .until(|event| is_failure(event) || matches!(event, RepliesEvent::Unsure { .. }))
        .await;
    assert_eq!(told, [RepliesEvent::Unsure { account, off: true }]);
    // It is looked for again without being asked to, and told once it is known.
    bench.fake.json(SETTING, &always());
    let failed = |event: &RepliesEvent| matches!(event, RepliesEvent::TurnOffFailed { .. });
    let told = bench.until(failed).await;
    assert_eq!(told.len(), 1, "{told:?}");
}

/// A server that failed may have made the change before it did.
#[tokio::test]
async fn a_failed_server_leaves_open_what_a_refusal_does_not() {
    let mut bench = Bench::new(&always()).await;
    bench.on(|on| !on.is_empty()).await;
    let account = bench.account;
    let broken = error(500, "InternalServerError");
    bench.fake.serve("PATCH", "/mailboxSettings", broken);
    bench.fake.json(SETTING, &off());
    bench.send(RepliesCommand::TurnOff { account });
    let told = bench
        .until(|event| is_failure(event) || matches!(event, RepliesEvent::TurnedOff { .. }))
        .await;
    assert!(!told.iter().any(is_failure), "{told:?}");
}

#[tokio::test]
async fn a_failed_reading_beside_the_writing_leaves_the_form() {
    let timing = Pace {
        every: Duration::from_millis(150),
        ..PACE
    };
    let mut bench = Bench::at_pace(&off(), timing).await;
    bench.open();
    let mut form = bench.current().await.form.unwrap();
    bench
        .fake
        .serve("GET", SETTING, error(500, "InternalServerError"));
    form.organisation = "<p>Half a sen</p>".to_owned();
    bench.edit(&form);
    bench.page(|page| page.changed).await;
    let question = format!("GET {SETTING}");
    let asked = bench.fake.asked(&question);
    bench.asked(&question, asked + 4).await;
    form.organisation = "<p>Half a sentence</p>".to_owned();
    bench.edit(&form);
    let wanted = form.clone();
    let told = bench
        .until(|event| {
            matches!(event, RepliesEvent::Page(page)
                if page.state != RepliesState::Current || page.form.as_ref() == Some(&wanted))
        })
        .await;
    let Some(RepliesEvent::Page(page)) = told.last() else {
        panic!("a page");
    };
    assert_eq!(page.state, RepliesState::Current);
}

/// Tokens that come only when they are let through.
#[derive(Clone)]
struct Held {
    tokens: Tokens,
    gate: Arc<tokio::sync::Semaphore>,
    waiting: Arc<AtomicBool>,
}

impl AccessTokens for Held {
    fn access_token(&self) -> impl Future<Output = Result<AccessToken, TokenUnavailable>> + Send {
        let own = self.clone();
        async move {
            own.waiting
                .store(own.gate.available_permits() == 0, Ordering::SeqCst);
            let _passed = own.gate.acquire().await.unwrap();
            own.tokens.access_token().await
        }
    }

    fn reject(&self, refused: &AccessToken) -> impl Future<Output = ()> + Send {
        self.tokens.reject(refused)
    }
}

impl Mailbox for Held {
    fn is_same(&self, other: &Self) -> bool {
        self.tokens.is_same(&other.tokens)
    }

    fn refused(&self, claims: Option<String>) {
        self.tokens.refused(claims);
    }
}

/// A save is on its way and never answered, and another waits for it.
async fn one_save_waits_for_another() -> (Bench, RepliesForm) {
    let mut bench = Bench::at_pace(
        &off(),
        Pace {
            send_last: Duration::from_secs(1),
            ..PACE
        },
    )
    .await;
    let mut form = bench.turned_on_in_the_form().await;
    bench.silent("PATCH", "/mailboxSettings");
    bench.save();
    bench.asked(PATCH, 1).await;
    form.organisation = "<p>The second text</p>".to_owned();
    bench.edit(&form);
    bench.save();
    (bench, form)
}

#[tokio::test]
async fn discard_ends_a_save_that_waits() {
    let (mut bench, _) = one_save_waits_for_another().await;
    let account = bench.account;
    bench.send(RepliesCommand::Discard { account });
    bench.page(|page| !page.saving && !page.in_doubt).await;
    assert_eq!(bench.fake.asked(PATCH), 1);
}

#[tokio::test]
async fn what_waits_when_my_mail_quits_is_kept_and_not_sent() {
    let (mut bench, _) = one_save_waits_for_another().await;
    bench.restart().await;
    assert_eq!(bench.fake.asked(PATCH), 1);
    bench.open();
    let page = bench.current().await;
    assert!(page.changed && !page.saving);
    let text = page.form.unwrap().organisation;
    assert!(text.contains("The second text"), "{text}");
}

#[tokio::test]
async fn nothing_is_sent_for_an_account_that_was_removed() {
    let bench = Bench::new(&always()).await;
    let held = Held {
        tokens: Tokens::default(),
        gate: Arc::new(tokio::sync::Semaphore::new(1)),
        waiting: Arc::default(),
    };
    let account = bench.account;
    let mailboxes = watch::Sender::new(vec![(account, held.clone())]);
    let (parts, mut events) = parts(
        &bench.store,
        &bench.server,
        &mailboxes,
        &bench.network,
        &bench.desk,
        PACE,
    );
    let (inputs, receiver) = mpsc::unbounded_channel();
    let running = tokio::spawn(hub::Hub::new(parts).run(receiver));
    let mut on = async |wanted: bool| {
        let told = async {
            loop {
                if let Some(Event::Replies(RepliesEvent::On(on))) = events.recv().await
                    && on.is_empty() != wanted
                {
                    return;
                }
            }
        };
        tokio::time::timeout(PATIENCE, told).await.expect("told");
    };
    on(true).await;
    bench.asked(&format!("GET {SETTING}"), 2).await;
    let gate = held.gate.acquire().await.unwrap();
    inputs
        .send(Input::Command(RepliesCommand::TurnOff { account }))
        .unwrap();
    while !held.waiting.load(Ordering::SeqCst) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    mailboxes.send_replace(Vec::new());
    on(false).await;
    drop(gate);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(bench.fake.asked(PATCH), 0);
    running.abort();
}

// ----- What the user did last wins -----

#[derive(Debug, Clone, Copy, PartialEq)]
enum Asked {
    Save,
    TurnOff,
    Undo,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Ends {
    /// No answer, and no reading either: nobody knows.
    Unknown,
    /// No answer, and a reading that shows what was there before.
    Lost,
    Refused,
}

const ASKED: [Asked; 3] = [Asked::Save, Asked::TurnOff, Asked::Undo];
const ENDS: [Ends; 3] = [Ends::Unknown, Ends::Lost, Ends::Refused];

impl Asked {
    /// How the server sees it.
    fn status(self) -> &'static str {
        match self {
            Self::Save => "scheduled",
            Self::TurnOff => "disabled",
            Self::Undo => "alwaysEnabled",
        }
    }
}

impl Bench {
    fn ask(&self, asked: Asked) {
        let account = self.account;
        self.send(match asked {
            Asked::Save => RepliesCommand::Save { account },
            Asked::TurnOff => RepliesCommand::TurnOff { account },
            Asked::Undo => RepliesCommand::UndoTurnOff { account },
        });
    }

    fn end_with(&self, ends: Ends) {
        if ends == Ends::Unknown {
            self.silent("GET", SETTING);
        } else {
            self.fake.json(SETTING, &off());
        }
        if ends == Ends::Refused {
            let refused = error(400, "ErrorInvalidRequest");
            self.fake.serve("PATCH", "/mailboxSettings", refused);
        } else {
            self.silent("PATCH", "/mailboxSettings");
        }
    }

    /// What was sent since the first `before` changes.
    fn statuses(&self, before: usize) -> Vec<String> {
        let sent = self.fake.sent(PATCH);
        let status = |sent: &Value| sent["automaticRepliesSetting"]["status"].clone();
        let sent = sent[before..].iter().map(status);
        sent.map(|status| status.as_str().unwrap().to_owned())
            .collect()
    }
}

/// They were turned off, which can be undone, and the page has a form that is not saved. Then `first` is asked
/// for and `second`, after the first ended or (`at_once`) before, and then "Try again" or "Look again".
async fn two_wishes(first: (Asked, Ends), second: (Asked, Ends), at_once: bool) {
    let case = format!("{first:?}, then {second:?}, at once: {at_once}");
    let pace = Pace {
        again: NEVER,
        read_last: Duration::from_millis(400),
        send_last: Duration::from_millis(400),
        ..PACE
    };
    let over = Duration::from_millis(1200);
    let mut bench = Bench::at_pace(
        &always(),
        Pace {
            read_last: PATIENCE,
            ..pace
        },
    )
    .await;
    bench.on(|on| !on.is_empty()).await;
    bench.keeps(&off());
    bench.pace = pace;
    bench.ask(Asked::TurnOff);
    bench.asked(PATCH, 1).await;
    bench.on(<[_]>::is_empty).await;
    // A new run with the short times; what Undo brings back is kept over it.
    bench.restart().await;
    bench.turned_on_in_the_form().await;
    let before = bench.fake.asked(PATCH);
    bench.end_with(first.1);
    bench.ask(first.0);
    bench.asked(PATCH, before + 1).await;
    if !at_once {
        tokio::time::sleep(over).await;
    }
    bench.end_with(second.1);
    bench.ask(second.0);
    // The same again is what is on its way already.
    let one = at_once && first.0 == second.0;
    let mut wanted = vec![first.0.status()];
    if !one {
        wanted.push(second.0.status());
    }
    // A busy machine takes its time; after that, nothing more may come.
    bench.asked(PATCH, before + wanted.len()).await;
    tokio::time::sleep(over + if at_once { over } else { Duration::ZERO }).await;
    assert_eq!(bench.statuses(before), wanted, "{case}");
    let account = bench.account;
    bench.send(RepliesCommand::TryAgain { account });
    // A save that failed for sure is sent again when the user says so; nothing else ever is.
    let how = second.1;
    if second.0 == Asked::Save && how != Ends::Unknown {
        wanted.push(second.0.status());
        bench.asked(PATCH, before + wanted.len()).await;
    }
    tokio::time::sleep(over).await;
    assert_eq!(bench.statuses(before), wanted, "{case}, and tried again");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_asked_for_last_is_what_is_sent() {
    let mut cases = Vec::new();
    for first in ASKED {
        for ends in ENDS {
            for second in ASKED {
                for second_ends in ENDS {
                    cases.push(((first, ends), (second, second_ends), false));
                }
            }
            if ends != Ends::Refused {
                for second in ASKED {
                    cases.push(((first, ends), (second, ends), true));
                }
            }
        }
    }
    for some in cases.chunks(25) {
        let mut running = tokio::task::JoinSet::new();
        for (first, second, at_once) in some.iter().copied() {
            running.spawn(two_wishes(first, second, at_once));
        }
        while let Some(done) = running.join_next().await {
            done.unwrap();
        }
    }
}

#[tokio::test]
async fn words_the_server_changed_are_not_called_a_failed_save() {
    let mut bench = Bench::at_pace(&off(), NO_ANSWER).await;
    bench.open();
    let mut form = bench.current().await.form.unwrap();
    form.mode = RepliesMode::On;
    form.organisation = "<p>Away (c) 2026</p>".to_owned();
    bench.edit(&form);
    bench.silent("PATCH", "/mailboxSettings");
    let mut stored = always();
    stored["internalReplyMessage"] = json!(rewritten("Away \u{a9} 2026"));
    bench.fake.json(SETTING, &stored);
    let question = format!("GET {SETTING}");
    let asked = bench.fake.asked(&question);
    bench.save();
    // Both looks say the same.
    bench.asked(&question, asked + 2).await;
    let account = bench.account;
    bench.send(RepliesCommand::TryAgain { account });
    let told = bench
        .until(|event| {
            matches!(event, RepliesEvent::Page(page)
                if matches!(page.on, RepliesOn::On { .. }))
        })
        .await;
    assert!(!told.iter().any(is_failure), "{told:?}");
    let Some(RepliesEvent::Page(page)) = told.last() else {
        panic!("a page");
    };
    assert!(page.in_doubt && page.changed);
    assert_eq!(page.form, Some(form), "the text stays");
    // The user takes what is there.
    bench.send(RepliesCommand::Discard { account });
    let page = bench.page(|page| !page.in_doubt).await;
    assert!(!page.changed && page.problem.is_none());
    assert_eq!(bench.fake.asked(PATCH), 1);
}
