use my_mail_model::{AccountKind, CalendarCall, CalendarWork, EmailAddress, IdentityKey, Rgb};
use my_mail_store::{ItemCall, ItemsAdded, NewItemChange};
use wiremock::ResponseTemplate;

use super::*;
use crate::calendar::{
    Colleague, FormValue, ListAct, ListAnswer, ListedCalendar, OpenedCalendar, Removal, SharedAct,
    SharedAnswer, SharedCannot, SharingAccount,
};
use crate::mail::tests::fake::FakeGraph;

const LENA: &str = "lena@example.com";
const BEN: &str = "ben@example.com";
pub(super) const WORK: &str = "00000000-0000-0000-0000-0000000000aa";
/// Microsoft's directory of all personal accounts.
pub(super) const HOME: &str = "9188040d-6c67-4c5b-b112-36a304b66dad";
pub(super) const GRANTED: &str = "Calendars.ReadWrite.Shared";

fn address(who: &str) -> EmailAddress {
    who.parse().unwrap()
}

fn opens(account: AccountId, who: &str, name: &str) -> SharedAct {
    SharedAct::Open {
        account,
        who: address(who),
        name: name.to_owned(),
        only_busy: false,
    }
}

fn opens_busy(account: AccountId, who: &str, name: &str) -> SharedAct {
    SharedAct::Open {
        account,
        who: address(who),
        name: name.to_owned(),
        only_busy: true,
    }
}

const fn cannot(why: SharedCannot) -> SharedAnswer {
    SharedAnswer::Cannot(why)
}

/// Lena shares her calendar, which has one event on Tuesday.
fn lena_shares(fake: &FakeGraph, can_edit: bool) {
    let at = |hour: &str| json!({"dateTime": format!("2026-12-22T{hour}:00"), "timeZone": "Europe/Berlin"});
    let event = json!({"subject": "her review", "start": at("09:30"), "end": at("10:00")});
    let mut mailbox = fake.mailbox();
    let book = mailbox.calendar();
    book.add_colleague(LENA, can_edit);
    book.put(&format!("c-of-{LENA}"), &event);
}

/// Lena lets it be seen when she is busy: on Tuesday from half past two on.
fn lena_is_busy(fake: &FakeGraph) {
    let (from, until) = (local("2026-12-22T14:30"), local("2026-12-22T15:00"));
    let busy = (from.unix_millis(), until.unix_millis(), "busy".to_owned());
    let mut mailbox = fake.mailbox();
    mailbox.calendar().busy.insert(LENA.to_owned(), vec![busy]);
}

/// Her events can't be read any more.
fn lena_stops(fake: &FakeGraph) {
    let mut mailbox = fake.mailbox();
    mailbox.calendar().closed.insert(format!("c-of-{LENA}"));
}

/// Her calendar in the list.
fn hers(all: &[ListedCalendar]) -> Option<&ListedCalendar> {
    all.iter().find(|one| one.is_opened)
}

impl Bench {
    /// One account at Microsoft, in this directory, that granted this.
    pub(super) async fn at_microsoft(fake: &FakeGraph, tenant: &str, granted: &str) -> Self {
        // It has calendars, also without an event.
        fake.mailbox().calendar();
        let bench = Self::with(Vec::new(), |_| {}, fake.config()).await;
        bench.joins(1, tenant, granted, Where::Microsoft).await;
        bench
    }

    /// Another account at Microsoft, whose calendars are at `place`.
    async fn joins(&self, number: u8, tenant: &str, granted: &str, place: Where) -> AccountId {
        let key = IdentityKey {
            tenant_id: tenant.parse().unwrap(),
            object_id: format!("00000000-0000-0000-0000-00000000000{number}")
                .parse()
                .unwrap(),
        };
        let new = NewAccount {
            permissions: Permissions::new(granted),
            ..NewAccount::microsoft(
                key,
                address(&format!("me{number}@example.com")),
                DisplayName::new("Test Person"),
                AppRegistration::MyMail,
            )
        };
        let id = self.store.add_account(new).await.unwrap().id;
        self.mailboxes
            .send_modify(|all| all.push((id, Tokens::at(place))));
        id
    }

    fn asks_shared(&mut self, act: SharedAct) -> u64 {
        self.request += 1;
        self.send(CalendarCommand::Shared {
            request: self.request,
            act,
        });
        self.request
    }

    /// The next answer about colleagues' calendars.
    async fn shared_answer(&mut self) -> (u64, SharedAnswer) {
        let answered = async {
            loop {
                if let CalendarEvent::Shared { request, answer } = self.event().await {
                    return (request, answer);
                }
            }
        };
        let answered = tokio::time::timeout(PATIENCE, answered).await;
        answered.expect("it is answered")
    }

    async fn shares(&mut self, act: SharedAct) -> SharedAnswer {
        let asked = self.asks_shared(act);
        let (request, answer) = self.shared_answer().await;
        assert_eq!(request, asked);
        answer
    }

    async fn opened_shared(&mut self, act: SharedAct) -> OpenedCalendar {
        match self.shares(act).await {
            SharedAnswer::Opened(opened) => opened,
            other => panic!("{other:?}"),
        }
    }

    /// How many calendars the store has.
    async fn stored_calendars(&self) -> usize {
        self.store.calendars().await.unwrap().len()
    }
}

/// Waits until the server was asked `times` times about Lena.
async fn is_asked(fake: &FakeGraph, times: usize) {
    let asked = async {
        while fake.mailbox().asked("/users/lena") < times {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let asked = tokio::time::timeout(PATIENCE, asked).await;
    asked.expect("the server is asked");
}

#[tokio::test]
async fn a_colleagues_calendar_is_opened_read_and_taken_back() {
    let fake = FakeGraph::start().await;
    lena_shares(&fake, false);
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    let account = bench.account(0);
    bench.show(View::Day, Goal::Today);
    bench.has(&[]).await;
    bench.settle().await;

    let opened = bench.opened_shared(opens(account, LENA, "Lena Vogt")).await;
    // The server says no name, so the one that was suggested stands there.
    assert_eq!(opened.name, "Lena Vogt");
    assert!(!opened.can_change && !opened.replaces);
    let listed = bench.listed(|all| hers(all).is_some()).await;
    let theirs = hers(&listed).unwrap();
    let colleague = Colleague {
        who: address(LENA),
        only_busy: false,
    };
    assert_eq!(theirs.id, opened.calendar);
    assert_eq!(theirs.colleague.as_ref(), Some(&colleague));
    assert!(!theirs.is_closed && !theirs.is_hidden && !theirs.rights.add);
    assert_eq!(theirs.offers.delete, Removal::FromList);
    let own = listed.iter().find(|one| one.is_main).unwrap();
    assert_ne!(own.look, theirs.look);
    assert_eq!(own.colleague, None);
    bench.has(&["her review"]).await;
    bench.settle().await;

    let back = SharedAct::TakeBack {
        calendar: opened.calendar,
    };
    assert_eq!(bench.shares(back.clone()).await, SharedAnswer::TakenBack);
    bench.has(&[]).await;
    assert_eq!(bench.shares(back).await, cannot(SharedCannot::Gone));
    // The user's own is none that was opened.
    let own = SharedAct::TakeBack { calendar: own.id };
    let answer = bench.shares(own).await;
    assert_eq!(answer, cannot(SharedCannot::NotOffered));
    assert_eq!(bench.stored_calendars().await, 1);
    bench.stop().await;
}

#[tokio::test]
async fn a_calendar_the_user_may_write_into_says_so() {
    let fake = FakeGraph::start().await;
    lena_shares(&fake, true);
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    let account = bench.account(0);
    // Also while the calendar is not on the screen.
    let opened = bench.opened_shared(opens(account, LENA, "")).await;
    assert!(opened.can_change);
    assert_eq!(opened.name, LENA, "nobody knows her name");
    bench.stop().await;
}

/// Nobody attaches files to events in a colleague's calendar, whatever else may be written there.
#[tokio::test]
async fn an_event_in_a_colleagues_calendar_takes_no_files() {
    let fake = FakeGraph::start().await;
    lena_shares(&fake, true);
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    let account = bench.account(0);
    let hers = bench.opened_shared(opens(account, LENA, "")).await.calendar;
    bench.show(View::Day, Goal::Today);
    bench.has(&["her review"]).await;
    bench.opens_new(1);
    let own = bench.form(1, |shown| shown.offers.is_known).await;
    assert!(own.offers.files && own.calendar != Some(hers));
    bench.sets(1, FormValue::Calendar(hers));
    let shown = bench.form(1, |shown| shown.calendar == Some(hers)).await;
    assert!(shown.offers.is_known && !shown.offers.files);
    bench.stop().await;
}

/// Of an event of which only the time is known that is said, for the window it would have.
#[tokio::test]
async fn an_event_says_when_only_its_time_is_known() {
    let fake = FakeGraph::start().await;
    lena_is_busy(&fake);
    fake.mailbox().calendar().put(
        "c-main",
        &json!({
            "subject": "my own",
            "start": {"dateTime": "2026-12-22T09:30:00", "timeZone": "Europe/Berlin"},
            "end": {"dateTime": "2026-12-22T10:00:00", "timeZone": "Europe/Berlin"},
        }),
    );
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    let account = bench.account(0);
    bench.opened_shared(opens_busy(account, LENA, "Lena")).await;
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["my own", ""]).await;
    for (title, is_only_busy) in [("my own", false), ("", true)] {
        let key = Some(super::acting::key(&view, title));
        bench.looks_at(1, key);
        let details = bench.details(1, |details| details.event.title.as_str() == title);
        assert_eq!(details.await.is_only_busy, is_only_busy, "{title}");
    }
    bench.stop().await;
}

/// The permission is asked for only when it is used: without it nothing is sent. Once the account signed in for it, the new sign-in is what
/// asks.
#[tokio::test]
async fn nothing_is_asked_before_the_permission_is_given() {
    let fake = FakeGraph::start().await;
    lena_shares(&fake, false);
    let mut bench = Bench::at_microsoft(&fake, WORK, "Calendars.ReadWrite").await;
    let account = bench.account(0);
    let sharing = |needs_permission| {
        SharedAnswer::Accounts(vec![SharingAccount {
            account,
            needs_permission,
        }])
    };
    assert_eq!(bench.shares(SharedAct::Offered).await, sharing(true));
    let open = opens(account, LENA, "Lena");
    let answer = bench.shares(open.clone()).await;
    assert_eq!(answer, SharedAnswer::NeedsPermission);
    assert_eq!(fake.mailbox().asked("/users/"), 0);

    let both = Permissions::new(&format!("Calendars.ReadWrite {GRANTED}"));
    bench.store.set_permissions(account, both).await.unwrap();
    let new = Tokens::at(Where::Microsoft);
    bench.mailboxes.send_replace(vec![(account, new)]);
    bench.opened_shared(open).await;
    assert_eq!(bench.shares(SharedAct::Offered).await, sharing(false));
    bench.stop().await;
}

/// Without the permission every calendar looks as if it were not shared.
#[tokio::test]
async fn a_no_after_the_permission_was_taken_back_is_none() {
    let fake = FakeGraph::start().await;
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    let account = bench.account(0);
    let refused = ResponseTemplate::new(403).set_delay(QUIET);
    fake.mailbox().fail("/users/lena", 1, refused);
    bench.asks_shared(opens(account, LENA, ""));
    is_asked(&fake, 1).await;
    let less = Permissions::new("Calendars.ReadWrite");
    bench.store.set_permissions(account, less).await.unwrap();
    let (_, answer) = bench.shared_answer().await;
    assert_eq!(answer, SharedAnswer::NeedsPermission);
    bench.stop().await;
}

/// The question that went out with the sign-in of before says nothing.
#[tokio::test]
async fn a_new_sign_in_asks_once_more() {
    let fake = FakeGraph::start().await;
    lena_shares(&fake, false);
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    let account = bench.account(0);
    bench.show(View::Day, Goal::Today);
    bench.has(&[]).await;
    let late = ResponseTemplate::new(403).set_delay(PATIENCE);
    fake.mailbox().fail("/users/", 1, late);
    let asked = bench.asks_shared(opens(account, LENA, "Lena"));
    is_asked(&fake, 1).await;
    let new = Tokens::at(Where::Microsoft);
    bench.mailboxes.send_replace(vec![(account, new)]);
    let (request, answer) = bench.shared_answer().await;
    assert_eq!(request, asked);
    assert!(matches!(answer, SharedAnswer::Opened(_)), "{answer:?}");
    bench.stop().await;
}

#[tokio::test]
async fn only_accounts_with_colleagues_offer_it() {
    let fake = FakeGraph::start().await;
    let mut bench = Bench::at_microsoft(&fake, HOME, GRANTED).await;
    let work = bench.joins(2, WORK, "", Where::Nowhere).await;
    let google = add_account(&bench.store, 3, Permissions::new(CALENDAR)).await;
    let tokens = Tokens::at(Where::Nowhere);
    bench
        .mailboxes
        .send_modify(|all| all.push((google, tokens)));
    let home = bench.account(0);
    let accounts = bench.store.accounts().await.unwrap();
    assert_eq!(accounts[0].kind(), AccountKind::Personal);
    let only = SharingAccount {
        account: work,
        needs_permission: true,
    };
    let offered = bench.shares(SharedAct::Offered).await;
    assert_eq!(offered, SharedAnswer::Accounts(vec![only]));
    for account in [home, google] {
        let answer = bench.shares(opens(account, LENA, "")).await;
        assert_eq!(answer, cannot(SharedCannot::NotOffered));
    }
    let answer = bench.shares(opens(AccountId::random(), LENA, "")).await;
    assert_eq!(answer, cannot(SharedCannot::Gone));
    bench.stop().await;
}

/// Only the times she is busy, once the user agreed; then all of it when she shares more, looking the same; and back again when she
/// shares less.
#[tokio::test]
async fn what_is_shared_can_be_more_or_less_than_before() {
    let fake = FakeGraph::start().await;
    lena_is_busy(&fake);
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    let account = bench.account(0);
    bench.show(View::Day, Goal::Today);
    bench.has(&[]).await;
    let answer = bench.shares(opens(account, LENA, "Lena")).await;
    assert_eq!(answer, SharedAnswer::OnlyBusy);
    assert_eq!(bench.stored_calendars().await, 1, "nothing was done yet");
    let busy = bench.opened_shared(opens_busy(account, LENA, "Lena")).await;
    assert!(!busy.can_change && !busy.replaces);
    let is_busy_only = |all: &[ListedCalendar]| {
        let theirs = hers(all).and_then(|one| one.colleague.as_ref());
        theirs.is_some_and(|theirs| theirs.only_busy)
    };
    bench.listed(is_busy_only).await;
    // A block without a title.
    bench.has(&[""]).await;
    // Nothing more is shared: it is the one that is there.
    let answer = bench.shares(opens(account, LENA, "")).await;
    assert_eq!(answer, SharedAnswer::InList(busy.calendar));
    let red = ListAct::Colour {
        calendar: busy.calendar,
        swatch: 5,
    };
    assert_eq!(bench.lists(red).await, ListAnswer::Done);
    bench.settle().await;

    lena_shares(&fake, false);
    let all = bench.opened_shared(opens(account, LENA, "")).await;
    assert!(all.replaces);
    assert_eq!(all.name, "Lena", "it keeps the name it had");
    let is_all = |all: &[ListedCalendar]| {
        all.len() == 2
            && hers(all).is_some_and(|one| {
                let theirs = one.colleague.as_ref();
                theirs.is_some_and(|theirs| !theirs.only_busy) && one.look.swatch == 5
            })
    };
    bench.listed(is_all).await;
    bench.has(&["her review"]).await;

    // Taken back, there is what there was.
    let back = SharedAct::TakeBack {
        calendar: all.calendar,
    };
    assert_eq!(bench.shares(back).await, SharedAnswer::TakenBack);
    let listed = bench.listed(is_busy_only).await;
    assert_eq!((listed.len(), hers(&listed).unwrap().look.swatch), (2, 5));
    let all = bench.opened_shared(opens(account, LENA, "")).await;
    assert!(all.replaces);
    bench.has(&["her review"]).await;

    // She shares less: that is said of her calendar alone, and what was read stays.
    lena_stops(&fake);
    bench.settle().await;
    bench.send(CalendarCommand::Refresh);
    let is_closed = |all: &[ListedCalendar]| hers(all).is_some_and(|one| one.is_closed);
    let listed = bench.listed(is_closed).await;
    assert!(listed.iter().all(|one| one.is_opened || !one.is_closed));
    bench.show(View::Day, Goal::Today);
    let view = bench.has(&["her review"]).await;
    assert_eq!(view.troubles, []);
    let answer = bench.shares(opens(account, LENA, "")).await;
    assert_eq!(answer, SharedAnswer::OnlyBusy);
    let less = bench.opened_shared(opens_busy(account, LENA, "")).await;
    assert!(less.replaces);
    let listed = bench.listed(is_busy_only).await;
    assert!(!hers(&listed).unwrap().is_closed);
    bench.stop().await;
}

/// She lets the user in again: opening it once more reads it at once.
#[tokio::test]
async fn a_closed_calendar_that_is_open_again_is_the_same() {
    let fake = FakeGraph::start().await;
    lena_shares(&fake, false);
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    let account = bench.account(0);
    bench.show(View::Day, Goal::Today);
    let opened = bench.opened_shared(opens(account, LENA, "Lena")).await;
    bench.has(&["her review"]).await;
    lena_stops(&fake);
    bench.send(CalendarCommand::Refresh);
    let is = |is_closed: bool| {
        move |all: &[ListedCalendar]| hers(all).is_some_and(|one| one.is_closed == is_closed)
    };
    bench.listed(is(true)).await;
    // Nothing at all is shared now.
    let answer = bench.shares(opens(account, LENA, "")).await;
    assert_eq!(answer, SharedAnswer::NotShared);
    assert_eq!(bench.stored_calendars().await, 2, "what was read stays");
    fake.mailbox().calendar().closed.clear();
    let answer = bench.shares(opens(account, LENA, "")).await;
    assert_eq!(answer, SharedAnswer::InList(opened.calendar));
    let all = bench.store.calendars().await.unwrap();
    let theirs = all.iter().find(|one| one.id == opened.calendar).unwrap();
    assert_eq!(theirs.record.calendar.name, "Lena");
    bench.stop().await;
}

#[tokio::test]
async fn one_that_is_in_the_list_is_shown_without_asking_anybody() {
    let fake = FakeGraph::start().await;
    lena_shares(&fake, false);
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    let account = bench.account(0);
    bench.show(View::Day, Goal::Today);
    let opened = bench.opened_shared(opens(account, LENA, "Lena")).await;
    bench.has(&["her review"]).await;
    let hide = |calendar| ListAct::Show {
        calendar,
        is_shown: false,
    };
    assert_eq!(bench.lists(hide(opened.calendar)).await, ListAnswer::Done);
    bench.has(&[]).await;
    bench.network.send_replace(Connectivity::Offline);
    let asked = fake.mailbox().asked("/users/");
    let answer = bench.shares(opens(account, "LENA@Example.com", "")).await;
    assert_eq!(answer, SharedAnswer::InList(opened.calendar));
    bench
        .listed(|all| hers(all).is_some_and(|one| !one.is_hidden))
        .await;
    // The user's own address is their own calendar.
    let answer = bench.shares(opens(account, "me1@example.com", "")).await;
    let all = bench.store.calendars().await.unwrap();
    let main = all.iter().find(|one| one.record.calendar.is_main).unwrap();
    assert_eq!(answer, SharedAnswer::InList(main.id));
    assert_eq!(fake.mailbox().asked("/users/"), asked);
    // Any other needs the server.
    let answer = bench.shares(opens(account, BEN, "")).await;
    assert_eq!(answer, cannot(SharedCannot::Offline));
    bench.stop().await;
}

#[tokio::test]
async fn trouble_is_not_said_to_be_a_no() {
    let fake = FakeGraph::start().await;
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    let account = bench.account(0);
    let answer = bench.shares(opens(account, LENA, "")).await;
    assert_eq!(answer, SharedAnswer::NotShared);
    let failing = ResponseTemplate::new(500);
    fake.mailbox().fail("/users/", 100, failing);
    let answer = bench.shares(opens(account, LENA, "")).await;
    assert_eq!(answer, cannot(SharedCannot::NoAnswer));
    // The user's own is read meanwhile, and nothing of hers is there.
    let own = async {
        while bench.stored_calendars().await == 0 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(PATIENCE, own).await.unwrap();
    assert_eq!(bench.stored_calendars().await, 1);

    for (number, place, why) in [
        (2, Where::NoPassword, SharedCannot::SignInAgain),
        (3, Where::Locked, SharedCannot::KeyringLocked),
        (4, Where::Nowhere, SharedCannot::NotOffered),
    ] {
        let account = bench.joins(number, WORK, GRANTED, place).await;
        let answer = bench.shares(opens(account, LENA, "")).await;
        assert_eq!(answer, cannot(why));
    }
    bench.stop().await;
}

#[tokio::test]
async fn whoever_stops_waiting_gets_no_calendar() {
    let fake = FakeGraph::start().await;
    lena_shares(&fake, false);
    fake.mailbox().calendar().add_colleague(BEN, false);
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    let account = bench.account(0);
    bench.show(View::Day, Goal::Today);
    bench.has(&[]).await;
    let late = || ResponseTemplate::new(403).set_delay(PATIENCE);
    fake.mailbox().fail("/users/lena", 1, late());
    bench.asks_shared(opens(account, LENA, "Lena"));
    is_asked(&fake, 1).await;
    bench.asks_shared(SharedAct::Stop);
    let heard = bench.settle().await;
    let is_answer = |event: &CalendarEvent| matches!(event, CalendarEvent::Shared { .. });
    assert!(!heard.iter().any(is_answer), "{heard:?}");
    // One at a time: only the last one is answered.
    fake.mailbox().fail("/users/lena", 1, late());
    bench.asks_shared(opens(account, LENA, "Lena"));
    is_asked(&fake, 2).await;
    let asked = bench.asks_shared(opens(account, BEN, "Ben"));
    let (request, answer) = bench.shared_answer().await;
    assert_eq!(request, asked);
    let SharedAnswer::Opened(opened) = answer else {
        panic!("{answer:?}")
    };
    assert_eq!(opened.name, "Ben");
    assert_eq!(bench.stored_calendars().await, 2);
    // The account leaves while somebody waits.
    fake.mailbox().fail("/users/lena", 1, late());
    bench.asks_shared(opens(account, LENA, "Lena"));
    is_asked(&fake, 3).await;
    bench.mailboxes.send_replace(Vec::new());
    let (_, answer) = bench.shared_answer().await;
    assert_eq!(answer, cannot(SharedCannot::Gone));
    bench.stop().await;
}

/// Nobody can look into the calendars, and nobody says why: the user hears of it after a minute.
#[tokio::test]
async fn nobody_waits_for_ever() {
    let fake = FakeGraph::start().await;
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    let account = bench.account(0);
    // The account's servers are being changed all the time.
    let changing = bench.places.change(account, PATIENCE).await.unwrap();
    bench.settle().await;
    bench.asks_shared(opens(account, LENA, ""));
    let heard = bench.settle().await;
    let is_answer = |event: &CalendarEvent| matches!(event, CalendarEvent::Shared { .. });
    assert!(!heard.iter().any(is_answer), "{heard:?}");
    tokio::time::pause();
    tokio::time::advance(Duration::from_secs(61)).await;
    tokio::time::resume();
    let (_, answer) = bench.shared_answer().await;
    assert_eq!(answer, cannot(SharedCannot::NoAnswer));
    drop(changing);
    bench.stop().await;
}

/// What waits in a calendar is not thrown away with it.
#[tokio::test]
async fn one_with_something_unsaved_stays() {
    let fake = FakeGraph::start().await;
    lena_shares(&fake, true);
    let mut bench = Bench::at_microsoft(&fake, WORK, GRANTED).await;
    let account = bench.account(0);
    bench.show(View::Day, Goal::Today);
    let opened = bench.opened_shared(opens(account, LENA, "Lena")).await;
    bench.has(&["her review"]).await;
    let all = bench.store.calendars().await.unwrap();
    let theirs = all.iter().find(|one| one.id == opened.calendar).unwrap();
    let work = CalendarWork::Change {
        calendar: theirs.record.calendar.id.clone(),
        name: None,
        colour: Some(Rgb([1, 2, 3])),
    };
    let at = local("2026-12-22T08:00");
    let change = NewItemChange {
        account,
        call: ItemCall::Calendar(CalendarCall { work, at }),
        kept: None,
    };
    // It can be taken back until the evening, so nothing is sent.
    let until = Some(local("2026-12-22T20:00"));
    let added = bench.store.add_item_changes(vec![change], until).await;
    assert!(matches!(added.unwrap(), ItemsAdded::Step(_)));
    let back = SharedAct::TakeBack {
        calendar: opened.calendar,
    };
    assert_eq!(bench.shares(back).await, cannot(SharedCannot::HasChanges));

    lena_stops(&fake);
    lena_is_busy(&fake);
    bench.send(CalendarCommand::Refresh);
    bench
        .listed(|all| hers(all).is_some_and(|one| one.is_closed))
        .await;
    let answer = bench.shares(opens_busy(account, LENA, "")).await;
    assert_eq!(answer, cannot(SharedCannot::HasChanges));
    assert_eq!(bench.stored_calendars().await, 2);
    bench.stop().await;
}
