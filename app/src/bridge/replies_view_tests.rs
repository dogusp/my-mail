use my_mail_core::{
    AccountKind, Narrowed, Problem, ProblemReason, ReminderOf, RepliesMistake, Timestamp,
};

use super::super::mail_data::tests::account;
use super::super::part_missing::SENTENCE;
use super::super::when::tests::{NOW, calendar};
use super::*;

fn minute(year: u16, month: u8, day: u8, hour: u8) -> LocalMinute {
    LocalMinute {
        year,
        month,
        day,
        hour,
        minute: 0,
    }
}

fn form(mode: RepliesMode) -> RepliesForm {
    RepliesForm {
        mode,
        from: minute(2026, 12, 18, 17),
        until: minute(2027, 1, 4, 8),
        zone: "Europe/Berlin".to_owned(),
        outside: Outside::Anyone,
        organisation: "for colleagues".to_owned(),
        everyone_else: "for the rest".to_owned(),
    }
}

fn page(account: AccountId, mode: RepliesMode) -> RepliesPage {
    RepliesPage {
        account,
        state: RepliesState::Current,
        form: Some(form(mode)),
        revision: 1,
        on: match mode {
            RepliesMode::Off => RepliesOn::Off,
            _ => RepliesOn::On { since: None },
        },
        changed: false,
        saving: false,
        problem: None,
        in_doubt: false,
        mistake: None,
        one_text: false,
        narrowed: None,
        outside_refused: false,
        missing: [false; 2],
    }
}

fn problem(reason: ProblemReason) -> Problem {
    Problem {
        reason,
        details: "503".to_owned(),
    }
}

/// The page of the first of two accounts, seen, as the core tells it.
struct Bench {
    view: RepliesView,
    work: AccountId,
    own: AccountId,
}

impl Bench {
    fn new() -> Self {
        let work = account(AccountKind::WorkOrSchool, "alex@example.com");
        let own = account(AccountKind::Personal, "alex@example.org");
        let mut bench = Self {
            view: RepliesView::default(),
            work: work.id,
            own: own.id,
        };
        bench.event(&Event::Accounts(vec![work, own]));
        bench.view.open();
        bench
    }

    fn with(mode: RepliesMode) -> Self {
        let mut bench = Self::new();
        let effects = bench.told(page(bench.work, mode));
        assert_eq!(effects, [Effect::ContentReplaced]);
        bench
    }

    fn event(&mut self, event: &Event) -> Vec<Effect> {
        self.view
            .apply(event, &calendar(NOW))
            .expect("an event of the page")
    }

    fn told(&mut self, page: RepliesPage) -> Vec<Effect> {
        self.event(&Event::Replies(RepliesEvent::Page(Box::new(page))))
    }

    fn page(&self) -> RepliesPage {
        self.view.page.clone().expect("a page")
    }

    fn face(&self) -> Face {
        self.view.face(&calendar(NOW))
    }

    fn edit(&self, change: impl FnOnce(&mut RepliesForm)) -> Effect {
        let before = self.view.form.clone().expect("a form");
        let mut form = before.clone();
        change(&mut form);
        send(RepliesCommand::Edit {
            account: self.work,
            before,
            form,
        })
    }
}

/// The dialog makes a page anew before the old one has gone, when both happen in one turn.
#[test]
fn a_page_that_goes_late_does_not_empty_the_new_one() {
    let mut bench = Bench::with(RepliesMode::On);
    let account = bench.work;
    assert_eq!(bench.view.open(), [send(RepliesCommand::Open { account })]);
    assert_eq!(bench.view.close(), Vec::new());
    assert_eq!(bench.face().state, "form");
    assert_eq!(bench.view.close(), [send(RepliesCommand::Close)]);
    assert_eq!(bench.face().state, "loading");
}

#[test]
fn the_page_is_read_when_it_is_seen() {
    let work = account(AccountKind::WorkOrSchool, "alex@example.com");
    let id = work.id;
    let mut view = RepliesView::default();
    let told = view.apply(&Event::Accounts(vec![work]), &calendar(NOW));
    assert_eq!(told, Some(Vec::new()), "nobody looks at it");
    let open = send(RepliesCommand::Open { account: id });
    assert_eq!(view.open(), std::slice::from_ref(&open));
    let face = view.face(&calendar(NOW));
    assert_eq!(face.state, "loading");
    assert_eq!(face.page_title, "Getting the automatic replies of Work");
    assert_eq!(face.account_titles, ["Work"]);
    assert_eq!(view.close(), [send(RepliesCommand::Close)]);
    assert_eq!(view.open(), [open], "at the same account");
}

#[test]
fn an_account_is_chosen_by_its_place() {
    let mut bench = Bench::with(RepliesMode::Off);
    let own = bench.own;
    let on = ReminderOf {
        account: own,
        until: None,
    };
    bench.event(&Event::Replies(RepliesEvent::On(vec![on])));
    assert_eq!(bench.face().accounts_on, Switches(vec![false, true]));
    assert!(bench.view.select_account(0).is_empty(), "it is that one");
    assert_eq!(bench.view.select_account(2), [] as [Effect; 0]);
    assert_eq!(bench.view.select_account(-1), [] as [Effect; 0]);
    let open = send(RepliesCommand::Open { account: own });
    assert_eq!(bench.view.select_account(1), std::slice::from_ref(&open));
    assert_eq!(bench.face().account, 1);
    assert_eq!(bench.face().state, "loading");
    // The other account's page comes late.
    let late = Event::Replies(RepliesEvent::Page(Box::new(page(
        bench.work,
        RepliesMode::On,
    ))));
    assert_eq!(bench.view.apply(&late, &calendar(NOW)), None);
    bench.view.select_account(0);
    assert_eq!(bench.view.show_on(), [open], "the reminder leads there");
}

#[test]
fn an_account_removed_while_its_page_is_open_makes_room_for_the_next() {
    let mut bench = Bench::with(RepliesMode::On);
    let left = account(AccountKind::Personal, "alex@example.org");
    let left = my_mail_core::AccountSummary {
        id: bench.own,
        ..left
    };
    let own = bench.own;
    assert_eq!(
        bench.event(&Event::Accounts(vec![left])),
        [send(RepliesCommand::Open { account: own })]
    );
    assert_eq!(bench.face().state, "loading");
    assert_eq!(bench.view.html(), "");
    assert_eq!(bench.event(&Event::Accounts(Vec::new())), [] as [Effect; 0]);
    assert_eq!(bench.view.save(), [] as [Effect; 0]);
    assert_eq!(bench.view.act(ParentWindow::none()), [] as [Effect; 0]);
    assert_eq!(bench.view.set_mode(1), [] as [Effect; 0]);
}

#[test]
fn what_is_off_is_turned_on() {
    let mut bench = Bench::with(RepliesMode::Off);
    let face = bench.face();
    assert_eq!((face.state, face.mode), ("form", 0));
    assert_eq!(
        face.mode_note,
        "Nobody gets an automatic reply. Your last text is kept for the next time."
    );
    assert_eq!((face.save_text, face.can_save), ("", false));
    assert_eq!(
        face.foot_text,
        "Every app that uses this account shows the same."
    );
    assert_eq!(face.text_names, ["Your organisation", "Everyone else"]);
    assert_eq!(bench.view.save(), [] as [Effect; 0]);

    let edit = bench.edit(|form| form.mode = RepliesMode::On);
    assert_eq!(bench.view.set_mode(1), [edit]);
    assert!(bench.view.set_mode(1).is_empty(), "it is so");
    assert_eq!(bench.view.set_mode(3), [] as [Effect; 0]);
    let face = bench.face();
    assert_eq!((face.save_text, face.can_save), ("Turn on", true));
    assert_eq!(
        face.foot_text,
        "Each person gets it once, however often they write."
    );
    let work = bench.work;
    assert_eq!(
        bench.view.save(),
        [send(RepliesCommand::Save { account: work })]
    );
    let mut saving = page(work, RepliesMode::On);
    saving.on = RepliesOn::Off;
    saving.changed = true;
    saving.saving = true;
    assert_eq!(bench.told(saving), [] as [Effect; 0]);
    let face = bench.face();
    assert!(face.saving && !face.can_save && !face.can_discard);
    // What was typed last, before the editor closed, is kept all the same.
    assert_eq!(bench.view.set_html("late".to_owned()).len(), 1);
    let mut on = page(work, RepliesMode::On);
    on.on = RepliesOn::On {
        since: Some(Timestamp::from_unix_millis(NOW)),
    };
    assert_eq!(
        bench.told(on),
        [Effect::Announce("On since today 10:00".to_owned())]
    );
    let face = bench.face();
    assert_eq!((face.save_text, face.can_save), ("Save changes", false));
    assert_eq!(
        (&*face.foot_text, face.foot_kind),
        ("On since today 10:00", "on")
    );
}

#[test]
fn a_change_of_what_is_on_waits_for_save() {
    let mut bench = Bench::with(RepliesMode::On);
    let edit = bench.edit(|form| form.organisation = "new".to_owned());
    assert_eq!(bench.view.set_html("new".to_owned()), [edit]);
    assert_eq!(bench.view.set_html("new".to_owned()), [] as [Effect; 0]);
    assert_eq!(bench.view.html(), "new");
    let mut changed = bench.page();
    changed.changed = true;
    // The form in the answer may be older than what is typed since; the editor keeps its text.
    assert_eq!(bench.told(changed), [] as [Effect; 0]);
    assert_eq!(bench.view.html(), "new");
    let face = bench.face();
    assert!(face.can_save && face.can_discard);
    assert_eq!(face.foot_text, "People still get the text from before.");
    assert_eq!(face.foot_kind, "note");

    let work = bench.work;
    assert_eq!(
        bench.view.discard(),
        [send(RepliesCommand::Discard { account: work })]
    );
    let mut before = page(work, RepliesMode::On);
    before.revision = 2;
    assert_eq!(bench.told(before), [Effect::ContentReplaced]);
    assert_eq!(bench.view.html(), "for colleagues");
}

#[test]
fn off_goes_out_at_once_and_comes_back_when_it_did_not_arrive() {
    let mut bench = Bench::with(RepliesMode::On);
    let account = bench.work;
    let edit = bench.edit(|form| form.mode = RepliesMode::Off);
    let off = send(RepliesCommand::TurnOff { account });
    assert_eq!(bench.view.set_mode(0), [edit.clone(), off.clone()]);
    assert_eq!(bench.face().mode, 0);
    let failed = Event::Replies(RepliesEvent::TurnOffFailed {
        account,
        problem: problem(ProblemReason::NoAnswer),
    });
    let back = bench.edit(|form| form.mode = RepliesMode::On);
    assert_eq!(bench.event(&failed), [back]);
    assert_eq!(bench.face().mode, 1);
    assert_eq!(
        bench.view.apply(&failed, &calendar(NOW)),
        None,
        "from the reminder"
    );

    bench.view.set_mode(0);
    bench.event(&Event::Replies(RepliesEvent::TurnedOff { account }));
    let mut off = page(account, RepliesMode::Off);
    off.revision = 2;
    bench.told(off);
    assert_eq!((bench.face().mode, bench.face().save_text), (0, ""));
}

#[test]
fn the_two_texts_are_edited_one_after_the_other() {
    let mut bench = Bench::with(RepliesMode::On);
    assert!(!bench.face().can_copy_other);
    assert!(bench.view.copy_other().is_empty(), "it is the other");
    assert_eq!(bench.view.select_text(0), [] as [Effect; 0]);
    assert_eq!(bench.view.select_text(2), [] as [Effect; 0]);
    assert_eq!(bench.view.select_text(1), [Effect::ContentReplaced]);
    assert_eq!(bench.view.html(), "for the rest");
    assert!(bench.face().can_copy_other);
    let edit = bench.edit(|form| form.everyone_else = "for colleagues".to_owned());
    assert_eq!(bench.view.copy_other(), [edit, Effect::ContentReplaced]);
    assert!(bench.view.copy_other().is_empty(), "it is the same");
    let edit = bench.edit(|form| form.outside = Outside::Nobody);
    assert_eq!(bench.view.set_audience(2), [edit]);
    assert_eq!(bench.view.set_audience(3), [] as [Effect; 0]);
    let face = bench.face();
    assert_eq!((face.audience, face.text), (2, 1));
    assert_eq!(
        face.unheard_text,
        "People outside your organisation get no automatic reply."
    );
    bench.view.select_text(0);
    assert_eq!(bench.face().unheard_text, "", "colleagues do");
}

#[test]
fn a_personal_account_has_one_text() {
    let mut bench = Bench::with(RepliesMode::On);
    bench.view.select_text(1);
    bench.view.select_account(1);
    let mut own = page(bench.own, RepliesMode::On);
    own.one_text = true;
    bench.told(own);
    assert_eq!(bench.face().text_names, [] as [&str; 0]);
    assert_eq!(bench.view.select_text(1), [] as [Effect; 0]);
    assert_eq!(bench.view.html(), "for colleagues");
}

/// Google answers again after four days, has its own page, and can narrow who gets one.
#[test]
fn an_account_at_google_has_googles_words() {
    let google = account(AccountKind::GoogleWorkspace, "alex@example.net");
    let mut bench = Bench {
        view: RepliesView::default(),
        work: google.id,
        own: google.id,
    };
    bench.event(&Event::Accounts(vec![google.clone()]));
    bench.view.open();
    let one = |mode| RepliesPage {
        one_text: true,
        narrowed: Some(Narrowed::Contacts),
        on: RepliesOn::Off,
        ..page(google.id, mode)
    };
    bench.told(one(RepliesMode::On));
    let face = bench.face();
    assert_eq!(
        face.foot_text,
        "Each person gets it once, and again if they still write after four days."
    );
    assert_eq!(
        face.narrowed_text,
        "At Google it is set that only your contacts get this."
    );
    bench.told(RepliesPage {
        problem: Some(problem(ProblemReason::Busy)),
        ..one(RepliesMode::On)
    });
    assert_eq!(
        bench.face().notice,
        "Couldn't turn on the automatic replies. Google is slow to answer; nobody gets a reply yet."
    );
    bench.told(RepliesPage {
        state: RepliesState::Unavailable(problem(ProblemReason::NoAnswer)),
        form: None,
        ..one(RepliesMode::On)
    });
    assert_eq!(
        bench.face().page_note,
        "Google didn't answer as expected. Trying again usually helps."
    );
    bench.told(RepliesPage {
        state: RepliesState::NotAllowed,
        form: None,
        ..one(RepliesMode::On)
    });
    let face = bench.face();
    // Its link opens the page of whoever is signed in at Google first.
    assert_eq!(
        face.page_note,
        format!(
            "Your organisation decides that. You can set automatic replies\nin Gmail on the web. If another account\nopens, switch to {} there.",
            google.address
        )
    );
    assert_eq!(face.page_action, "Open Gmail on the web");
}

#[test]
fn the_dates_are_changed_on_the_forms_clock() {
    let mut bench = Bench::with(RepliesMode::Between);
    let face = bench.face();
    assert_eq!(face.from_day, "Fri 18 December 2026");
    assert_eq!(face.from_time, "17:00");
    assert_eq!(face.until_day, "Mon 4 January 2027");
    assert_eq!(face.until_time, "08:00");
    assert_eq!(face.zone_text, "Berlin time (UTC+1)");
    let day = Day::new(2026, 12, 20).expect("a day");
    let edit = bench.edit(|form| form.from.day = 20);
    assert_eq!(bench.view.set_day(End::From, day), [edit]);
    let edit = bench.edit(|form| (form.until.hour, form.until.minute) = (9, 15));
    assert_eq!(bench.view.set_time(End::Until, (9, 15)), [edit]);
    let edit = bench.edit(|form| form.zone = "Europe/Lisbon".to_owned());
    assert_eq!(bench.view.set_zone("Europe/Lisbon"), [edit]);
    let face = bench.face();
    assert_eq!(face.from_day, "Sun 20 December 2026");
    assert_eq!(face.until_time, "09:15");
    assert_eq!(face.zone_text, "Lisbon time (UTC+0)");
    bench.view.set_zone("Nowhere/Atall");
    assert_eq!(bench.face().zone_text, "Nowhere/Atall");
    assert_eq!(End::of("from"), Some(End::From));
    assert_eq!(End::of("until"), Some(End::Until));
    assert_eq!(End::of("never"), None);
}

#[test]
fn wrong_dates_get_the_focus_once() {
    let mut bench = Bench::with(RepliesMode::Between);
    let mut changed = bench.page();
    changed.changed = true;
    bench.told(changed.clone());
    bench.view.save();
    let mut wrong = changed.clone();
    wrong.mistake = Some(RepliesMistake::EndBeforeStart);
    assert_eq!(bench.told(wrong.clone()), [Effect::DatesRefused]);
    assert_eq!(bench.face().date_problem, "The end is before the start.");
    assert_eq!(bench.told(wrong.clone()), [] as [Effect; 0]);
    wrong.mistake = Some(RepliesMistake::Over);
    bench.told(wrong);
    assert_eq!(bench.face().date_problem, "The end is already over.");
}

#[test]
fn what_could_not_be_saved_is_kept_and_tried_again() {
    let mut bench = Bench::with(RepliesMode::Off);
    let account = bench.work;
    bench.view.set_mode(1);
    bench.view.save();
    let mut failed = page(account, RepliesMode::On);
    failed.on = RepliesOn::Off;
    failed.changed = true;
    failed.problem = Some(problem(ProblemReason::NoAnswer));
    let words = "Couldn't turn on the automatic replies. Microsoft didn't answer as expected; nobody \
                 gets a reply yet.";
    assert_eq!(bench.told(failed), [Effect::Announce(words.to_owned())]);
    let face = bench.face();
    assert_eq!(face.notice, words);
    assert_eq!(
        (face.notice_kind, face.notice_action),
        ("error", "Try again")
    );
    assert_eq!(face.foot_text, "Your text is kept.");
    assert_eq!(
        bench.view.act(ParentWindow::none()),
        [send(RepliesCommand::TryAgain { account })]
    );
    assert!(bench.view.asked, "its answer is told, too");
}

#[test]
fn an_organisation_can_keep_them_inside() {
    let mut bench = Bench::with(RepliesMode::On);
    let mut inside = bench.page();
    inside.outside_refused = true;
    bench.told(inside);
    let face = bench.face();
    assert_eq!(face.notice_kind, "warning");
    assert!(face.notice.starts_with("Your organisation doesn't allow"));
    assert_eq!(face.notice_action, "");
    assert_eq!(bench.view.act(ParentWindow::none()), [] as [Effect; 0]);
}

#[test]
fn offline_the_form_rests() {
    let mut bench = Bench::with(RepliesMode::On);
    let mut fixed = bench.page();
    fixed.state = RepliesState::AsOf {
        read_at: Timestamp::from_unix_millis(NOW - 90 * 60_000),
    };
    bench.told(fixed);
    let face = bench.face();
    assert_eq!(face.state, "fixed");
    assert_eq!(
        face.notice,
        "You're offline. This is how it was at 08:30; it can be changed when you're back online."
    );
    assert_eq!(face.notice_kind, "offline");
    assert_eq!(
        (face.save_text, &*face.foot_text, face.mode_note),
        ("", "", "")
    );
    assert_eq!(bench.view.set_mode(0), [] as [Effect; 0]);
    // What was typed last, before the editor closed, is kept all the same.
    assert_eq!(bench.view.set_html("new".to_owned()).len(), 1);
    assert_eq!(bench.view.save(), [] as [Effect; 0]);
    assert_eq!(bench.view.discard(), [] as [Effect; 0]);
}

#[test]
fn what_cannot_be_read_is_never_a_form() {
    let mut bench = Bench::with(RepliesMode::On);
    let account = bench.work;
    let mut failed = bench.page();
    failed.form = None;
    failed.state = RepliesState::Unavailable(problem(ProblemReason::NoAnswer));
    bench.told(failed.clone());
    let face = bench.face();
    assert_eq!(face.state, "failed");
    assert_eq!(
        face.page_title,
        "Couldn't get the automatic replies of Work"
    );
    assert_eq!(
        face.page_note,
        "Microsoft didn't answer as expected. Trying again usually helps."
    );
    assert_eq!(face.page_action, "Try again");
    assert_eq!(
        bench.view.act(ParentWindow::none()),
        [send(RepliesCommand::TryAgain { account })]
    );
    failed.state = RepliesState::NotAllowed;
    bench.told(failed);
    let face = bench.face();
    assert_eq!(face.state, "not-allowed");
    assert_eq!(face.page_title, "Work doesn't let my-mail change this");
    assert_eq!(face.page_action, "Open Outlook on the web");
    let window = ParentWindow::none();
    assert_eq!(
        bench.view.act(window.clone()),
        [send(RepliesCommand::OpenOnTheWeb { account, window })]
    );
    let url = "https://outlook.office.com/mail/".to_owned();
    let effects = bench.event(&Event::Replies(RepliesEvent::LinkFailed {
        url: url.clone(),
    }));
    assert!(matches!(
        &effects[..],
        [Effect::Tell(Notice { error: true, offer: Some(("Copy the link", Offer::Copy(link))), .. })]
            if *link == url
    ));
    // The form comes back with its text, which the editor still has.
    let back = page(account, RepliesMode::On);
    assert_eq!(bench.told(back), []);
    assert_eq!(bench.face().state, "form");
}

#[test]
fn a_time_is_chosen_or_typed() {
    let calendar = calendar(NOW);
    let rows = TimesView::rows(&calendar);
    assert_eq!(rows.len(), 48);
    assert_eq!(
        (&*rows[0], &*rows[17], &*rows[47]),
        ("00:00", "08:30", "23:30")
    );
    let mut view = TimesView::default();
    view.open(End::Until, (9, 15));
    let face = view.face(&calendar);
    assert_eq!(
        (&*face.value, face.marked_row, face.problem),
        ("09:15", 18, "")
    );
    assert_eq!(view.take(), Some((End::Until, (9, 15))));
    view.move_mark(1);
    assert_eq!(view.face(&calendar).value, "09:30");
    view.move_mark(-100);
    assert_eq!(view.face(&calendar).marked_text, "00:00");
    view.move_mark(i32::MAX);
    assert_eq!(view.take(), Some((End::Until, (23, 30))));
    view.typed("8:");
    assert_eq!(view.face(&calendar).problem, "Type a time like 08:00.");
    assert_eq!(view.take(), None);
    view.typed("7");
    assert_eq!(view.take(), Some((End::Until, (7, 0))));
    assert_eq!(view.choose(16), Some((End::Until, (8, 0))));
    assert_eq!(view.choose(48), None);
    assert_eq!(view.choose(-1), None);
}

/// The calendar's second time zone can be none.
#[test]
fn none_stands_before_ones_own_zones() {
    let zone = |city: &str, is_computers| Zone {
        id: format!("Europe/{city}"),
        city: city.to_owned(),
        offset_minutes: 60,
        is_computers,
        is_mailboxes: false,
    };
    let berlin = || zone("Berlin", true);
    let mut view = ZonesView::with_none();
    assert_eq!(view.query(""), "");
    view.told(&[berlin()]);
    let cities = |view: &ZonesView| -> Vec<String> {
        view.rows().iter().map(|row| row.city.clone()).collect()
    };
    assert_eq!(cities(&view), ["None", "Berlin"]);
    assert_eq!(view.face().marked_text, "None");
    assert_eq!(view.choose(0), Some(""));
    assert_eq!(view.choose(1), Some("Europe/Berlin"));

    // What matches comes first.
    assert_eq!(view.query(" No "), "No");
    assert_eq!(view.choose(0), None, "until the answer is there");
    view.told(&[berlin(), zone("Novosibirsk", false)]);
    assert_eq!(cities(&view), ["Novosibirsk", "None", "Berlin"]);
    assert_eq!(
        (view.rows()[1].marks.as_str(), view.rows()[1].separated),
        ("0+2", true)
    );
    assert_eq!(view.face().empty_text, "");

    view.query("lisb");
    view.told(&[berlin(), zone("Lisbon", false)]);
    assert_eq!(cities(&view), ["Lisbon", "Berlin"]);
}

#[test]
fn the_zones_that_match_stand_over_ones_own() {
    let zone = |city: &str, offset_minutes, is_computers, is_mailboxes| Zone {
        id: format!("Europe/{city}"),
        city: city.to_owned(),
        offset_minutes,
        is_computers,
        is_mailboxes,
    };
    let berlin = || zone("Berlin", 60, true, false);
    let london = || zone("London", 0, false, true);
    let mut view = ZonesView::default();
    let find = |text: &str| {
        Command::Replies(RepliesCommand::FindZone {
            text: text.to_owned(),
        })
    };
    assert_eq!(view.face().marked_row, -1);
    assert_eq!(view.search(""), find(""));
    view.told(&[berlin(), london()]);
    assert!(view.rows().iter().all(|row| row.heading.is_empty()));
    assert_eq!(view.face().empty_text, "");
    assert_eq!(view.face().marked_text, "Berlin, this computer · UTC+1");

    assert_eq!(view.search(" lis "), find("lis"));
    view.told(&[berlin(), london(), zone("Lisbon", 0, false, false)]);
    let rows = view.rows();
    assert_eq!(rows[0].city, "Lisbon");
    assert_eq!(rows[0].marks, "0+3");
    assert_eq!((rows[0].heading, rows[0].separated), ("Matches", false));
    assert_eq!((rows[1].heading, rows[1].separated), ("", true));
    assert!(!rows[2].separated);
    view.move_mark(2);
    assert_eq!(view.face().marked_row, 2);
    view.move_mark(5);
    assert_eq!(view.face().marked_row, 2);
    assert_eq!(view.choose(0), Some("Europe/Lisbon"));
    assert_eq!(view.choose(3), None);
    assert_eq!(view.choose(-1), None);

    view.search("nowhere");
    view.told(&[berlin(), london()]);
    assert_eq!(
        view.face().empty_text,
        "No city or time zone matches “nowhere”."
    );
    view.search("berl");
    view.told(&[berlin(), london()]);
    assert_eq!(view.face().empty_text, "", "one's own matches");
}

#[test]
fn what_became_of_a_save_is_not_claimed_before_it_is_known() {
    let mut bench = Bench::with(RepliesMode::Off);
    let work = bench.work;
    let effects = bench.view.set_mode(1);
    assert_eq!(effects.len(), 1);
    let form = bench.view.form.clone();
    let page = |change: fn(&mut RepliesPage)| {
        let mut page = RepliesPage {
            form: form.clone(),
            changed: true,
            ..page(work, RepliesMode::Off)
        };
        change(&mut page);
        page
    };
    bench.told(page(|_| {}));
    assert_eq!(bench.view.save().len(), 1);
    bench.told(page(|page| page.saving = true));
    let unsure = "my-mail isn't sure your last change was saved.";
    let effects = bench.told(page(|page| page.in_doubt = true));
    assert_eq!(effects, [Effect::Announce(unsure.to_owned())]);
    let face = bench.face();
    assert_eq!((face.state, face.notice.as_str()), ("form", unsure));
    assert_eq!(
        (face.notice_kind, face.notice_action, face.mode_note),
        ("warning", "Look again", "")
    );
    assert_eq!(face.foot_text, "Your text is kept.");
    let look = send(RepliesCommand::TryAgain { account: work });
    assert_eq!(bench.view.act(ParentWindow::none()), [look]);
    // Told once, however often it is looked for.
    assert_eq!(bench.told(page(|page| page.in_doubt = true)), []);
    let effects = bench.told(page(|page| {
        page.changed = false;
        page.on = RepliesOn::On { since: None };
    }));
    assert_eq!(effects, [Effect::Announce("On".to_owned())]);
    assert_eq!(bench.face().notice, "");
}

#[test]
fn what_was_typed_last_is_kept_whatever_the_page_shows() {
    let mut bench = Bench::with(RepliesMode::On);
    let account = bench.work;
    let typed = |bench: &mut Bench, text: &str| {
        let view = &bench.view;
        let before = view.form.clone().or(view.hidden.clone()).unwrap();
        let mut form = form(RepliesMode::On);
        text.clone_into(&mut form.organisation);
        let kept = send(RepliesCommand::Edit {
            account,
            before,
            form,
        });
        assert_eq!(bench.view.set_html(text.to_owned()), [kept], "{text}");
    };
    // The connection went while the typing did not rest yet.
    bench.told(RepliesPage {
        state: RepliesState::AsOf {
            read_at: my_mail_core::Timestamp::now(),
        },
        ..page(account, RepliesMode::On)
    });
    typed(&mut bench, "offline");
    for state in [
        RepliesState::Loading,
        RepliesState::Unavailable(problem(ProblemReason::NoAnswer)),
    ] {
        bench.told(RepliesPage {
            state,
            form: None,
            ..page(account, RepliesMode::On)
        });
        let shown = bench.face().state;
        typed(&mut bench, shown);
    }
    // Of another account it is not.
    bench.view.show(bench.own);
    assert_eq!(bench.view.set_html("late".to_owned()), []);
}

/// Another device changed something while the caret was in the text.
#[test]
fn only_another_text_is_loaded_again() {
    let mut bench = Bench::with(RepliesMode::On);
    let mut now = page(bench.work, RepliesMode::On);
    let mut tell = |change: &dyn Fn(&mut RepliesForm)| {
        now.revision += 1;
        change(now.form.as_mut().unwrap());
        bench.told(now.clone())
    };
    assert_eq!(tell(&|form| form.outside = Outside::Nobody), []);
    let other = |form: &mut RepliesForm| form.everyone_else = "elsewhere".to_owned();
    assert_eq!(tell(&other), [], "it is not the one that is edited");
    let this = |form: &mut RepliesForm| form.organisation = "elsewhere".to_owned();
    assert_eq!(tell(&this), [Effect::ContentReplaced]);
    let face = bench.face();
    assert_eq!((face.audience, bench.view.html()), (2, "elsewhere"));
}

/// The editor may have more than was handed over: "Discard" loads the text even where it is the same here.
#[test]
fn discarding_loads_the_text_whatever_was_told_of_it() {
    let mut bench = Bench::with(RepliesMode::On);
    let mut changed = bench.page();
    changed.changed = true;
    bench.told(changed);
    assert_eq!(bench.view.discard().len(), 1);
    let mut back = page(bench.work, RepliesMode::On);
    back.revision = 2;
    assert_eq!(bench.told(back.clone()), [Effect::ContentReplaced]);
    back.revision = 3;
    assert_eq!(bench.told(back), [], "once");
}

/// The page with a text of which a part is missing.
fn part_missing(missing: [bool; 2]) -> (Bench, Vec<Effect>) {
    let mut bench = Bench::new();
    let effects = bench.told(RepliesPage {
        missing,
        ..page(bench.work, RepliesMode::On)
    });
    (bench, effects)
}

#[test]
fn a_text_that_is_not_whole_says_so_and_the_core_hears_that_it_was_seen() {
    let (mut bench, effects) = part_missing([false, true]);
    let shown = |account, everyone_else| {
        send(RepliesCommand::MissingShown {
            account,
            everyone_else,
        })
    };
    let everyone_else = shown(bench.work, true);
    // Nothing is said of a text that is not on the page.
    assert_eq!(effects, [Effect::ContentReplaced]);
    assert_eq!(bench.face().text_missing, "");
    assert_eq!(
        bench.view.select_text(1),
        [Effect::ContentReplaced, everyone_else.clone()]
    );
    assert_eq!(bench.face().text_missing, SENTENCE);
    // The core forgets it when the server's text is another: each page is answered.
    let next = RepliesPage {
        missing: [false, true],
        ..page(bench.work, RepliesMode::On)
    };
    assert_eq!(bench.told(next), [everyone_else]);
    assert_eq!(bench.told(page(bench.work, RepliesMode::On)), []);
    assert_eq!(bench.face().text_missing, "");
    // The first text is there when the page opens.
    let (bench, effects) = part_missing([true, false]);
    assert_eq!(effects, [Effect::ContentReplaced, shown(bench.work, false)]);
    assert_eq!(bench.face().text_missing, SENTENCE);
}

#[test]
fn what_was_pasted_as_words_says_so_as_long_as_it_is_on_the_page() {
    let (mut bench, _) = part_missing([false; 2]);
    assert_eq!(bench.view.pasted_in_part(), []);
    assert_eq!(bench.face().text_missing, SENTENCE);
    bench.view.select_text(1);
    assert_eq!(bench.face().text_missing, "");
}
