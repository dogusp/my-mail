//! The hub over a real store, with fake mailboxes.

use serde_json::{Value, json};
use tokio::task::JoinHandle;
use wiremock::{Mock, MockServer, ResponseTemplate, matchers};

use my_mail_model::{AccountId, Timestamp};

use super::*;
use crate::Events;
use crate::ParentWindow;
use crate::reading::ProblemReason;
use crate::reading::tests::{Desk, Fake, Tokens, add_account, error, graph};

const PATIENCE: Duration = Duration::from_secs(20);
const SETTING: &str = "/mailboxSettings/automaticRepliesSetting";
const PATCH: &str = "PATCH /mailboxSettings";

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
    hub: JoinHandle<()>,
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
        let fake = Fake::default();
        let server = MockServer::start().await;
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
        let (inputs, events, hub) = start(&store, &server, &mailboxes, &network, &desk);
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
            hub,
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
        self.send(RepliesCommand::Edit { account, form });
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
) -> Running {
    let (tx, rx) = mpsc::unbounded_channel();
    let opened = open(Parts {
        store: store.clone(),
        clients: Clients::new(graph(server)),
        mailboxes: mailboxes.subscribe(),
        network: network.subscribe(),
        desktop: desk.clone(),
        pace: Pace {
            every: Duration::from_hours(1),
            again: Duration::from_millis(200),
        },
        events: EventSink::new(tx),
    });
    (opened.inputs, Events::new(rx), tokio::spawn(opened.run))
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
    bench.keeps(&setting(
        "scheduled",
        "2090-01-01T00:00:00",
        "2091-01-01T00:00:00",
    ));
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
    // What was not touched goes back as it was.
    assert_eq!(sent["externalReplyMessage"], "<p>Others</p>");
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
    assert_eq!(bench.sent()["status"], "disabled");
    assert_eq!(bench.on(|_| true).await, []);
    bench.keeps(&always());
    bench.send(RepliesCommand::UndoTurnOff { account });
    assert_eq!(bench.on(|_| true).await.len(), 1);
    let sent = bench.sent();
    assert_eq!(
        (&sent["status"], &sent["internalReplyMessage"]),
        (&json!("alwaysEnabled"), &json!("<p>Colleagues</p>"))
    );
    // There is nothing left to undo.
    let asked = bench.fake.asked(PATCH);
    bench.send(RepliesCommand::UndoTurnOff { account });
    bench.send(RepliesCommand::Query);
    bench.on(|_| true).await;
    assert_eq!(bench.fake.asked(PATCH), asked);
}

#[tokio::test]
async fn the_reminder_goes_when_the_time_is_over() {
    let end = Timestamp::now().unix_millis() + 5000;
    let end = jiff::Timestamp::from_millisecond(end).unwrap();
    let end = end.strftime("%Y-%m-%dT%H:%M:%S").to_string();
    let mut bench = Bench::new(&setting("scheduled", "2020-01-01T00:00:00", &end)).await;
    let on = bench.on(|on| !on.is_empty()).await;
    assert!(on[0].until.is_some());
    bench.on(<[_]>::is_empty).await;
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
    let outlook = RepliesCommand::OpenOutlook { account, window };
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
