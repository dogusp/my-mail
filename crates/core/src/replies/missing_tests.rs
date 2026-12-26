//! Texts the server has more of than the editor can hold.

use my_mail_provider::AutomaticRepliesChange;

use super::super::view::{Narrowed, RepliesForm, RepliesMode};
use super::*;

/// Only a part of it can be read: whether the last line is seen depends on the screen.
const LONG: &str = "<style>@media (min-width:1300px){.end{display:none}}</style>\
                    <p>Begin</p><p class=\"end\">End</p>";

fn here() -> Here {
    Here {
        now: Timestamp::from_unix_millis(1_798_000_000_000),
        zone: TimeZone::UTC,
    }
}

fn stored(inside: &str, outside: &str) -> Known {
    Known {
        period: Period::Off,
        zone: None,
        outside: Outside::Anyone,
        narrowed: None,
        inside_reply: inside.to_owned(),
        outside_reply: outside.to_owned(),
    }
}

fn read(course: &mut Course, known: Known) {
    let _ = course.was_read(known, false, &here());
}

/// A course that has read these two texts.
fn course(inside: &str, outside: &str) -> Course {
    let mut course = Course::new(false, Kept::default(), &here());
    read(&mut course, stored(inside, outside));
    course
}

fn page(course: &Course) -> RepliesPage {
    course.page(AccountId::random(), here().now, false)
}

fn edit(course: &mut Course, change: impl FnOnce(&mut RepliesForm)) {
    let before = course.form().unwrap().clone();
    let mut form = before.clone();
    change(&mut form);
    course.edit(&before, form);
}

/// What pressing the button sends.
fn sent(course: &mut Course) -> Option<AutomaticRepliesChange> {
    course.save(&here()).send.map(|(_, change)| change)
}

#[test]
fn the_page_says_whom_google_narrows_them_to_offline_too() {
    let mut course = Course::new(true, Kept::default(), &here());
    assert_eq!(page(&course).narrowed, None);
    let narrow = Known {
        narrowed: Some(Narrowed::ContactsInOrganisation),
        ..stored("<p>Away</p>", "<p>Away</p>")
    };
    read(&mut course, narrow);
    for offline in [false, true] {
        let page = course.page(AccountId::random(), here().now, offline);
        assert_eq!(page.narrowed, Some(Narrowed::ContactsInOrganisation));
    }
}

#[test]
fn the_page_says_which_text_is_not_whole() {
    let mut course = course(LONG, "<p>Away</p>");
    let first = page(&course);
    assert_eq!(first.missing, [true, false]);
    let form = first.form.unwrap();
    assert!(form.organisation.contains("Begin") && !form.organisation.contains("End"));
    // It stays so while the user writes, and ends when the server has another.
    edit(&mut course, |form| {
        form.organisation = "<p>Mine</p>".to_owned();
    });
    assert_eq!(page(&course).missing, [true, false]);
    course.discard();
    read(&mut course, stored("<p>Short</p>", LONG));
    assert_eq!(page(&course).missing, [false, true]);
}

#[test]
fn a_personal_account_has_one_text_to_miss_something_of() {
    let mut course = Course::new(true, Kept::default(), &here());
    read(&mut course, stored("<p>Old</p>", LONG));
    assert_eq!(page(&course).missing, [true, false]);
    edit(&mut course, |form| {
        form.mode = RepliesMode::On;
    });
    let change = sent(&mut course).unwrap();
    assert!(change.period.is_some());
    assert_eq!((change.inside_reply, change.outside_reply), (None, None));
}

#[test]
fn a_text_nobody_touched_is_never_sent_back() {
    let mut course = course(LONG, "<p>Away</p>");
    edit(&mut course, |form| {
        form.mode = RepliesMode::On;
        form.outside = Outside::Contacts;
        form.everyone_else = "<p>Gone</p>".to_owned();
    });
    let change = sent(&mut course).unwrap();
    assert!(change.period.is_some() && change.outside.is_some());
    assert_eq!(change.inside_reply, None);
    assert!(change.outside_reply.unwrap().contains("Gone"));
}

#[test]
fn nor_when_nobody_knows_what_the_server_has() {
    // At the start all that is shown goes along, for the server may have something else.
    let kept = Kept {
        known: Some((stored(LONG, "<p>Away</p>"), here().now)),
        ..Kept::default()
    };
    let mut course = Course::new(false, kept, &here());
    course.missing_was_told(false);
    let change = sent(&mut course).unwrap();
    assert!(change.period.is_some() && change.outside_reply.is_some());
    assert_eq!(change.inside_reply, None);
}

#[test]
fn a_shortened_text_replaces_the_long_one_only_when_the_user_knew() {
    let mut course = course(LONG, "<p>Away</p>");
    edit(&mut course, |form| {
        form.organisation = "<p>Mine</p>".to_owned();
    });
    // There is nothing else to save, and what was written stays.
    assert_eq!(sent(&mut course), None);
    assert!(page(&course).changed && !page(&course).saving);
    // The rest goes without it.
    edit(&mut course, |form| {
        form.mode = RepliesMode::On;
    });
    let change = sent(&mut course).unwrap();
    assert!(change.period.is_some());
    assert_eq!(change.inside_reply, None);
    // Told of the other text is not told of this one.
    course.missing_was_told(true);
    course.missing_was_told(false);
    // That it was held back does not make the next one the same.
    let _ = course.save(&here());
    let on = Known {
        period: Period::Always(Some(here().now)),
        ..stored(LONG, "<p>Away</p>")
    };
    let step = course.ended(1, Ended::Made(on), false, &here());
    let (_, change) = step.send.unwrap();
    assert!(change.inside_reply.unwrap().contains("Mine"));
}

#[test]
fn being_told_is_no_change() {
    let mut course = course(LONG, "<p>Away</p>");
    course.missing_was_told(false);
    let change = sent(&mut course).unwrap();
    assert!(change.period.is_some());
    assert_eq!((change.inside_reply, change.outside_reply), (None, None));
    assert!(!page(&course).changed);
}

#[test]
fn what_is_told_of_one_text_is_not_told_of_the_other() {
    let mut course = course(LONG, LONG);
    course.missing_was_told(true);
    edit(&mut course, |form| {
        form.organisation = "<p>Mine</p>".to_owned();
        form.everyone_else = "<p>Yours</p>".to_owned();
    });
    let change = sent(&mut course).unwrap();
    assert_eq!(change.inside_reply, None);
    assert!(change.outside_reply.unwrap().contains("Yours"));
}

#[test]
fn a_shortened_text_put_in_place_of_the_other_is_still_shortened() {
    let mut course = course(LONG, "<p>Away</p>");
    edit(&mut course, |form| {
        form.everyone_else = form.organisation.clone();
    });
    assert_eq!(page(&course).missing, [true; 2]);
    assert_eq!(sent(&mut course), None);
    course.missing_was_told(true);
    let change = sent(&mut course).unwrap();
    assert_eq!(change.inside_reply, None);
    assert!(change.outside_reply.unwrap().contains("Begin"));
}

#[test]
fn a_text_of_the_users_own_is_whole_whatever_the_server_gets_meanwhile() {
    let mut course = course("<p>Back</p>", "<p>Away</p>");
    edit(&mut course, |form| {
        form.organisation = "<p>Mine</p>".to_owned();
    });
    read(&mut course, stored(LONG, "<p>Away</p>"));
    assert_eq!(page(&course).missing, [false; 2]);
    assert!(
        sent(&mut course)
            .unwrap()
            .inside_reply
            .unwrap()
            .contains("Mine")
    );
}

#[test]
fn it_is_known_after_a_restart() {
    let mut before = course(LONG, "<p>Away</p>");
    edit(&mut before, |form| {
        form.organisation = "<p>Mine</p>".to_owned();
    });
    let kept = before.kept();
    let written = serde_json::to_string(&kept.draft).unwrap();
    let draft = serde_json::from_str(&written).unwrap();
    let mut course = Course::new(false, Kept { draft, ..kept }, &here());
    read(&mut course, stored(LONG, "<p>Away</p>"));
    assert_eq!(page(&course).missing, [true, false]);
    assert_eq!(sent(&mut course), None);
}

#[test]
fn two_long_texts_that_begin_alike_are_not_the_same() {
    let other = LONG.replace("End", "Other");
    let wanted = stored(LONG, "");
    let parts = Parts {
        texts: [true, false],
        ..Parts::NONE
    };
    let outcome = |has: &str| form::outcome((&wanted, parts), &stored(has, ""), &[], false);
    assert_eq!(outcome(LONG), Outcome::Made);
    assert_eq!(outcome(&other), Outcome::Unclear);
}
