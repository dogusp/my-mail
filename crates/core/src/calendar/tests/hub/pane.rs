use my_mail_model::{CalendarCall, CalendarId, CalendarRecord, CalendarWork, RemoteCalendar, Rgb};
use my_mail_store::{ItemCall, ItemsAdded, NewItemChange};

use super::*;
use crate::calendar::{
    Deed, Goes, ListAct, ListAnswer, ListCannot, ListedCalendar, Offers, Removal, Stands,
};

impl Bench {
    /// The user does something with the calendars, and this is the answer.
    pub(super) async fn lists(&mut self, act: ListAct) -> ListAnswer {
        self.request += 1;
        let asked = self.request;
        self.send(CalendarCommand::List {
            request: asked,
            act,
        });
        let mut before = VecDeque::new();
        let answered = async {
            loop {
                match self.event().await {
                    CalendarEvent::ListAnswer { request, answer } => {
                        assert_eq!(request, asked);
                        return answer;
                    }
                    // What it brings can be shown before it is answered.
                    other => before.push_back(other),
                }
            }
        };
        let answered = tokio::time::timeout(PATIENCE, answered).await;
        let answered = answered.expect("it is answered");
        self.before = before;
        answered
    }

    /// The calendars once they are as wanted.
    pub(super) async fn listed(
        &mut self,
        wanted: impl Fn(&[ListedCalendar]) -> bool,
    ) -> Vec<ListedCalendar> {
        let mut last = None;
        let found = tokio::time::timeout(PATIENCE, async {
            loop {
                if let CalendarEvent::Calendars(all) = self.event().await {
                    if wanted(&all) {
                        return all;
                    }
                    last = Some(all);
                }
            }
        });
        let found = found.await;
        found.unwrap_or_else(|_| panic!("the last ones were {last:?}"))
    }

    async fn named(&self, name: &str) -> CalendarId {
        let all = self.store.calendars().await.unwrap();
        let found = all.iter().find(|one| one.record.calendar.name == name);
        found.unwrap_or_else(|| panic!("no {name}")).id
    }
}

/// The one with this name.
fn one<'a>(all: &'a [ListedCalendar], name: &str) -> Option<&'a ListedCalendar> {
    all.iter().find(|one| one.name == name)
}

fn is_at_rest(all: &[ListedCalendar], name: &str) -> bool {
    one(all, name).is_some_and(|one| !one.waits)
}

/// Two calendars with an event each on Tuesday, both read.
async fn work_and_home() -> (FakeDav, Bench, [CalendarId; 2]) {
    let fake = dav().await;
    fake.add_collection(Kind::Calendars, "home", "Home");
    fake.put("home", "walk.ics", at_half_past_eleven("walk", "20261222"));
    let mut bench = Bench::new(vec![at_dav(&fake).await]).await;
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up", "walk"]).await;
    bench.settle().await;
    let both = [bench.named("Work").await, bench.named("Home").await];
    (fake, bench, both)
}

#[tokio::test]
async fn calendars_are_hidden_shown_and_coloured_from_the_left_pane() {
    let (fake, mut bench, [work, home]) = work_and_home().await;
    let show = |calendar, is_shown| ListAct::Show { calendar, is_shown };
    assert_eq!(bench.lists(show(home, false)).await, ListAnswer::Done);
    bench.has(&["stand-up"]).await;
    let only = ListAct::ShowOnly { calendar: home };
    assert_eq!(bench.lists(only).await, ListAnswer::Done);
    bench.has(&["walk"]).await;
    assert_eq!(bench.lists(show(work, true)).await, ListAnswer::Done);
    let view = bench.has(&["stand-up", "walk"]).await;
    let shape = view.rows[1].look.shape;

    let colour = ListAct::Colour {
        calendar: home,
        swatch: 2,
    };
    fake.clear_requests();
    assert_eq!(bench.lists(colour).await, ListAnswer::Done);
    let is_green =
        |all: &[ListedCalendar]| one(all, "Home").is_some_and(|one| one.look.swatch == 2);
    bench.listed(is_green).await;
    let view = bench.view(|view| view.rows[1].look.swatch == 2).await;
    assert_eq!(view.rows[1].look.shape, shape, "it keeps its shape");
    bench.settle().await;
    assert_eq!(fake.count("PROPPATCH"), 0, "only this computer knows");

    // Also while the calendar is not on the screen; then only the answer comes.
    bench.send(CalendarCommand::Hide);
    assert_eq!(bench.lists(show(home, false)).await, ListAnswer::Done);
    assert_eq!(bench.settle().await, []);
    let nobody = show(CalendarId::from_raw(999).unwrap(), true);
    let gone = ListAnswer::Cannot(ListCannot::Gone);
    assert_eq!(bench.lists(nobody).await, gone);
    bench.stop().await;
}

/// The days on the screen were never read of a calendar that was hidden all the time.
#[tokio::test]
async fn what_was_hidden_is_read_once_it_is_shown() {
    let (fake, mut bench, [_, home]) = work_and_home().await;
    let show = |is_shown| ListAct::Show {
        calendar: home,
        is_shown,
    };
    bench.lists(show(false)).await;
    fake.put("home", "trip.ics", at_half_past_nine("trip", "20290105"));
    bench.show(View::Day, Goal::Day(day(2029, 1, 5)));
    bench.has(&[]).await;
    bench.settle().await;
    bench.lists(show(true)).await;
    bench.has(&["trip"]).await;
    bench.stop().await;
}

#[tokio::test]
async fn new_events_go_to_the_calendar_that_was_chosen_for_them() {
    let (_fake, mut bench, [work, home]) = work_and_home().await;
    let chosen = |calendar| ListAct::UseForNew { calendar };
    let is_for = |name: &'static str| {
        move |all: &[ListedCalendar]| {
            let names = all.iter().filter(|one| one.offers.is_for_new);
            names.map(|one| one.name.as_str()).eq([name])
        }
    };
    // Without a choice it is the first one.
    assert_eq!(bench.lists(chosen(work)).await, ListAnswer::Done);
    bench.listed(is_for("Work")).await;
    bench.send(CalendarCommand::Form {
        form: 1,
        act: FormAct::New {
            calendar: None,
            time: my_mail_model::OccurrenceTime::Timed(
                local("2026-12-22T14:00"),
                local("2026-12-22T15:00"),
            ),
            title: String::new(),
        },
    });
    let shown = loop {
        if let CalendarEvent::Form { form: 1, shown } = bench.event().await {
            break shown;
        }
    };
    assert_eq!(shown.calendar, Some(work));
    assert_eq!(bench.lists(chosen(home)).await, ListAnswer::Done);
    bench.listed(is_for("Home")).await;
    bench.stop().await;
}

#[tokio::test]
async fn a_calendar_gets_another_name_at_its_server() {
    let (fake, mut bench, [_, home]) = work_and_home().await;
    let rename = |name: &str| ListAct::Rename {
        calendar: home,
        name: name.to_owned(),
    };
    for (name, why) in [
        (" \n", ListCannot::NoName),
        ("work", ListCannot::NameTaken),
        (&*"x".repeat(300), ListCannot::NameTooLong),
    ] {
        assert_eq!(bench.lists(rename(name)).await, ListAnswer::Cannot(why));
    }
    assert_eq!(bench.lists(rename("Home")).await, ListAnswer::Done);
    bench.settle().await;
    assert_eq!(fake.count("PROPPATCH"), 0, "it has that name");

    // Without a network it has the name here, and the server hears of it later.
    bench.network.send_replace(Connectivity::Offline);
    assert_eq!(bench.lists(rename(" Club ")).await, ListAnswer::Done);
    let listed = bench.listed(|all| one(all, "Club").is_some()).await;
    assert!(one(&listed, "Club").is_some_and(|one| one.waits));
    assert_eq!(fake.count("PROPPATCH"), 0);
    bench.network.send_replace(Connectivity::Online);
    bench.listed(|all| is_at_rest(all, "Club")).await;
    assert_eq!(fake.count("PROPPATCH"), 1);
    bench.stop().await;
}

#[tokio::test]
async fn a_new_calendar_is_there_at_once_and_made_once() {
    let (fake, mut bench, _) = work_and_home().await;
    let account = bench.account(0);
    let make = |account, name: &str| ListAct::Make {
        account,
        name: name.to_owned(),
    };
    let taken = ListAnswer::Cannot(ListCannot::NameTaken);
    assert_eq!(bench.lists(make(account, "Home")).await, taken);
    let gone = ListAnswer::Cannot(ListCannot::Gone);
    assert_eq!(bench.lists(make(AccountId::random(), "Garden")).await, gone);
    assert_eq!(bench.lists(make(account, "Garden")).await, ListAnswer::Done);
    bench.listed(|all| one(all, "Garden").is_some()).await;
    bench.settle().await;
    bench.send(CalendarCommand::Refresh);
    bench.settle().await;
    assert_eq!(fake.count("MKCALENDAR") + fake.count("MKCOL"), 1);
    let calendars = bench.store.calendars().await.unwrap();
    let garden = calendars
        .iter()
        .filter(|one| one.record.calendar.name == "Garden");
    assert_eq!(garden.clone().count(), 1);
    assert!(garden.clone().all(|one| !one.waits));
    bench.stop().await;
}

/// Asks whether to delete it; what would go.
async fn asks(bench: &mut Bench, calendar: CalendarId, knows: Option<Goes>) -> Goes {
    match bench.lists(ListAct::Delete { calendar, knows }).await {
        ListAnswer::AsksToDelete(goes) => *goes,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_calendar_is_deleted_once_the_user_knows_what_goes_with_it() {
    let (fake, mut bench, [work, home]) = work_and_home().await;
    bench.lists(ListAct::UseForNew { calendar: home }).await;
    let goes = asks(&mut bench, home, None).await;
    assert_eq!((goes.contents.events, goes.contents.is_all), (1, true));
    let next = goes.contents.next.as_ref().map(|next| next.title.as_str());
    assert_eq!(next, Some("walk"));
    assert_eq!((goes.contents.invited_count, goes.contents.changes), (0, 0));
    assert_eq!(goes.new_events_go_to, Some(work));
    assert!(!format!("{goes:?}").contains("walk"));

    // Somebody puts something into it while the question is open: it is asked again, with that.
    fake.put("home", "run.ics", at_half_past_eleven("run", "20261223"));
    bench.send(CalendarCommand::Refresh);
    while asks(&mut bench, home, None).await.contents.events < 2 {
        bench.settle().await;
    }
    let goes = asks(&mut bench, home, Some(goes)).await;
    assert_eq!(goes.contents.events, 2);
    assert_eq!(fake.count("DELETE"), 0, "nothing was done yet");
    let delete = |goes| ListAct::Delete {
        calendar: home,
        knows: Some(goes),
    };
    assert_eq!(bench.lists(delete(goes.clone())).await, ListAnswer::Done);
    let listed = bench.listed(|all| all.len() == 1).await;
    assert!(listed[0].id == work && listed[0].offers.is_for_new);
    bench.settle().await;
    assert_eq!(fake.count("DELETE"), 1);
    let gone = ListAnswer::Cannot(ListCannot::Gone);
    assert_eq!(bench.lists(delete(goes)).await, gone);
    bench.stop().await;
}

#[tokio::test]
async fn a_calendar_the_server_does_not_delete_is_there_again() {
    let (fake, mut bench, [_, home]) = work_and_home().await;
    let goes = asks(&mut bench, home, None).await;
    fake.fail("DELETE", "home", Fault::status(403), 1000);
    let delete = ListAct::Delete {
        calendar: home,
        knows: Some(goes),
    };
    assert_eq!(bench.lists(delete).await, ListAnswer::Done);
    let stopped = bench.stopped_change().await;
    assert_eq!(
        (&stopped.deed, stopped.title.as_str()),
        (&Deed::DeleteCalendar, "Home")
    );
    assert!(matches!(stopped.stands, Stands::Failed(_)));
    bench.show(View::Day, Goal::Today);
    bench.has(&["stand-up", "walk"]).await;
    bench.settle().await;
    fake.recover();
    bench.send(CalendarCommand::TryAgain { id: stopped.id });
    bench.listed(|all| all.len() == 1).await;
    bench.stop().await;
}

#[tokio::test]
async fn what_can_be_done_with_a_calendar_follows_the_network() {
    let (_fake, mut bench, [_, home]) = work_and_home().await;
    let is = |delete| {
        move |all: &[ListedCalendar]| {
            one(all, "Home").is_some_and(|one| one.offers.delete == delete)
        }
    };
    bench.network.send_replace(Connectivity::Offline);
    let listed = bench.listed(is(Removal::Offline)).await;
    assert!(one(&listed, "Home").is_some_and(|one| one.offers.rename));
    let delete = ListAct::Delete {
        calendar: home,
        knows: None,
    };
    let offline = ListAnswer::Cannot(ListCannot::Offline);
    assert_eq!(bench.lists(delete).await, offline);
    bench.network.send_replace(Connectivity::Online);
    bench.listed(is(Removal::Yes)).await;
    bench.stop().await;
}

#[tokio::test]
async fn the_main_calendar_and_those_of_others_stay() {
    let google = Arc::new(FakeGoogle::start().await);
    google.add_calendar("team@example.com", "Team", &json!({"accessRole": "reader"}));
    let mut bench = Bench::new(vec![Where::Google(google)]).await;
    bench.show(View::Day, Goal::Today);
    let listed = bench.listed(|all| all.len() == 2).await;
    let (main, team) = match &listed[..] {
        [first, second] if first.is_main => (first.clone(), second.clone()),
        [first, second] => (second.clone(), first.clone()),
        _ => unreachable!(),
    };
    let nothing = Offers {
        is_for_new: false,
        rename: false,
        delete: Removal::NotAllowed,
    };
    assert_eq!((main.offers.delete, team.offers), (Removal::Main, nothing));
    assert!(main.offers.is_for_new);
    let delete = |calendar| ListAct::Delete {
        calendar,
        knows: None,
    };
    let not_allowed = ListAnswer::Cannot(ListCannot::NotAllowed);
    let is_main = ListAnswer::Cannot(ListCannot::Main);
    assert_eq!(bench.lists(delete(main.id)).await, is_main);
    for act in [
        delete(team.id),
        ListAct::TakeOut { calendar: team.id },
        ListAct::UseForNew { calendar: team.id },
        ListAct::Rename {
            calendar: team.id,
            name: "Ours".to_owned(),
        },
    ] {
        assert_eq!(bench.lists(act).await, not_allowed);
    }
    bench.stop().await;
}

/// A colleague's, as it is opened: on no list of the server.
fn of_mara(like: &CalendarRecord) -> CalendarRecord {
    CalendarRecord {
        calendar: RemoteCalendar {
            id: "mara@example.com".parse().unwrap(),
            name: "Mara".to_owned(),
            colour: Some(Rgb([1, 200, 1])),
            is_main: false,
            ..like.calendar.clone()
        },
        ..like.clone()
    }
}

#[tokio::test]
async fn a_colleagues_calendar_is_taken_out_of_the_list_and_brought_back() {
    let google = Arc::new(FakeGoogle::start().await);
    google.share_calendar("mara@example.com", "Mara");
    google.put_event(
        "mara@example.com",
        "planning",
        &json!({
            "summary": "planning",
            "start": {"dateTime": "2026-12-22T10:00:00Z"},
            "end": {"dateTime": "2026-12-22T11:00:00Z"}
        }),
    );
    let mut bench = Bench::new(vec![Where::Google(google)]).await;
    bench.show(View::Day, Goal::Today);
    bench.listed(|all| !all.is_empty()).await;
    let account = bench.account(0);
    let own = bench.store.calendars().await.unwrap().remove(0);
    let record = of_mara(&own.record);
    let mara = bench.store.open_calendar(account, record).await.unwrap();
    bench.send(CalendarCommand::Refresh);
    bench.has(&["planning"]).await;
    bench
        .lists(ListAct::Colour {
            calendar: mara,
            swatch: 3,
        })
        .await;
    let listed = bench
        .listed(|all| one(all, "Mara").is_some_and(|one| one.look.swatch == 3))
        .await;
    let before = one(&listed, "Mara").unwrap().clone();
    assert_eq!(before.offers.delete, Removal::FromList);

    // As long as something of it waits it stays.
    let work = CalendarWork::Change {
        calendar: "mara@example.com".parse().unwrap(),
        name: Some("M".to_owned()),
        colour: None,
    };
    let change = NewItemChange {
        account,
        call: ItemCall::Calendar(CalendarCall {
            work,
            at: local("2026-12-22T08:00"),
        }),
        kept: None,
    };
    let later = Some(local("2026-12-22T09:00"));
    let added = bench.store.add_item_changes(vec![change], later).await;
    let ItemsAdded::Step(step) = added.unwrap() else {
        panic!("it is stored");
    };
    let out = || ListAct::TakeOut { calendar: mara };
    let has_changes = ListAnswer::Cannot(ListCannot::HasChanges(1));
    assert_eq!(bench.lists(out()).await, has_changes);
    assert!(bench.store.undo_item_step(step).await.unwrap());

    assert_eq!(bench.lists(out()).await, ListAnswer::TakenOut);
    bench.has(&[]).await;
    bench.settle().await;
    assert!(
        bench
            .store
            .calendars()
            .await
            .unwrap()
            .iter()
            .all(|one| !one.is_opened)
    );
    let back = || ListAct::BringBack { calendar: mara };
    assert_eq!(bench.lists(back()).await, ListAnswer::Done);
    let view = bench.has(&["planning"]).await;
    assert_eq!(view.rows[0].look, before.look, "it looks as it did");
    // There is one way back, and it was taken.
    let gone = ListAnswer::Cannot(ListCannot::Gone);
    assert_eq!(bench.lists(back()).await, gone);
    assert_eq!(bench.lists(out()).await, gone, "it has another number now");
    bench.stop().await;
}
