use my_mail_core::keys::{FileTrouble, KeysWork, PersonKey};

use my_mail_core::protection::Signer;

use super::super::when::tests::{NOW, calendar};
use super::*;

const HOUR: i64 = 60 * 60 * 1000;
const DAY: i64 = 24 * HOUR;

const MATEO: &str = "mateo.ortiz@example.net";
const LENA: &str = "lena.fischer@example.com";

fn at(millis: i64) -> Timestamp {
    Timestamp::from_unix_millis(millis)
}

fn key(no: u8) -> KeyRef {
    KeyRef::smime(&[no; 32], &[no; 40])
}

fn one(no: u8, seen: i64, standing: KeyStanding) -> PersonKey {
    PersonKey {
        key: key(no),
        groups: "7C4109AED2F855B3E6102B9D84CAF13760DEA952".to_owned(),
        first_seen: at(seen),
        last_seen: at(NOW - 15 * DAY),
        standing,
        over: None,
        is_read: true,
        was_asked_for: false,
    }
}

fn person(name: &str, address: &str, state: PersonState, keys: Vec<PersonKey>) -> PersonRow {
    PersonRow {
        address: address.to_owned(),
        name: DisplayName::new(name),
        state,
        is_always: false,
        keys,
    }
}

fn mateo() -> PersonRow {
    let older = one(2, NOW - 60 * DAY, KeyStanding::Compared(at(NOW - 59 * DAY)));
    let new = one(1, NOW - HOUR, KeyStanding::Seen);
    person("Mateo Ortiz", MATEO, PersonState::New, vec![new, older])
}

fn lena() -> PersonRow {
    let by = DisplayName::new("Example Ltd");
    let key = one(3, NOW - DAY, KeyStanding::Vouched(by.clone()));
    let state = PersonState::VouchedFor(by);
    person("Lena Fischer", LENA, state, vec![key])
}

fn company() -> CompanyRow {
    CompanyRow {
        id: [9; 32],
        name: DisplayName::new("Example Ltd"),
        since: at(NOW),
        ended: None,
    }
}

fn page() -> PeoplePage {
    PeoplePage {
        people: vec![lena(), mateo()],
        companies: vec![company()],
        problem: None,
    }
}

fn hear(view: &mut PeopleKeysView, event: KeysEvent) {
    view.apply(&Event::Keys(event));
}

fn opened() -> PeopleKeysView {
    let mut view = PeopleKeysView::default();
    view.open();
    assert_eq!(sent(&mut view).1, KeysCommand::OpenPeople);
    hear(&mut view, KeysEvent::People(page()));
    view
}

fn with_mateo() -> PeopleKeysView {
    let mut view = opened();
    assert!(view.open_row(1));
    view
}

/// The one command that was sent, with its number.
fn sent(view: &mut PeopleKeysView) -> (KeysTask, KeysCommand) {
    let mut effects = view.take_effects();
    assert_eq!(effects.len(), 1, "{effects:?}");
    match effects.remove(0) {
        Effect::Send(Command::Keys(task, command)) => (task, command),
        other => panic!("no command for keys: {other:?}"),
    }
}

fn told(view: &mut PeopleKeysView) -> Notice {
    let mut effects = view.take_effects();
    assert_eq!(effects.len(), 1, "{effects:?}");
    match effects.remove(0) {
        Effect::Tell(notice) => notice,
        other => panic!("no toast: {other:?}"),
    }
}

fn done(view: &mut PeopleKeysView, task: KeysTask, done: KeysDone) {
    hear(view, KeysEvent::Done { task, done });
}

fn not_done(view: &mut PeopleKeysView, task: KeysTask, why: KeyTrouble) {
    let what = KeysWork::AddPeople;
    hear(view, KeysEvent::NotDone { task, what, why });
}

fn face(view: &PeopleKeysView) -> Face {
    view.face(&calendar(NOW))
}

/// Chooses a file for what the chooser was opened for just now.
fn choose(view: &mut PeopleKeysView) {
    let mut effects = view.take_effects();
    let Some(Effect::Send(Command::ChooseFile { request, .. })) = effects.pop() else {
        panic!("the file chooser");
    };
    let other = Chosen::Path("other".into());
    // Another object's file is not ours.
    view.apply(&Event::FileChosen {
        request: request + 1,
        chosen: other,
    });
    assert_eq!(view.take_effects(), []);
    view.apply(&Event::FileChosen {
        request,
        chosen: Chosen::Path("keys.asc".into()),
    });
}

#[test]
fn the_rows_are_people_then_companies() {
    let view = opened();
    let rows = view.rows(&calendar(NOW));
    let said: Vec<_> = rows
        .iter()
        .map(|row| (row.name.as_str(), row.said.icon, row.said.text.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            ("Lena Fischer", "check", "Vouched for by Example Ltd"),
            ("Mateo Ortiz", "warning", "New key, not compared"),
            ("Example Ltd", "check", "Trusted by you on 17 December"),
        ]
    );
    assert_eq!(
        (rows[1].address.as_str(), &*rows[1].initials),
        (MATEO, "MO")
    );
    assert!(rows[2].is_company && rows[2].address.is_empty());
}

#[test]
fn every_state_has_its_words() {
    let calendar = calendar(NOW);
    let ended = KeyOver::Ended((NOW - 16 * DAY) / 1000);
    let withdrawn = |when, is_unchecked| KeyOver::Withdrawn {
        when,
        is_retired: false,
        is_unchecked,
    };
    for (known, icon, text) in [
        (PersonState::NotYet, "", ""),
        (
            PersonState::Compared(at(NOW - 38 * DAY)),
            "check",
            "Compared on 9 November",
        ),
        (
            PersonState::VouchedFor(DisplayName::new("")),
            "check",
            "Vouched for",
        ),
        (PersonState::NotCompared, "key", "Not compared"),
        (PersonState::Over(ended), "warning", "Ended on 1 December"),
        (
            PersonState::Over(withdrawn(Some((NOW - 16 * DAY) / 1000), false)),
            "warning",
            "Withdrawn on 1 December",
        ),
        (
            PersonState::Over(withdrawn(None, false)),
            "warning",
            "Withdrawn",
        ),
        (
            PersonState::Over(withdrawn(None, true)),
            "warning",
            "May have been withdrawn",
        ),
        (
            PersonState::Over(KeyOver::NotForMail),
            "warning",
            "Can't be used for encrypted mail",
        ),
        (PersonState::NotTheirs, "close", "Not Mateo's key"),
    ] {
        let person = person("Mateo Ortiz", MATEO, known, Vec::new());
        assert_eq!(state(&person, &calendar), Said::new(icon, text));
    }
    let mut over = company();
    over.ended = Some((NOW - 16 * DAY) / 1000);
    assert_eq!(super::company(&over, &calendar).text, "Ended on 1 December");
}

#[test]
fn it_searches_names_and_addresses_and_offers_to_look_for_who_is_not_here() {
    let mut view = opened();
    assert_eq!(face(&view).state, "rows");
    view.search(" ORTIZ ");
    assert_eq!(view.rows(&calendar(NOW)).len(), 1);
    // The row of the shown list, not of all.
    assert!(view.open_row(0));
    assert_eq!(face(&view).person, "Mateo Ortiz");
    view.leave_person();
    view.search("example ltd");
    assert!(view.rows(&calendar(NOW))[0].is_company);
    assert!(!view.open_row(0));
    view.search("paul@example.com");
    let shown = face(&view);
    assert_eq!(
        (shown.state, shown.wanted.as_str()),
        ("not-found", "paul@example.com")
    );
    assert_eq!(shown.empty_text, "Nobody matches “paul@example.com”.");
    assert!(shown.can_search);
    view.search("paul");
    assert_eq!(face(&view).wanted, "");
    // Nothing of this asked anybody.
    assert_eq!(view.take_effects(), []);
}

#[test]
fn nobody_and_not_knowing_are_two_things() {
    let mut view = PeopleKeysView::default();
    assert_eq!(face(&view).state, "loading");
    // Before it is open nothing is shown.
    hear(&mut view, KeysEvent::People(page()));
    assert_eq!(face(&view).state, "loading");
    view.open();
    hear(&mut view, KeysEvent::People(PeoplePage::default()));
    assert_eq!((face(&view).state, face(&view).can_search), ("none", false));
    let problem = Some(KeyTrouble::Damaged);
    let failed = PeoplePage {
        problem,
        ..PeoplePage::default()
    };
    hear(&mut view, KeysEvent::People(failed));
    let shown = face(&view);
    assert_eq!(shown.state, "failed");
    assert_eq!(
        shown.failure,
        "my-mail couldn't read its data on this computer."
    );
    // Who is here is shown whatever doesn't work.
    let problem = Some(KeyTrouble::NotHere("no landlock".to_owned()));
    hear(
        &mut view,
        KeysEvent::People(PeoplePage { problem, ..page() }),
    );
    let shown = face(&view);
    assert_eq!(
        (shown.state, &*shown.failure),
        ("rows", "Encryption doesn't work on this computer")
    );
}

#[test]
fn a_person_has_his_keys_with_what_is_known() {
    let view = with_mateo();
    let shown = face(&view);
    assert_eq!(
        (
            &*shown.person,
            &*shown.person_address,
            &*shown.person_note,
            &*shown.wanted
        ),
        ("Mateo Ortiz", MATEO, "2 keys", MATEO)
    );
    assert_eq!(shown.always_text, "Always encrypt to Mateo");
    assert_eq!(
        shown.person_hint,
        "Until you compare the new key, my-mail asks before it encrypts to Mateo."
    );
    let lines: Vec<_> = shown
        .person_keys
        .iter()
        .map(|line| (line.name, line.text.as_str(), line.action))
        .collect();
    assert_eq!(
        lines,
        [
            ("New certificate", "First seen today at 09:00", "Compare…"),
            (
                "Older certificate",
                "Compared on 19 October, used until 2 December",
                "Show"
            ),
        ]
    );
    let mut alone = lena();
    alone.keys[0].key = key(4);
    let calendar = calendar(NOW);
    assert_eq!(line(&alone, 0, &calendar).name, "Certificate");
    alone.keys[0].standing = KeyStanding::NotTheirs;
    let refused = line(&alone, 0, &calendar);
    assert_eq!(
        (&*refused.text, refused.action),
        ("Not Lena's key", "Compare again…")
    );
    alone.keys[0].standing = KeyStanding::Seen;
    alone.keys[0].over = Some(KeyOver::Withdrawn {
        when: None,
        is_retired: false,
        is_unchecked: false,
    });
    let gone = line(&alone, 0, &calendar);
    assert_eq!(
        (&*gone.text, gone.action),
        ("First seen on 16 December · Withdrawn", "Show")
    );
}

/// What is said belongs to the key whose groups were read, and only its answer closes the step.
#[test]
fn comparing_is_about_the_key_on_the_screen() {
    let mut view = with_mateo();
    view.press(0, &calendar(NOW));
    let shown = face(&view);
    assert_eq!(
        (shown.step, &*shown.title),
        ("compare", "Is this Mateo's key?")
    );
    assert!(shown.message.contains("read the ten groups"));
    assert_eq!((shown.groups.0.len(), shown.groups_note), (2, ""));
    // A newer key came meanwhile and stands first now.
    let mut newer = page();
    let newest = one(5, NOW, KeyStanding::Seen);
    newer.people[1].keys.insert(0, newest);
    hear(&mut view, KeysEvent::People(newer));
    view.say(true);
    let (task, command) = sent(&mut view);
    let same = KeyWord::Same;
    let (address, key) = (MATEO.to_owned(), key(1));
    let wanted = KeysCommand::SayOfKey {
        address: address.clone(),
        key: key.clone(),
        word: same,
    };
    assert_eq!(command, wanted);
    assert!(face(&view).busy);
    view.say(false);
    assert_eq!(view.take_effects(), []);
    let said = KeysDone::Said {
        address,
        key,
        word: same,
    };
    done(&mut view, KeysTask::next(), said.clone());
    assert_eq!(face(&view).step, "compare");
    done(&mut view, task, said);
    assert_eq!(face(&view).step, "");
}

#[test]
fn a_late_answer_leaves_the_next_step_alone() {
    let mut view = with_mateo();
    view.press(0, &calendar(NOW));
    view.say(false);
    let (task, _) = sent(&mut view);
    view.close_step();
    view.press(1, &calendar(NOW));
    assert_eq!(face(&view).step, "show");
    let word = KeyWord::Other;
    let said = KeysDone::Said {
        address: MATEO.to_owned(),
        key: key(1),
        word,
    };
    done(&mut view, task, said);
    assert_eq!(face(&view).step, "show");
    // One that fails for a step that is gone is told.
    view.close_step();
    view.press(0, &calendar(NOW));
    view.say(true);
    let (task, _) = sent(&mut view);
    view.close_step();
    not_done(&mut view, task, KeyTrouble::Damaged);
    assert!(told(&mut view).error);
}

/// The user would never learn that a refused key wasn't refused, and the next dialog would seem to have failed.
#[test]
fn a_word_that_was_not_saved_is_told_of_its_own_key() {
    let words = "It couldn't be saved that this isn't Mateo's key. The disk is full.";
    for next in ["none", "show", "the same", "gone"] {
        let mut view = with_mateo();
        view.press(0, &calendar(NOW));
        view.say(false);
        let (task, _) = sent(&mut view);
        view.close_step();
        match next {
            "show" => view.press(1, &calendar(NOW)),
            "the same" => view.press(0, &calendar(NOW)),
            "gone" => {
                let mut nobody = page();
                nobody.people.remove(1);
                hear(&mut view, KeysEvent::People(nobody));
            }
            _ => {}
        }
        let step = face(&view).step;
        not_done(&mut view, task, KeyTrouble::DiskFull);
        let notice = told(&mut view);
        assert!(notice.error);
        assert_eq!(notice.text, words, "{next}");
        let shown = face(&view);
        assert_eq!((shown.step, &*shown.problem), (step, ""), "{next}");
    }
    // In its own dialog it is said there, and nowhere else.
    let mut view = with_mateo();
    view.press(0, &calendar(NOW));
    view.say(false);
    let (task, _) = sent(&mut view);
    not_done(&mut view, task, KeyTrouble::DiskFull);
    assert_eq!(face(&view).problem, "The disk is full.");
    assert_eq!(view.take_effects(), []);
}

/// What is under way for a dialog that was closed holds up no other.
#[test]
fn the_next_dialog_is_not_busy_with_the_last_one() {
    let mut view = with_mateo();
    view.press(0, &calendar(NOW));
    view.say(false);
    let (first, _) = sent(&mut view);
    view.close_step();
    view.press(0, &calendar(NOW));
    assert!(!face(&view).busy);
    view.say(true);
    let (second, _) = sent(&mut view);
    let said = |word| KeysDone::Said {
        address: MATEO.to_owned(),
        key: key(1),
        word,
    };
    done(&mut view, first, said(KeyWord::Other));
    assert_eq!((face(&view).step, face(&view).busy), ("compare", true));
    done(&mut view, second, said(KeyWord::Same));
    assert_eq!(face(&view).step, "");
}

#[test]
fn a_question_about_a_company_waits_until_no_dialog_is_open() {
    let mut view = with_mateo();
    view.choose_file(ParentWindow::default());
    choose(&mut view);
    let (asked, _) = sent(&mut view);
    view.press(0, &calendar(NOW));
    let companies = vec![offered(1, "Example Ltd"), offered(2, "Example Group")];
    done(&mut view, asked, KeysDone::CompanyFound(companies));
    assert_eq!(face(&view).step, "compare");
    view.say(true);
    let (task, _) = sent(&mut view);
    let said = KeysDone::Said {
        address: MATEO.to_owned(),
        key: key(1),
        word: KeyWord::Same,
    };
    done(&mut view, task, said);
    assert_eq!(face(&view).title, "Trust Example Ltd's certificate?");
    // What is said of the first is not said of the second.
    view.trust();
    let (task, _) = sent(&mut view);
    view.close_step();
    assert_eq!(face(&view).title, "Trust Example Group's certificate?");
    not_done(&mut view, task, KeyTrouble::DiskFull);
    assert_eq!(face(&view).problem, "");
    assert_eq!(
        told(&mut view).text,
        "It couldn't be saved that you trust Example Ltd's certificate. The disk is full."
    );
    view.close_step();
    assert_eq!(face(&view).step, "");
}

/// A page that was closed and opened again is another one.
#[test]
fn what_the_last_page_asked_for_is_not_for_this_one() {
    for is_found in [true, false] {
        let mut view = opened();
        view.choose_file(ParentWindow::default());
        choose(&mut view);
        let (asked, _) = sent(&mut view);
        view.leave();
        view.open();
        view.take_effects();
        hear(&mut view, KeysEvent::People(page()));
        if is_found {
            let companies = vec![offered(1, "Example Ltd")];
            done(&mut view, asked, KeysDone::CompanyFound(companies));
            assert_eq!(view.take_effects(), []);
        } else {
            not_done(&mut view, asked, KeyTrouble::DiskFull);
            assert_eq!(told(&mut view).text, "The disk is full.");
        }
        let shown = face(&view);
        assert_eq!((shown.step, &*shown.file_problem), ("", ""));
    }
}

#[test]
fn a_step_whose_key_is_gone_closes() {
    let mut view = with_mateo();
    view.press(0, &calendar(NOW));
    let mut left = page();
    left.people[1].keys.remove(0);
    hear(&mut view, KeysEvent::People(left));
    assert_eq!(
        (face(&view).step, &*face(&view).person),
        ("", "Mateo Ortiz")
    );
    let mut nobody = page();
    nobody.people.remove(1);
    hear(&mut view, KeysEvent::People(nobody));
    assert_eq!(face(&view).person, "");
}

#[test]
fn long_fingerprints_have_sixteen_groups_and_a_word_about_others() {
    let mut page = page();
    page.people[1].keys[0].groups = "AB".repeat(32);
    let mut view = PeopleKeysView::default();
    view.open();
    hear(&mut view, KeysEvent::People(page));
    view.open_row(1);
    view.press(0, &calendar(NOW));
    let shown = face(&view);
    assert!(shown.message.contains("read the sixteen groups"));
    assert_eq!((shown.groups.0.len(), shown.spoken.len()), (4, 4));
    assert!(
        shown
            .groups_note
            .starts_with("Another program may group them differently.")
    );
}

#[test]
fn a_person_is_removed_with_a_way_back() {
    let mut view = with_mateo();
    view.remove_person();
    let (task, command) = sent(&mut view);
    let address = MATEO.to_owned();
    assert_eq!(
        command,
        KeysCommand::RemovePerson {
            address: address.clone()
        }
    );
    let shown = face(&view);
    assert_eq!((&*shown.person, view.rows(&calendar(NOW)).len()), ("", 2));
    done(&mut view, task, KeysDone::PersonRemoved { address });
    let notice = told(&mut view);
    assert_eq!(notice.text, "The keys of Mateo Ortiz were removed");
    assert!(notice.undoable);
    let Some(("Undo", Offer::Send(Command::Keys(undo, command)))) = notice.offer else {
        panic!("a way back");
    };
    assert_eq!(command, KeysCommand::UndoRemoval { removal: task });
    // It fails after the page was closed: that is told all the same.
    view.leave();
    let _ = view.take_effects();
    not_done(&mut view, undo, KeyTrouble::Changed);
    assert!(told(&mut view).error);
}

#[test]
fn what_could_not_be_removed_comes_back() {
    let mut view = opened();
    view.remove_row(1);
    assert_eq!(view.take_effects(), [], "a person has no button here");
    view.remove_row(2);
    let (task, command) = sent(&mut view);
    assert_eq!(command, KeysCommand::RemoveCompany { company: [9; 32] });
    assert_eq!(view.rows(&calendar(NOW)).len(), 2);
    not_done(&mut view, task, KeyTrouble::DiskFull);
    let effects = view.take_effects();
    assert!(matches!(&effects[0], Effect::Tell(notice) if notice.error));
    assert!(matches!(
        &effects[1],
        Effect::Send(Command::Keys(_, KeysCommand::OpenPeople))
    ));
}

#[test]
fn the_switch_moves_at_once_and_back_when_it_fails() {
    let mut view = with_mateo();
    view.set_always(false);
    assert_eq!(view.take_effects(), []);
    view.set_always(true);
    let (first, _) = sent(&mut view);
    assert!(face(&view).always);
    // An older page doesn't move it back.
    hear(&mut view, KeysEvent::People(page()));
    assert!(face(&view).always);
    not_done(&mut view, first, KeyTrouble::Damaged);
    assert!(!face(&view).always);
    assert!(told(&mut view).error);

    view.set_always(true);
    let (task, _) = sent(&mut view);
    let address = MATEO.to_owned();
    done(
        &mut view,
        task,
        KeysDone::Always {
            address,
            is_on: true,
        },
    );
    let mut now = page();
    now.people[1].is_always = true;
    hear(&mut view, KeysEvent::People(now));
    assert!(face(&view).always);
    // Another my-mail switches it off: that counts then.
    hear(&mut view, KeysEvent::People(page()));
    assert!(!face(&view).always);
}

#[test]
fn a_file_tells_whose_keys_came_and_whose_did_not() {
    let mut view = opened();
    view.choose_file(ParentWindow::default());
    choose(&mut view);
    let (task, command) = sent(&mut view);
    let file = "keys.asc".into();
    assert_eq!(command, KeysCommand::AddPeople { file });
    assert!(face(&view).adding);
    view.choose_file(ParentWindow::default());
    assert_eq!(view.take_effects(), []);
    let not_kept = vec![
        (LENA.to_owned(), KeyTrouble::NotTheirs),
        (MATEO.to_owned(), KeyTrouble::Over(KeyOver::NotForMail)),
    ];
    let kept = vec!["sam@example.org".to_owned()];
    done(&mut view, task, KeysDone::PeopleAdded { kept, not_kept });
    let notice = told(&mut view);
    assert_eq!(
        notice.text,
        "The key of sam@example.org is here. Nobody has compared it yet."
    );
    let shown = face(&view);
    assert!(!shown.adding);
    let reasons: Vec<_> = shown.file_problem.lines().collect();
    assert_eq!(reasons.len(), 2);
    assert_eq!(
        reasons[0],
        "You compared the key in this file, and it wasn't the one lena.fischer@example.com has."
    );
    // The next file starts afresh.
    view.choose_file(ParentWindow::default());
    choose(&mut view);
    assert_eq!(face(&view).file_problem, "");
    let (task, _) = sent(&mut view);
    not_done(&mut view, task, KeyTrouble::NoAuthority);
    assert_eq!(
        face(&view).file_problem,
        "This certificate can't vouch for others. Ask your company for the one that does."
    );
}

#[test]
fn many_reasons_are_counted() {
    let mut view = opened();
    let reason = |no: u8| (format!("{no}@example.org"), KeyTrouble::NobodysKey);
    view.added(
        &["a".to_owned(), "b".to_owned()],
        &(0..5).map(reason).collect::<Vec<_>>(),
    );
    assert_eq!(
        told(&mut view).text,
        "2 keys are here. Nobody has compared them yet."
    );
    let shown = face(&view).file_problem;
    assert_eq!(
        (shown.lines().count(), shown.lines().last()),
        (4, Some("And 2 more."))
    );
}

fn offered(no: u8, name: &str) -> OfferedCompany {
    OfferedCompany {
        id: [no; 32],
        name: DisplayName::new(name),
        groups: "AB".repeat(32),
    }
}

#[test]
fn companies_are_asked_about_one_after_another() {
    let mut view = opened();
    view.choose_file(ParentWindow::default());
    choose(&mut view);
    let (asked, _) = sent(&mut view);
    let companies = vec![offered(1, "Example Ltd"), offered(2, "Example Group")];
    done(&mut view, asked, KeysDone::CompanyFound(companies));
    let shown = face(&view);
    assert_eq!(
        (shown.step, &*shown.title),
        ("trust", "Trust Example Ltd's certificate?")
    );
    assert_eq!(shown.groups.0.len(), 4);
    let first = shown.turn;
    view.trust();
    let (task, command) = sent(&mut view);
    assert_eq!(
        command,
        KeysCommand::TrustCompany {
            asked,
            company: [1; 32]
        }
    );
    not_done(&mut view, task, KeyTrouble::DiskFull);
    assert_eq!(face(&view).problem, "The disk is full.");
    assert_eq!(face(&view).turn, first, "still the same question");
    view.trust();
    let (task, _) = sent(&mut view);
    done(&mut view, task, KeysDone::CompanyTrusted([1; 32]));
    assert_eq!(face(&view).title, "Trust Example Group's certificate?");
    assert!(![0, first].contains(&face(&view).turn), "another one");
    // "Don't trust it" sends nothing.
    view.close_step();
    assert_eq!((face(&view).step, view.take_effects()), ("", Vec::new()));
    assert_eq!(face(&view).turn, 0);
}

/// A message that Mateo is said to have signed with this key.
fn signed(no: u8) -> SignedKey {
    SignedKey {
        address: MATEO.to_uppercase(),
        title: "Priya's certificate".to_owned(),
        signer: Signer {
            key: key(no),
            fingerprint: "AB".repeat(32),
            name: "Priya Raman".to_owned(),
            addresses: vec!["priya@example.net".to_owned()],
            issuer: "Example Ltd".to_owned(),
            until: None,
        },
    }
}

/// What `help` asked for, and the people have come.
fn helped(help: KeyHelp) -> PeopleKeysView {
    let mut view = PeopleKeysView::default();
    view.help(help, ParentWindow::default());
    assert_eq!(sent(&mut view).1, KeysCommand::OpenPeople);
    assert_eq!(
        face(&view).step,
        "",
        "nothing before it is known who has it"
    );
    hear(&mut view, KeysEvent::People(page()));
    view
}

#[test]
fn a_key_is_compared_from_a_message_and_the_page_goes_with_the_step() {
    let mut view = helped(KeyHelp::Compare(signed(1)));
    let shown = face(&view);
    assert_eq!(
        (shown.step, &*shown.title),
        ("compare", "Is this Mateo's key?")
    );
    assert_eq!(shown.person, "", "Settings stays as it is");
    view.say(true);
    let (task, command) = sent(&mut view);
    let KeysCommand::SayOfKey {
        address,
        key: about,
        word,
    } = command
    else {
        panic!("{command:?}");
    };
    assert_eq!((about.clone(), word), (key(1), KeyWord::Same));
    // Nothing else can be asked meanwhile.
    view.help(KeyHelp::Show(signed(2)), ParentWindow::default());
    assert_eq!(face(&view).step, "compare");
    let said = KeysDone::Said {
        address: address.to_lowercase(),
        key: about,
        word,
    };
    done(&mut view, task, said);
    assert_eq!(face(&view).step, "");
    assert_eq!(sent(&mut view).1, KeysCommand::ClosePeople);
    assert_eq!(face(&view).state, "loading", "nothing is kept of it");
}

#[test]
fn later_decides_nothing_and_leaves_too() {
    let mut view = helped(KeyHelp::Compare(signed(1)));
    view.close_step();
    assert_eq!(sent(&mut view).1, KeysCommand::ClosePeople);
    assert_eq!(face(&view).step, "");
}

/// The page was open only for the step. What was said goes on without it, and is told if it can't be saved.
#[test]
fn a_word_said_at_a_message_goes_on_when_its_step_is_closed() {
    let mut view = helped(KeyHelp::Compare(signed(1)));
    view.say(false);
    let (task, _) = sent(&mut view);
    view.close_step();
    assert_eq!(sent(&mut view).1, KeysCommand::ClosePeople);
    not_done(&mut view, task, KeyTrouble::DiskFull);
    let notice = told(&mut view);
    let words = "It couldn't be saved that this isn't Mateo's key. The disk is full.";
    assert_eq!((&*notice.text, notice.error), (words, true));
    assert_eq!(face(&view).step, "");
}

/// Its answer is for the message, so it asks over the page that was opened meanwhile, and after the dialog that is open there.
#[test]
fn a_company_out_of_a_file_for_a_message_is_asked_about_over_the_open_page() {
    let mut view = PeopleKeysView::default();
    view.help(KeyHelp::AddFromFile, ParentWindow::default());
    choose(&mut view);
    let (task, _) = sent(&mut view);
    view.open();
    assert_eq!(sent(&mut view).1, KeysCommand::OpenPeople);
    hear(&mut view, KeysEvent::People(page()));
    view.show_person_at(MATEO.to_owned());
    view.press(0, &calendar(NOW));
    let found = KeysDone::CompanyFound(vec![offered(7, "Example Ltd")]);
    done(&mut view, task, found);
    assert_eq!(face(&view).step, "compare");
    view.close_step();
    assert_eq!(face(&view).step, "trust");
    view.close_step();
    assert_eq!(view.take_effects(), [], "the page stays open");
    assert_eq!(face(&view).person, "Mateo Ortiz");
}

#[test]
fn somebody_elses_key_is_shown_as_the_message_has_it() {
    for help in [KeyHelp::Show(signed(8)), KeyHelp::Compare(signed(8))] {
        let shown = face(&helped(help));
        assert_eq!((shown.step, &*shown.title), ("show", "Priya's certificate"));
        assert_eq!(shown.message, "Certificate from Example Ltd · S/MIME");
        assert_eq!(shown.groups.0.concat().len(), 16);
        assert_ne!(shown.groups_note, "");
    }
    // One that is here is shown with what is known of it.
    let shown = face(&helped(KeyHelp::Show(signed(2))));
    assert_eq!(shown.title, "Mateo's certificate");
    assert!(
        shown.message.starts_with("Compared on"),
        "{}",
        shown.message
    );
}

#[test]
fn a_step_for_a_message_over_the_open_page_leaves_it_open() {
    let mut view = with_mateo();
    view.help(KeyHelp::Show(signed(8)), ParentWindow::default());
    assert_eq!(face(&view).step, "show");
    view.close_step();
    assert_eq!(view.take_effects(), []);
    assert_eq!(face(&view).person, "Mateo Ortiz");
    // And what a message had is nothing for the page: its keys come and go by themselves.
    view.press(0, &calendar(NOW));
    let mut gone = page();
    gone.people[1].keys.remove(0);
    hear(&mut view, KeysEvent::People(gone));
    assert_eq!(face(&view).step, "");
}

#[test]
fn both_keys_of_somebody_are_shown_when_the_people_are_here() {
    let mut view = PeopleKeysView::default();
    view.open();
    view.show_person_at(MATEO.to_uppercase());
    assert_eq!(face(&view).person, "");
    hear(&mut view, KeysEvent::People(page()));
    assert_eq!(face(&view).person, "Mateo Ortiz");
    view.show_person_at(LENA.to_owned());
    assert_eq!(face(&view).person, "Lena Fischer");
    view.show_person_at("nobody@example.org".to_owned());
    assert_eq!(face(&view).person, "");
}

/// A message may write the address in another way than the key does.
#[test]
fn a_person_is_found_by_an_address_written_in_two_ways() {
    let mut view = opened();
    let mut people = page();
    people.people[1].address = "mateo@xn--mnchen-3ya.example".to_owned();
    hear(&mut view, KeysEvent::People(people));
    view.show_person_at("Mateo@M\u{fc}nchen.example".to_owned());
    assert_eq!(face(&view).person, "Mateo Ortiz");
    view.show_person_at("mateo@munchen.example".to_owned());
    assert_eq!(face(&view).person, "");
}

#[test]
fn a_file_for_a_message_says_everything_in_the_toast() {
    let add = || {
        let mut view = PeopleKeysView::default();
        view.help(KeyHelp::AddFromFile, ParentWindow::default());
        choose(&mut view);
        let (task, command) = sent(&mut view);
        assert!(matches!(command, KeysCommand::AddPeople { .. }));
        (view, task)
    };
    let (mut view, task) = add();
    let added = KeysDone::PeopleAdded {
        kept: vec![LENA.to_owned()],
        not_kept: vec![(MATEO.to_owned(), KeyTrouble::NotTheirs)],
    };
    done(&mut view, task, added);
    let effects = view.take_effects();
    let [Effect::Tell(kept), Effect::TellReasons(reasons)] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(
        kept.text,
        format!("The key of {LENA} is here. Nobody has compared it yet.")
    );
    assert!(reasons_text(reasons, &calendar(NOW)).contains(MATEO));

    let (mut view, task) = add();
    not_done(&mut view, task, KeyTrouble::NoAuthority);
    assert!(told(&mut view).error);

    // A company's certificate is asked about here as well.
    let (mut view, task) = add();
    done(
        &mut view,
        task,
        KeysDone::CompanyFound(vec![offered(7, "Example Ltd")]),
    );
    assert_eq!(sent(&mut view).1, KeysCommand::OpenPeople);
    assert_eq!(face(&view).step, "trust");
    view.close_step();
    assert_eq!(sent(&mut view).1, KeysCommand::ClosePeople);
}

/// "Trust your company's certificate…" in a signature's details: the question of the page, without the page.
#[test]
fn a_company_is_trusted_from_a_signature() {
    let mut view = PeopleKeysView::default();
    view.help(KeyHelp::TrustCompany, ParentWindow::default());
    choose(&mut view);
    let (asked, command) = sent(&mut view);
    assert!(matches!(command, KeysCommand::AddPeople { .. }));
    let found = KeysDone::CompanyFound(vec![offered(7, "Example Ltd")]);
    done(&mut view, asked, found);
    assert_eq!(sent(&mut view).1, KeysCommand::OpenPeople);
    let shown = face(&view);
    assert_eq!(
        (shown.step, &*shown.title),
        ("trust", "Trust Example Ltd's certificate?")
    );
    view.trust();
    let (task, command) = sent(&mut view);
    let company = [7; 32];
    assert_eq!(command, KeysCommand::TrustCompany { asked, company });
    done(&mut view, task, KeysDone::CompanyTrusted(company));
    assert_eq!(face(&view).step, "");
    assert_eq!(sent(&mut view).1, KeysCommand::ClosePeople);

    // Somebody's own certificate vouches for nobody else, and that is said.
    view.help(KeyHelp::TrustCompany, ParentWindow::default());
    choose(&mut view);
    let (task, _) = sent(&mut view);
    not_done(&mut view, task, KeyTrouble::NoAuthority);
    let notice = told(&mut view);
    assert!(
        notice.error
            && notice
                .text
                .starts_with("This certificate can't vouch for others.")
    );
}

#[test]
fn a_question_that_comes_after_the_page_was_closed_is_not_asked() {
    let mut view = opened();
    view.choose_file(ParentWindow::default());
    choose(&mut view);
    let (asked, _) = sent(&mut view);
    view.leave();
    assert_eq!(sent(&mut view).1, KeysCommand::ClosePeople);
    done(
        &mut view,
        asked,
        KeysDone::CompanyFound(vec![offered(1, "Example Ltd")]),
    );
    assert_eq!(face(&view).step, "");
    assert_eq!(view.take_effects(), []);
}

#[test]
fn a_key_is_saved_under_a_plain_name() {
    let mut view = with_mateo();
    view.save(ParentWindow::default());
    let effects = view.take_effects();
    let Effect::Send(Command::ChooseFile {
        request, choice, ..
    }) = &effects[0]
    else {
        panic!("the file chooser");
    };
    let name = SafeFileName::new("mateo-ortiz-key.crt");
    assert_eq!(*choice, FileChoice::SaveAs(name));
    let to: PathBuf = "x.crt".into();
    view.apply(&Event::FileChosen {
        request: *request,
        chosen: Chosen::Path(to.clone()),
    });
    let (task, command) = sent(&mut view);
    assert_eq!(command, KeysCommand::SavePublic { key: key(1), to });
    not_done(&mut view, task, KeyTrouble::File(FileTrouble::NotFound));
    assert_eq!(told(&mut view).text, "The key couldn't be saved.");
    view.save(ParentWindow::default());
    choose(&mut view);
    let (task, _) = sent(&mut view);
    done(&mut view, task, KeysDone::PublicSaved(key(1)));
    assert_eq!(told(&mut view).text, "The key was saved");
}

#[test]
fn a_chooser_that_is_closed_or_broken() {
    for (chosen, is_told) in [(Chosen::Cancelled, false), (Chosen::Failed, true)] {
        let mut view = opened();
        view.choose_file(ParentWindow::default());
        let effects = view.take_effects();
        let Effect::Send(Command::ChooseFile { request, .. }) = &effects[0] else {
            panic!("the file chooser");
        };
        view.apply(&Event::FileChosen {
            request: *request,
            chosen,
        });
        assert_eq!(!view.take_effects().is_empty(), is_told);
        assert!(!face(&view).adding);
    }
}

fn compare(view: &mut PeopleKeysView, address: &str, no: u8) {
    view.compare(address.to_owned(), key_name(&key(no)));
}

/// A person may have several keys: agreeing to one that was not compared is what the dialog is there against.
#[test]
fn the_key_that_was_asked_about_is_compared_and_no_other() {
    for no in [1, 2] {
        let mut view = PeopleKeysView::default();
        compare(&mut view, MATEO, no);
        view.take_effects();
        hear(&mut view, KeysEvent::People(page()));
        let step = Step::Compare {
            address: MATEO.to_owned(),
            key: key(no),
        };
        assert_eq!(view.step(), Some(&step));
    }
    // It is gone, and Lena's is not Mateo's.
    for no in [3, 9] {
        let mut view = PeopleKeysView::default();
        compare(&mut view, MATEO, no);
        view.take_effects();
        hear(&mut view, KeysEvent::People(page()));
        assert_eq!(view.step(), None);
        assert_eq!(sent(&mut view).1, KeysCommand::ClosePeople);
    }
}

/// "Compare the key…" where a mail is written: the dialog alone, without the page.
#[test]
fn a_key_is_compared_where_a_mail_is_written() {
    let mut view = PeopleKeysView::default();
    compare(&mut view, "Mateo.Ortiz@example.net", 1);
    assert_eq!(sent(&mut view).1, KeysCommand::OpenPeople);
    assert_eq!(face(&view).step, "", "the keys aren't here yet");
    hear(&mut view, KeysEvent::People(page()));
    assert_eq!(face(&view).step, "compare");
    assert!(face(&view).title.contains("Mateo"));
    // News of the keys don't open it once more.
    view.close_step();
    assert_eq!(sent(&mut view).1, KeysCommand::ClosePeople);
    hear(&mut view, KeysEvent::People(page()));
    assert_eq!((face(&view).step, view.take_effects()), ("", vec![]));
}

#[test]
fn comparing_there_leaves_an_open_page_open() {
    let mut view = opened();
    compare(&mut view, MATEO, 1);
    assert_eq!(face(&view).step, "compare");
    view.close_step();
    assert_eq!((face(&view).step, view.take_effects()), ("", vec![]));

    // The page is opened while the dialog of a mail is up: it is the page's from then on.
    let mut view = PeopleKeysView::default();
    compare(&mut view, MATEO, 1);
    view.take_effects();
    hear(&mut view, KeysEvent::People(page()));
    view.open();
    view.take_effects();
    view.close_step();
    assert_eq!(view.take_effects(), []);
}

#[test]
fn a_key_that_is_gone_or_cannot_be_read_is_not_compared() {
    let mut view = PeopleKeysView::default();
    compare(&mut view, "nobody@example.com", 1);
    view.take_effects();
    hear(&mut view, KeysEvent::People(page()));
    assert_eq!(sent(&mut view).1, KeysCommand::ClosePeople);
    assert_eq!(face(&view).step, "");

    let mut view = PeopleKeysView::default();
    compare(&mut view, MATEO, 1);
    view.take_effects();
    let nothing = PeoplePage {
        people: vec![],
        companies: vec![],
        problem: Some(KeyTrouble::DiskFull),
    };
    hear(&mut view, KeysEvent::People(nothing));
    let effects = view.take_effects();
    let [Effect::Tell(why), Effect::Send(Command::Keys(_, close))] = &effects[..] else {
        panic!("{effects:?}");
    };
    assert_eq!(why.text, "The disk is full.");
    assert_eq!(*close, KeysCommand::ClosePeople);
}
