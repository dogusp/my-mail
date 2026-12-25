//! Events and contacts from files (DESIGN §3.43), end to end on a desk of its own ([`desk`]): with the keyboard only, into an account of the
//! fake Microsoft Graph. A calendar whose import is cut off by the end of my-mail, address cards after Microsoft was asked for the contacts,
//! and a Google Takeout without its mail; then the calendar is taken out again, and what was changed in it stays.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;

use std::path::{Path, PathBuf};
use std::time::Duration;

use desk::import::{bring_it_in, page_anew, page_from_the_list, stands, step, tab_to};
use desk::pointer::Eyes;
use desk::{App, Desk, first_sign_in, keysym};
use serde_json::json;

const TITLES: [&str; 6] = [
    "Training",
    "Regatta",
    "Boat repair",
    "Dinner",
    "Meeting of the club",
    "Swimming",
];

/// A calendar of a rowing club: one event has guests and a reminder by mail, and there is a task beside them.
fn club() -> String {
    let event = |(number, title): (usize, &&str)| {
        let guests = "ORGANIZER:mailto:person@example.com\nATTENDEE;CN=Ann Archer:mailto:ann@example.net\nBEGIN:VALARM\n\
                      ACTION:EMAIL\nTRIGGER:-PT10M\nSUMMARY:x\nDESCRIPTION:x\nATTENDEE:mailto:person@example.com\nEND:VALARM\n";
        let guests = if *title == "Dinner" { guests } else { "" };
        let day = number + 10;
        format!(
            "BEGIN:VEVENT\nUID:{number}@example.com\nDTSTAMP:20250101T000000Z\nDTSTART:202503{day}T100000Z\nDTEND:202503{day}T110000Z\n\
             SUMMARY:{title}\n{guests}END:VEVENT\n"
        )
    };
    let events: String = TITLES.iter().enumerate().map(event).collect();
    calendar(
        &(events
            + "BEGIN:VTODO\nUID:t@example.com\nDTSTAMP:20250101T000000Z\nSUMMARY:Paint the oars\nEND:VTODO\n"),
    )
}

fn calendar(inside: &str) -> String {
    format!("BEGIN:VCALENDAR\nVERSION:2.0\nPRODID:-//example.com//Club//EN\nX-WR-CALNAME:Club\n{inside}END:VCALENDAR\n")
        .replace('\n', "\r\n")
}

/// Somebody with so many addresses: Microsoft keeps three.
fn card(name: &str, addresses: usize) -> String {
    let (first, last) = name.split_once(' ').unwrap();
    let local = first.to_lowercase();
    let mail = |number: usize| format!("EMAIL:{local}{number}@example.net\n");
    let mails = (1..=addresses).map(mail).collect::<Vec<_>>().concat();
    format!("BEGIN:VCARD\nVERSION:3.0\nFN:{name}\nN:{last};{first};;;\n{mails}END:VCARD\n")
        .replace('\n', "\r\n")
}

fn put(desk: &Desk, name: &str, text: &str) -> PathBuf {
    let path = desk.folder.join("files").join(name);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, text).unwrap();
    path
}

/// What Google gives: the mail, a calendar, and the contacts with a group.
fn takeout(desk: &Desk) -> PathBuf {
    let mail = "From 1482949488932441110@xxx Mon Mar 03 10:12:00 +0000 2014\r\nX-Gmail-Labels: Inbox,Opened\r\n\
                Message-ID: <a@example.com>\r\nSubject: Hello\r\nDate: Sun, 2 Mar 2014 10:12:00 +0000\r\n\r\ntext\r\n\r\n";
    let family = "BEGIN:VEVENT\nUID:f@example.com\nDTSTAMP:20250101T000000Z\nDTSTART;VALUE=DATE:20250401\nSUMMARY:Birthday\n\
                  RRULE:FREQ=YEARLY\nEND:VEVENT\n";
    put(
        desk,
        "Takeout/Mail/All mail Including Spam and Trash.mbox",
        mail,
    );
    put(desk, "Takeout/Calendar/Family.ics", &calendar(family));
    let everybody = card("Mateo Ortiz", 1) + &card("Lena Fischer", 1);
    put(
        desk,
        "Takeout/Contacts/All Contacts/All Contacts.vcf",
        &everybody,
    );
    put(
        desk,
        "Takeout/Contacts/Rowing/Rowing.vcf",
        &card("Lena Fischer", 1),
    );
    desk.folder.join("files/Takeout")
}

/// The titles in the calendar an import made, in their order.
fn brought(desk: &Desk, calendar: &str) -> Vec<String> {
    let mut mailbox = desk.graph.mailbox();
    let book = mailbox.calendar();
    let mut titles = book
        .named(calendar)
        .map_or_else(Vec::new, |id| book.subjects(&id));
    titles.sort();
    titles
}

fn sorted(titles: &[&str]) -> Vec<String> {
    let mut titles: Vec<String> = titles.iter().map(|title| (*title).to_owned()).collect();
    titles.sort();
    titles
}

/// Chooses files or a folder on the page, which is open.
fn choose(desk: &Desk, app: &mut App, button: &str, path: &Path) {
    tab_to(app, button);
    desk.choices.lock().unwrap().push(path.to_owned());
    app.press(&[keysym::RETURN]);
}

/// Opens the result of the newest import, or of one further down.
fn show(app: &mut App, down: usize) {
    page_anew(app);
    show_here(app, down);
}

/// The same, on the page as it is just open.
fn show_here(app: &mut App, down: usize) {
    for _ in 0..=down {
        tab_to(app, "filesAct-show");
    }
    app.press(&[keysym::RETURN]);
    app.expect(&step("result"));
}

fn sees(desk: &Desk, eyes: &Eyes, words: &str) {
    if !eyes.sees(desk, words) {
        std::thread::sleep(Duration::from_secs(2));
        assert!(
            eyes.sees(desk, words),
            "{words:?} is not in {:#?}",
            eyes.names(desk)
        );
    }
}

/// my-mail ends while the events come in, and brings in the rest at its next start: none is missing and none is there twice.
fn a_calendar_that_is_cut_off(desk: &Desk, eyes: &Eyes, mut app: App) -> App {
    let file = put(desk, "club.ics", &club());
    page_from_the_list(&mut app);
    choose(desk, &mut app, "chooseFiles", &file);
    desk.graph.mailbox().delay = Duration::from_millis(500);
    bring_it_in(&mut app);
    app.expect(&stands(1, "Running"));
    desk.picture("events-running");
    desk.wait_until("the first events are there", |desk| {
        brought(desk, "Imported from club").len() >= 2
    });
    app.assert_no_problems();
    app.quit();
    let so_far = brought(desk, "Imported from club").len();
    assert!(so_far < TITLES.len(), "all {so_far} came in before the end");

    desk.graph.mailbox().delay = Duration::ZERO;
    let mut app = desk.app();
    // What is left comes in while the window opens.
    app.expect_each(&[&stands(1, "Done"), "focus moved item=messageList "]);
    assert_eq!(brought(desk, "Imported from club"), sorted(&TITLES));
    for kind in ["invitation", "update", "cancellation"] {
        assert!(
            desk.graph.mailbox().calendar().mailed(kind).is_empty(),
            "{kind}"
        );
    }
    page_from_the_list(&mut app);
    show_here(&mut app, 0);
    desk.picture("events-result");
    sees(desk, eyes, "6 events are in Work");
    sees(desk, eyes, "Dinner");
    app
}

/// The contacts of an account at Microsoft are used for the first time: the browser asks before anything begins.
fn cards_need_a_permission(desk: &Desk, eyes: &Eyes, app: &mut App) {
    let file = put(
        desk,
        "crew.vcf",
        &(card("Ann Archer", 4) + &card("Ben Bow", 1)),
    );
    page_anew(app);
    choose(desk, app, "chooseFiles", &file);
    app.expect(&step("what"));
    app.focus("filesFolder0");
    tab_to(app, "files-continue");
    app.press(&[keysym::RETURN]);
    app.expect(&step("where"));
    app.focus("filesAccount");
    desk.picture("contacts-where");
    let before = desk.opened().len();
    tab_to(app, "files-start");
    app.press(&[keysym::RETURN]);
    app.expect(&step("asking"));
    app.expect(&step(""));
    let opened = desk.opened();
    assert_eq!(opened.len(), before + 1);
    assert!(opened[before].1.contains("Contacts.ReadWrite"));
    app.expect(&stands(2, "Done"));
    assert_eq!(desk.graph.mailbox().contacts().count(), 2);
    show(app, 0);
    desk.picture("contacts-result");
    sees(desk, eyes, "2 contacts are in Work");
    // The address Microsoft has no room for stands in the notes, so nothing is missing.
    let notes = {
        let mut mailbox = desk.graph.mailbox();
        let book = mailbox.contacts();
        let ann = book.named("Ann Archer").expect("she is there");
        book.property(&ann, "personalNotes")
    };
    assert!(
        notes
            .as_str()
            .is_some_and(|notes| notes.contains("ann4@example.net")),
        "{notes}"
    );
}

/// The mail of a Takeout stays in the file; its calendar and its contacts come in, each person once.
fn a_takeout_without_its_mail(desk: &Desk, eyes: &Eyes, app: &mut App) {
    let folder = takeout(desk);
    page_anew(app);
    choose(desk, app, "chooseFolder", &folder);
    app.expect(&step("what"));
    app.focus("filesFolder0");
    desk.picture("takeout-what");
    app.press(&[keysym::SPACE]);
    tab_to(app, "files-continue");
    app.press(&[keysym::RETURN]);
    app.expect(&step("where"));
    app.focus("filesAccount");
    desk.picture("takeout-where");
    tab_to(app, "files-start");
    app.press(&[keysym::RETURN]);
    app.expect(&stands(3, "Done"));
    assert_eq!(brought(desk, "Imported from Takeout"), ["Birthday"]);
    assert_eq!(desk.graph.mailbox().contacts().count(), 4);
    show(app, 0);
    desk.picture("takeout-result");
    sees(desk, eyes, "1 event is in Work");
}

/// Somebody changed an event since: it stays, with its calendar, and the rest goes.
fn a_changed_event_stays(desk: &Desk, eyes: &Eyes, app: &mut App) {
    {
        let mut mailbox = desk.graph.mailbox();
        let book = mailbox.calendar();
        let club = book.named("Imported from club").unwrap();
        let regatta = book.event_named(&club, "Regatta").unwrap();
        book.change_elsewhere(&regatta, &json!({"subject": "Regatta at the lake"}));
    }
    show(app, 2);
    app.focus("files-save-list");
    tab_to(app, "filesNoteAct");
    app.press(&[keysym::RETURN]);
    // Keeping them has the keyboard: nothing brings them back.
    app.focus("confirmCancel");
    sees(desk, eyes, "Events you changed stay.");
    desk.picture("events-question");
    tab_to(app, "confirmAct");
    app.press(&[keysym::RETURN]);
    app.expect(&stands(1, "Removed"));
    assert_eq!(brought(desk, "Imported from club"), ["Regatta at the lake"]);
    assert_eq!(brought(desk, "Imported from Takeout"), ["Birthday"]);
    assert_eq!(desk.graph.mailbox().contacts().count(), 4);
    page_anew(app);
    sees(desk, eyes, "1 event stays: you changed it");
    desk.picture("events-removed");
}

#[test]
fn events_and_contacts_come_into_an_account_at_microsoft() {
    let Some(mut desk) = Desk::new() else {
        return;
    };
    {
        let mut mailbox = desk.graph.mailbox();
        mailbox.calendar();
        mailbox.contacts();
    }
    let Some(eyes) = Eyes::open(&mut desk) else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    let mut app = a_calendar_that_is_cut_off(&desk, &eyes, app);
    cards_need_a_permission(&desk, &eyes, &mut app);
    a_takeout_without_its_mail(&desk, &eyes, &mut app);
    a_changed_event_stays(&desk, &eyes, &mut app);
    app.assert_no_problems();
    app.assert_log_keeps_secrets();
    app.quit();
}
