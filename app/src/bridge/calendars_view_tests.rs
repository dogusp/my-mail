//! The calendars in the left pane. Now is Thursday 17 December 2026, 10:00.

use my_mail_core::AccountKind;
use my_mail_core::calendar::{
    CalendarContents, CalendarRights, Colleague, Look, Offers, SeriesInPart, Shape, WhyNot,
};

use super::super::mail_data::tests::account;
use super::super::when::tests::{NOW, calendar as clock};
use super::*;

const ALL: CalendarRights = CalendarRights {
    see_details: true,
    see_private: true,
    add: true,
    change: true,
    delete: true,
    rename: true,
    remove: true,
};
const NONE: CalendarRights = CalendarRights {
    add: false,
    change: false,
    delete: false,
    rename: false,
    remove: false,
    ..ALL
};

fn id(raw: i64) -> CalendarId {
    CalendarId::from_raw(raw).expect("a calendar")
}

/// A list of two accounts: "Work" with its main calendar (1), one more (2), one that is only read (3) and a colleague's (4), and "Personal"
/// with its main one (5).
struct Run {
    view: CalendarsView,
    work: AccountId,
    home: AccountId,
    listed: Vec<ListedCalendar>,
}

fn one(raw: i64, account: AccountId, name: &str) -> ListedCalendar {
    ListedCalendar {
        id: id(raw),
        account,
        name: name.to_owned(),
        look: Look {
            swatch: usize::try_from(raw).unwrap_or(0) % SWATCHES.len(),
            shape: Shape::Square,
        },
        is_hidden: false,
        is_main: false,
        is_opened: false,
        colleague: None,
        is_closed: false,
        waits: false,
        is_going: false,
        rights: ALL,
        offers: Offers {
            is_for_new: false,
            rename: true,
            delete: Removal::Yes,
        },
    }
}

impl Run {
    fn new() -> Self {
        let work = account(AccountKind::WorkOrSchool, "alex@example.com");
        let home = account(AccountKind::Personal, "alex@example.org");
        let offers = |rename, delete| Offers {
            is_for_new: false,
            rename,
            delete,
        };
        let listed = vec![
            ListedCalendar {
                is_main: true,
                offers: Offers {
                    is_for_new: true,
                    ..offers(true, Removal::Main)
                },
                ..one(1, work.id, "Calendar")
            },
            one(2, work.id, "Team events"),
            ListedCalendar {
                rights: NONE,
                offers: offers(false, Removal::NotAllowed),
                ..one(3, work.id, "Holidays")
            },
            ListedCalendar {
                is_opened: true,
                is_hidden: true,
                offers: offers(false, Removal::FromList),
                ..one(4, work.id, "Mara Lindqvist")
            },
            ListedCalendar {
                is_main: true,
                offers: offers(true, Removal::Main),
                ..one(5, home.id, "Calendar")
            },
        ];
        let mut run = Self {
            view: CalendarsView::default(),
            work: work.id,
            home: home.id,
            listed,
        };
        run.hear(&Event::Accounts(vec![work, home]));
        run.list();
        run
    }

    fn hear(&mut self, event: &Event) -> bool {
        self.view.apply(event, &clock(NOW))
    }

    fn list(&mut self) {
        let listed = self.listed.clone();
        self.hear(&Event::Calendar(CalendarEvent::Calendars(listed)));
    }

    fn change(&mut self, raw: i64, change: impl FnOnce(&mut ListedCalendar)) {
        let one = self.listed.iter_mut().find(|one| one.id == id(raw));
        change(one.expect("it is listed"));
        self.list();
    }

    fn waits(&mut self, waiting: Vec<WaitingChange>) {
        self.hear(&Event::Calendar(CalendarEvent::Changes(waiting)));
    }

    /// The core answers the question that was sent last.
    fn answers(&mut self, answer: ListAnswer) {
        let request = self.view.last;
        self.hear(&Event::Calendar(CalendarEvent::ListAnswer {
            request,
            answer,
        }));
    }

    /// What went to the core, if it was that alone.
    fn sent(&mut self) -> ListAct {
        match self.view.take_effects().as_slice() {
            [Effect::Send(CalendarCommand::List { act, .. })] => act.clone(),
            other => panic!("{other:?}"),
        }
    }

    /// What was said, if it was that alone, and the button.
    fn told(&mut self) -> (String, Option<(&'static str, Offer)>) {
        match self.view.take_effects().as_slice() {
            [Effect::Tell(notice)] => (notice.text.clone(), notice.offer.clone()),
            other => panic!("{other:?}"),
        }
    }

    fn names(&self) -> Vec<String> {
        let lines = self.view.lines().into_iter();
        lines.map(|line| line.name).collect()
    }

    fn line(&self, name: &str) -> Line {
        let mut lines = self.view.lines().into_iter();
        let found = lines.find(|line| line.name == name && line.kind == "calendar");
        found.unwrap_or_else(|| panic!("no {name}"))
    }

    fn menu(&mut self, row: i32) -> Vec<(&'static str, String)> {
        self.view.open_menu(row);
        let menu = self.view.face().menu.into_iter();
        menu.map(|entry| (entry.command, entry.reason)).collect()
    }
}

fn change(account: AccountId, deed: Deed, name: &str, stands: Stands) -> WaitingChange {
    WaitingChange {
        id: ItemChangeId::from_raw(7).expect("a change"),
        step: 1,
        account,
        key: None,
        title: name.to_owned(),
        deed,
        stands,
        guests: 0,
        needed_by: Vec::new(),
        told: ToldGuests::default(),
        told_before: ToldGuests::default(),
        moved: None,
    }
}

const ON_ITS_WAY: Stands = Stands::OnItsWay {
    undo_until: None,
    retry_at: None,
};

#[test]
fn each_account_has_its_calendars() {
    let mut run = Run::new();
    assert_eq!(
        run.names(),
        [
            "Work",
            "Calendar",
            "Team events",
            "Holidays",
            "Mara Lindqvist",
            "Personal",
            "Calendar"
        ]
    );
    let lines = run.view.lines();
    let account = &lines[0];
    assert_eq!(
        (account.kind, account.provider),
        ("account", "Microsoft 365")
    );
    assert_eq!(account.spoken_name, "Work, Microsoft 365");
    assert!(account.expanded && !account.needs_sign_in);
    let team = &lines[2];
    assert_eq!((team.shape, team.colour), ("square", SWATCHES[2]));
    assert_eq!(team.spoken_name, "Team events, Work, shown");
    assert!(team.shown && !team.read_only);
    assert_eq!(
        lines[3].spoken_name,
        "Holidays, Work, shown, can only be read"
    );
    assert!(!lines[4].shown);
    assert_eq!(lines[4].spoken_name, "Mara Lindqvist, Work, hidden");

    // An account that is folded keeps its own row, and one without a calendar has none.
    run.view.set_expanded(0, false);
    assert_eq!(run.names(), ["Work", "Personal", "Calendar"]);
    run.view.set_expanded(1, true);
    run.view.set_expanded(0, true);
    // A calendar doesn't fold.
    run.view.set_expanded(1, false);
    assert_eq!(run.names().len(), 7);
    let home = run.home;
    run.listed.retain(|one| one.account != home);
    run.list();
    assert_eq!(run.names().len(), 5);
}

#[test]
fn what_has_nothing_to_do_with_it_is_left_alone() {
    let mut run = Run::new();
    let before = (run.view.lines(), run.view.face());
    let in_part = Vec::<SeriesInPart>::new();
    let status = my_mail_core::calendar::CalendarsStatus {
        accounts: Vec::new(),
        in_part,
    };
    assert!(!run.hear(&Event::Calendar(CalendarEvent::Status(status))));
    // An answer to nobody, and rows that are not there.
    run.answers(ListAnswer::Done);
    for row in [-1, 40] {
        run.view.set_shown(row, false);
        run.view.set_expanded(row, false);
        run.view.rename(row);
        run.view.delete_row(row);
        run.view.sign_in_again(row);
        assert_eq!(run.menu(row), []);
        assert!(!run.view.takes(row));
        assert_eq!(run.view.id_of(row), "");
        assert_eq!(run.view.drop_text(row), Default::default());
    }
    run.view.run_menu("only", false);
    run.view.accept_name("Nobody asked");
    run.view.answer(true);
    run.view.set_colour("red");
    assert_eq!(run.view.take_effects(), []);
    assert_eq!((run.view.lines(), run.view.face()), before);
}

#[test]
fn an_account_that_needs_a_sign_in() {
    let mut run = Run::new();
    let mut work = account(AccountKind::WorkOrSchool, "alex@example.com");
    work.id = run.work;
    work.needs_sign_in = true;
    run.hear(&Event::Accounts(vec![work]));
    let line = &run.view.lines()[0];
    assert!(line.needs_sign_in);
    assert_eq!(line.spoken_name, "Work, needs you to sign in again");
    run.view.sign_in_again(1);
    assert_eq!(run.view.take_effects(), []);
    run.view.sign_in_again(0);
    assert_eq!(run.view.take_effects(), [Effect::SignIn(run.work)]);
}

#[test]
fn calendars_are_shown_hidden_and_coloured() {
    let mut run = Run::new();
    run.view.set_shown(2, false);
    let hide = ListAct::Show {
        calendar: id(2),
        is_shown: false,
    };
    assert_eq!(run.sent(), hide);
    run.answers(ListAnswer::Done);
    assert_eq!(run.view.take_effects(), []);
    // An account is no calendar.
    run.view.set_shown(0, false);
    assert_eq!(run.view.take_effects(), []);

    run.menu(2);
    assert_eq!(run.view.face().swatch, SWATCHES[2]);
    run.view.set_colour("cranberry");
    let colour = ListAct::Colour {
        calendar: id(2),
        swatch: 7,
    };
    assert_eq!(run.sent(), colour);
    run.view.set_colour("mauve");
    assert_eq!(run.view.take_effects(), []);
    // The menu is still open and shows the new one.
    run.change(2, |one| one.look.swatch = 7);
    assert_eq!(run.view.face().swatch, "cranberry");

    run.view.run_menu("only", false);
    assert_eq!(run.sent(), ListAct::ShowOnly { calendar: id(2) });
    run.view.run_menu("default", false);
    assert_eq!(run.sent(), ListAct::UseForNew { calendar: id(2) });
    run.answers(ListAnswer::Cannot(ListCannot::NotWritten));
    assert_eq!(run.view.take_effects(), [Effect::Tell(not_done())]);
}

#[test]
fn every_colour_has_a_name() {
    let all: Vec<_> = swatches().collect();
    assert_eq!(all.len(), 8);
    assert_eq!(
        (all[0], all[7]),
        (("blue", "Blue"), ("cranberry", "Cranberry"))
    );
    assert!(all.iter().all(|(id, name)| id != name));
}

#[test]
fn the_menus_offer_what_can_be_done() {
    let mut run = Run::new();
    let on = |command: &'static str| (command, String::new());
    assert_eq!(run.menu(0), [on("new"), on("shared")]);
    assert_eq!(run.menu(5), [on("new")], "no colleagues there");
    assert_eq!(
        run.menu(2),
        [
            on("only"),
            on("colour"),
            on("default"),
            on("rename"),
            on("delete")
        ]
    );
    assert!(run.view.face().menu[4].destructive);
    assert_eq!(run.view.face().menu[2].marked, Some(false));
    let main = run.menu(1);
    assert_eq!(run.view.face().menu[2].marked, Some(true));
    assert_eq!(
        main[4],
        (
            "delete",
            "Invitations arrive here, so it can't be deleted.".to_owned()
        )
    );
    assert_eq!(
        run.menu(3),
        [
            on("only"),
            on("colour"),
            ("delete", "Microsoft doesn't allow it.".to_owned())
        ]
    );
    run.menu(4);
    let last = run.view.face().menu.pop().expect("a last line");
    assert_eq!(
        (last.text.as_str(), last.destructive),
        ("Take out of my list", false)
    );
    // While it is being deleted nothing else can be done with it.
    run.change(2, |one| one.is_going = true);
    assert_eq!(run.menu(2), []);
    assert!(run.line("Team events").waits);
    assert!(!run.view.takes(2));
}

/// Mara shares only when she is busy.
fn of_mara(only_busy: bool) -> Colleague {
    Colleague {
        who: "mara.lindqvist@example.com".parse().expect("an address"),
        only_busy,
    }
}

#[test]
fn a_colleague_can_be_written_to_and_asked_for_more() {
    let mut run = Run::new();
    let texts = |run: &mut Run| {
        run.view.open_menu(4);
        let menu = run.view.face().menu.into_iter();
        let of_hers = menu.filter(|entry| entry.group == "4");
        of_hers.map(|entry| entry.text).collect::<Vec<_>>()
    };
    assert!(texts(&mut run).is_empty(), "nobody knows whose it is");
    run.change(4, |one| one.colleague = Some(of_mara(false)));
    assert_eq!(texts(&mut run), ["Write to Mara"]);
    run.change(4, |one| one.rights.see_details = false);
    assert_eq!(texts(&mut run), ["Write to Mara", "Ask Mara for more…"]);
    run.change(4, |one| {
        one.rights.see_details = true;
        one.colleague = Some(of_mara(true));
    });
    assert_eq!(texts(&mut run), ["Write to Mara", "Ask Mara for more…"]);

    let person = Person::of(&of_mara(true), "Mara Lindqvist");
    run.view.run_menu("write", false);
    let blank = Letter::blank(run.work, &person);
    assert_eq!(run.view.take_effects(), [Effect::Write(blank)]);
    run.view.run_menu("ask", true);
    let asking = Letter::asking(run.work, &person);
    assert_eq!(run.view.take_effects(), [Effect::Write(asking)]);
    // Neither is offered for one's own.
    run.menu(2);
    run.view.run_menu("write", false);
    assert_eq!(run.view.take_effects(), []);
}

#[test]
fn a_colleague_s_calendar_is_opened_from_the_account_s_menu() {
    let mut run = Run::new();
    for by_keyboard in [true, false] {
        run.menu(0);
        run.view.run_menu("shared", by_keyboard);
        let opens = Effect::OpenShared(run.work, by_keyboard);
        assert_eq!(run.view.take_effects(), [opens]);
    }
}

#[test]
fn a_closed_calendar_says_so() {
    let mut run = Run::new();
    assert_eq!(run.line("Mara Lindqvist").closed, "");
    run.change(4, |one| one.is_closed = true);
    let line = run.line("Mara Lindqvist");
    assert_eq!(line.closed, "No access to this calendar any more");
    assert!(
        line.spoken_name
            .contains("No access to this calendar any more")
    );
}

#[test]
fn a_calendar_s_row_is_shown_whatever_is_folded_away() {
    let mut run = Run::new();
    run.view.set_expanded(0, false);
    assert_eq!(run.names().len(), 3);
    run.view.go_to(id(4));
    assert_eq!(run.view.take_effects(), [Effect::Reveal(4)]);
    assert_eq!(run.line("Mara Lindqvist").name, "Mara Lindqvist");
    // One that isn't listed yet is shown when it is, once.
    run.view.go_to(id(6));
    assert_eq!(run.view.take_effects(), []);
    let new = ListedCalendar {
        is_opened: true,
        ..one(6, run.work, "Paul Novak")
    };
    run.listed.insert(4, new);
    run.list();
    assert_eq!(run.view.take_effects(), [Effect::Reveal(5)]);
    run.list();
    assert_eq!(run.view.take_effects(), []);
}

#[test]
fn a_name_stays_open_until_the_core_took_it() {
    let mut run = Run::new();
    assert_eq!(run.view.face().edit_row, -1);
    run.view.rename(2);
    let face = run.view.face();
    assert_eq!((face.edit_row, face.edit_text.as_str()), (2, "Team events"));
    run.view.accept_name("calendar");
    let rename = |name: &str| ListAct::Rename {
        calendar: id(2),
        name: name.to_owned(),
    };
    assert_eq!(run.sent(), rename("calendar"));
    assert_eq!(run.view.face().edit_row, 2);
    run.answers(ListAnswer::Cannot(ListCannot::NameTaken));
    let taken = "There is already a calendar called calendar here.";
    assert_eq!(run.view.face().edit_problem, taken);
    // The same once more: the words go and come again, so that they are read out again.
    run.view.accept_name("calendar");
    assert_eq!(run.view.face().edit_problem, "");
    run.answers(ListAnswer::Cannot(ListCannot::NameTaken));
    assert_eq!(run.view.face().edit_problem, taken);
    run.view.take_effects();
    run.view.accept_name("Everybody");
    assert_eq!(run.sent(), rename("Everybody"));
    run.answers(ListAnswer::Done);
    let face = run.view.face();
    assert_eq!((face.edit_row, face.edit_problem.as_str()), (-1, ""));

    // Escape, and an answer that comes after it.
    run.view.rename(2);
    run.view.accept_name("");
    run.view.cancel_name();
    run.answers(ListAnswer::Cannot(ListCannot::NoName));
    assert_eq!(run.view.face(), Face::default());
    // One that can't be named, and one that goes while its name is typed.
    run.view.rename(3);
    assert_eq!(run.view.face().edit_row, -1);
    run.view.rename(2);
    run.listed.remove(1);
    run.list();
    assert_eq!(run.view.face().edit_row, -1);
    run.view.rename(1);
    run.view.accept_name("Mine");
    run.view.take_effects();
    run.answers(ListAnswer::Cannot(ListCannot::Gone));
    assert_eq!(run.view.face().edit_row, -1);
    assert_eq!(run.told().0, "That calendar isn't there any more.");
}

#[test]
fn a_new_calendar_gets_its_name_in_a_row_of_its_own() {
    let mut run = Run::new();
    run.view.set_expanded(0, false);
    run.menu(0);
    run.view.run_menu("new", false);
    // After one's own and before the colleagues'.
    assert_eq!(
        run.names()[3..6],
        ["Holidays", "New calendar", "Mara Lindqvist"]
    );
    let face = run.view.face();
    assert_eq!(
        (face.edit_row, face.edit_text.as_str()),
        (4, "New calendar")
    );
    assert_eq!(run.menu(4), []);
    run.view.accept_name("Rowing");
    let make = ListAct::Make {
        account: run.work,
        name: "Rowing".to_owned(),
    };
    assert_eq!(run.sent(), make);
    run.answers(ListAnswer::Cannot(ListCannot::NotAllowed));
    assert_eq!(run.view.face().edit_problem, "Microsoft doesn't allow it.");
    run.view.accept_name("Rowing");
    run.answers(ListAnswer::Done);
    assert!(!run.names().contains(&"New calendar".to_owned()));

    // On its way it stands there already, and nothing can be done with it.
    run.waits(vec![change(
        run.work,
        Deed::MakeCalendar,
        "Rowing",
        ON_ITS_WAY,
    )]);
    let line = run.line("Rowing");
    assert!(line.waits && !line.failed);
    assert_eq!(line.spoken_name, "Rowing, Work, waiting to be saved");
    assert_eq!(run.menu(4), []);
    assert!(!run.view.takes(4));
    // The account goes while a name is typed.
    run.menu(6);
    run.view.run_menu("new", false);
    assert_eq!(run.view.face().edit_row, 8);
    let mut work = account(AccountKind::WorkOrSchool, "alex@example.com");
    work.id = run.work;
    run.hear(&Event::Accounts(vec![work]));
    assert_eq!(run.view.face().edit_row, -1);
}

#[test]
fn what_the_server_did_not_take_can_be_tried_again_or_given_up() {
    let mut run = Run::new();
    let failed = Stands::Failed(WhyNot::NoAnswer);
    let change_id = ItemChangeId::from_raw(7).expect("a change");
    run.waits(vec![
        change(run.home, Deed::ChangeCalendar, "Team events", failed),
        change(run.work, Deed::Change, "Team events", failed),
    ]);
    assert!(
        !run.line("Team events").failed,
        "it is another's, or an event"
    );
    run.waits(vec![change(
        run.work,
        Deed::ChangeCalendar,
        "Team events",
        failed,
    )]);
    let line = run.line("Team events");
    assert!(line.failed && !line.waits);
    assert_eq!(line.spoken_name, "Team events, Work, shown, not saved");
    assert_eq!(
        run.menu(2)[..2],
        [("again", String::new()), ("discard", String::new())]
    );
    run.view.run_menu("again", false);
    let again = CalendarCommand::TryAgain { id: change_id };
    assert_eq!(run.view.take_effects(), [Effect::Send(again)]);
    run.view.run_menu("discard", false);
    let let_go = CalendarCommand::LetGo {
        id: change_id,
        knows: ToldGuests::default(),
        with: Vec::new(),
    };
    assert_eq!(run.view.take_effects(), [Effect::Send(let_go)]);
    // Events that were put into it would go too, which is asked first.
    let needed = WaitingChange {
        needed_by: [5, 6]
            .map(|id| ItemChangeId::from_raw(id).expect("a change"))
            .to_vec(),
        ..change(run.work, Deed::ChangeCalendar, "Team events", failed)
    };
    run.waits(vec![needed.clone()]);
    run.menu(2);
    run.view.run_menu("discard", false);
    assert_eq!(
        run.view.take_effects(),
        [Effect::LetGo(Box::new(needed.clone()))]
    );
    // Trying again takes nothing with it.
    run.menu(2);
    run.view.run_menu("again", false);
    let again = CalendarCommand::TryAgain { id: change_id };
    assert_eq!(run.view.take_effects(), [Effect::Send(again)]);

    // A new one, of which nobody knows whether it was made.
    let asks = Stands::Asks(Asks::WasItDone);
    run.waits(vec![change(run.work, Deed::MakeCalendar, "Rowing", asks)]);
    assert!(run.line("Rowing").failed);
    assert_eq!(run.menu(4).len(), 2);
    run.view.run_menu("again", false);
    let go_on = CalendarCommand::Decide {
        id: change_id,
        decision: Decision::GoOn,
        knows: ToldGuests::default(),
    };
    assert_eq!(run.view.take_effects(), [Effect::Send(go_on)]);
    // It went meanwhile.
    run.waits(Vec::new());
    run.view.run_menu("discard", false);
    assert_eq!(run.view.take_effects(), []);
}

#[test]
fn deleting_asks_first_and_once_more_when_more_would_be_lost() {
    let mut run = Run::new();
    run.view.delete_row(2);
    let delete = |knows| ListAct::Delete {
        calendar: id(2),
        knows,
    };
    assert_eq!(run.sent(), delete(None));
    let goes = |events| Goes {
        contents: CalendarContents {
            events,
            is_all: true,
            ..CalendarContents::default()
        },
        new_events_go_to: Some(id(5)),
    };
    run.answers(ListAnswer::AsksToDelete(Box::new(goes(3))));
    assert_eq!(run.view.take_effects(), [Effect::Ask]);
    let face = run.view.face();
    assert_eq!(face.question_title, "Delete “Team events”?");
    assert_eq!(
        face.question_text,
        "Its 3 events are deleted too. This can't be undone."
    );
    assert_eq!(
        face.question_details,
        "New events go to Personal · Calendar from then on."
    );
    run.view.answer(false);
    assert_eq!(run.view.take_effects(), []);
    // It is answered once.
    run.view.answer(true);
    assert_eq!(run.view.take_effects(), []);

    run.view.delete_row(2);
    run.view.take_effects();
    run.answers(ListAnswer::AsksToDelete(Box::new(goes(3))));
    run.view.take_effects();
    run.view.answer(true);
    assert_eq!(run.sent(), delete(Some(goes(3))));
    run.answers(ListAnswer::AsksToDelete(Box::new(goes(4))));
    assert_eq!(run.view.take_effects(), [Effect::Ask]);
    run.view.answer(true);
    assert_eq!(run.sent(), delete(Some(goes(4))));
    run.answers(ListAnswer::Done);
    assert_eq!(run.told(), ("Deleted calendar".to_owned(), None));

    // Gone since it was asked: there is nothing to ask about.
    run.view.delete_row(2);
    run.view.take_effects();
    run.listed.remove(1);
    run.list();
    run.answers(ListAnswer::AsksToDelete(Box::new(goes(3))));
    assert_eq!(run.view.take_effects(), []);
}

#[test]
fn what_cannot_be_deleted_can_be_hidden() {
    let mut run = Run::new();
    run.view.delete_row(1);
    let (text, offer) = run.told();
    assert_eq!(
        text,
        "Invitations to Work arrive in “Calendar”, so it can't be deleted. You can hide it."
    );
    let hide = Command::Calendar(CalendarCommand::List {
        request: run.view.last,
        act: ListAct::Show {
            calendar: id(1),
            is_shown: false,
        },
    });
    assert_eq!(offer, Some(("Hide it", Offer::Send(hide))));
    run.change(1, |one| one.is_hidden = true);
    run.view.delete_row(1);
    let (text, offer) = run.told();
    assert!(text.ends_with("so it can't be deleted."), "{text}");
    assert_eq!(offer, None);
    run.view.delete_row(3);
    assert!(
        run.told()
            .0
            .starts_with("Microsoft doesn't allow “Holidays”")
    );

    for (removal, expected) in [
        (Removal::Offline, "You're offline."),
        (Removal::StillMoving, "An event is still being moved."),
    ] {
        run.change(2, |one| one.offers.delete = removal);
        run.view.delete_row(2);
        assert_eq!(run.told(), (expected.to_owned(), None));
    }
    run.change(2, |one| one.offers.delete = Removal::Going);
    run.view.delete_row(2);
    assert_eq!(run.view.take_effects(), []);
    // It was still possible when the key was pressed.
    run.change(2, |one| one.offers.delete = Removal::Yes);
    run.view.delete_row(2);
    run.view.take_effects();
    run.answers(ListAnswer::Cannot(ListCannot::Offline));
    assert_eq!(run.told().0, "You're offline.");
    run.view.delete_row(2);
    run.view.take_effects();
    // Also when it left the list before the answer came.
    run.listed.remove(1);
    run.list();
    run.answers(ListAnswer::Cannot(ListCannot::Gone));
    assert_eq!(run.told().0, "That calendar isn't there any more.");
}

#[test]
fn whatever_can_t_be_done_with_a_calendar_is_said() {
    let mut run = Run::new();
    for (why, words) in [
        (ListCannot::Gone, "That calendar isn't there any more."),
        (ListCannot::NotAllowed, "That calendar can't do that."),
        (ListCannot::Offline, "You're offline."),
        (ListCannot::StillMoving, "An event is still being moved."),
        (
            ListCannot::HasChanges(1),
            "Changes in this calendar aren't saved online yet. Try again when they are.",
        ),
    ] {
        run.view.use_for_new(id(2));
        run.sent();
        run.answers(ListAnswer::Cannot(why));
        assert_eq!(run.told(), (words.to_owned(), None));
    }
    run.view.use_for_new(id(2));
    run.sent();
    run.answers(ListAnswer::Done);
    assert_eq!(run.view.take_effects(), []);
}

#[test]
fn a_colleague_s_calendar_is_taken_out_and_brought_back() {
    let mut run = Run::new();
    run.menu(4);
    run.view.run_menu("delete", false);
    assert_eq!(run.sent(), ListAct::TakeOut { calendar: id(4) });
    run.answers(ListAnswer::Cannot(ListCannot::HasChanges(2)));
    assert!(run.told().0.starts_with("2 changes in this calendar"));

    run.view.delete_row(4);
    run.sent();
    run.answers(ListAnswer::TakenOut);
    let (text, offer) = run.told();
    assert_eq!(
        text,
        "Took “Mara Lindqvist” out of your list. Mara still has it."
    );
    let back = Command::Calendar(CalendarCommand::List {
        request: run.view.last,
        act: ListAct::BringBack { calendar: id(4) },
    });
    assert_eq!(offer, Some(("Undo", Offer::Send(back))));
    run.answers(ListAnswer::Cannot(ListCannot::NotWritten));
    assert_eq!(run.view.take_effects(), [Effect::Tell(not_done())]);
}

#[test]
fn an_event_can_be_dropped_where_it_can_be_added() {
    let run = Run::new();
    assert!(run.view.takes(1) && run.view.takes(2));
    assert!(!run.view.takes(0) && !run.view.takes(3));
    assert_eq!(run.view.id_of(2), "2");
    assert_eq!(
        run.view.drop_text(2),
        ("Move to Team events".to_owned(), "8+11".to_owned())
    );
}
