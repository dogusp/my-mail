//! What is said of a series after it was cut, word for word as DESIGN has it. Today is Thursday 17 December 2026.

use my_mail_core::calendar::{
    AfterCut, Answer, ClaimedAddress, DisplayName, EventCall, EventId, EventSeen, EventWork,
    ItemCall, LostAnswer, NewItemKey, Telling, Told,
};
use my_mail_core::{Mailbox, Timestamp};

use super::super::calendar_rows::tests::day;
use super::super::mail_data::tests::account;
use super::super::when::tests::{NOW, calendar};
use super::*;

pub(crate) fn on(date: u8) -> OccurrenceKey {
    OccurrenceKey::Day(day(date))
}

/// The meeting of the new series, 2, or of the old one, 1.
pub(crate) fn meeting_of(series: i64, date: u8) -> Key {
    Key::Stored {
        event: EventId::from_raw(series).expect("an event"),
        occurrence: Some(on(date)),
    }
}

pub(crate) fn change(date: u8, parts: &[CutPart]) -> LostChange {
    LostChange {
        key: on(date),
        parts: parts.to_vec(),
        invited: Vec::new(),
        answers: 0,
        other: Vec::new(),
    }
}

/// "Design review" was cut at the 15th, and this was found. Everything named is there.
pub(crate) fn after(id: i64, since: CutSince) -> After {
    let mut after = After {
        id,
        account: account(my_mail_core::AccountKind::WorkOrSchool, "alex@example.com").id,
        event: EventId::from_raw(2),
        call: ItemCall::Event(EventCall {
            calendar: "1".parse().expect("an id"),
            work: EventWork::Cut {
                seen: EventSeen {
                    id: "1".parse().expect("an id"),
                    occurrence: Some(on(15)),
                },
                wish: Box::default(),
                key: NewItemKey::random(Timestamp::from_unix_millis(NOW)),
            },
            telling: Telling::People,
            at: Timestamp::from_unix_millis(NOW),
        }),
        told: Told::Nobody,
        told_there: Told::Nobody,
        is_as_wished: true,
        since,
        cut: None,
        at: Timestamp::from_unix_millis(NOW - 10),
        can_mail: false,
        title: "Design review".to_owned(),
        key: Some((meeting_of(2, 15), day(15))),
        guests: 2,
        not_reached: 0,
        no_address: 0,
        held: None,
    };
    if let CutSince::These(since) = &after.since {
        let all = kinds(since).into_iter().flat_map(|kind| {
            let series = if is_earlier(kind) { 1 } else { 2 };
            let named = meetings(kind, since).into_iter();
            named.map(move |named| (series, named))
        });
        let meetings = all.map(|(series, named)| {
            let OccurrenceKey::Day(day) = named else {
                panic!("{named:?}")
            };
            CutMeeting {
                named,
                key: Key::Stored {
                    event: EventId::from_raw(series).expect("an event"),
                    occurrence: Some(named),
                },
                day,
                is_certain: true,
            }
        });
        after.cut = Some(Box::new(AfterCut {
            title: "Design review, long".to_owned(),
            place: "Room 7".to_owned(),
            on: Some(day(15)),
            meetings: meetings.collect(),
        }));
    }
    after
}

pub(crate) fn these(since: SinceCut) -> CutSince {
    CutSince::These(Box::new(since))
}

fn said(since: SinceCut) -> Face {
    face(
        &after(1, these(since)),
        AccountKind::GoogleWorkspace,
        &calendar(NOW),
    )
}

fn rows(line: &Line) -> Vec<(&str, &str)> {
    let days = line.days.iter();
    days.map(|(day, words)| (day.as_str(), words.as_str()))
        .collect()
}

fn answer(name: &str, note: &str) -> LostAnswer {
    LostAnswer {
        who: Mailbox {
            name: DisplayName::new(name),
            address: ClaimedAddress::new("somebody@example.org"),
        },
        answer: Answer::Accepted,
        note: note.to_owned(),
        guests: 0,
    }
}

#[test]
fn what_the_new_series_doesnt_have_is_named_line_by_line() {
    let face = said(SinceCut {
        series: vec![CutPart::Title, CutPart::Place, CutPart::Answers],
        called_off: vec![on(22), on(29)],
        perhaps_called_off: vec![on(16)],
        changed: vec![change(23, &[CutPart::Time])],
        answers: vec![answer("Lena Fischer", ""), answer("Sam Lee", "")],
        may_be_more: true,
        ..SinceCut::default()
    });
    assert_eq!((face.kind, face.size), ("dialog", "large"));
    assert_eq!(face.title, "Changed while the series was split");
    assert_eq!(
        face.words,
        ["The new series starts on Tuesday 15 December. It doesn't have this:"]
    );
    let lines: Vec<_> = face
        .lines
        .iter()
        .map(|line| (line.icon, line.title.as_str(), line.words.as_str()))
        .collect();
    assert_eq!(
        lines,
        [
            (
                "pencil",
                "The old series has a new title and another place",
                "“Design review, long” · Room 7"
            ),
            (
                "warning",
                "2 meetings were called off, but are in the new series",
                ""
            ),
            ("warning", "1 meeting is gone, perhaps called off", ""),
            ("pencil", "1 meeting was changed or answered on its own", ""),
            (
                "people",
                "Lena Fischer and Sam Lee answered meanwhile",
                "They are asked again."
            ),
        ]
    );
    assert_eq!(
        rows(&face.lines[1]),
        [("Tue 22 December", ""), ("Tue 29 December", "")]
    );
    assert_eq!(face.lines[1].act, "Cancel them there…");
    assert_eq!(
        rows(&face.lines[2]),
        [("Wed 16 December", "It is in the new series.")]
    );
    assert_eq!(
        rows(&face.lines[3]),
        [(
            "Wed 23 December",
            "In the new series it is like the others."
        )]
    );
    let opens: Vec<bool> = face.lines.iter().map(|line| line.opens).collect();
    assert_eq!(opens, [false, true, true, true, false]);
    assert!(face.lines.iter().all(|line| line.above.is_empty()));
    assert_eq!(
        face.remark,
        "There may be more: look over the later meetings. my-mail changes none of this by itself, because people would be told."
    );
    assert_eq!(
        (face.act, face.back, face.focused, face.other),
        ("Show the new series", "Got it", "act", "")
    );
}

#[test]
fn several_have_their_words_once_and_one_has_them_beside_its_day() {
    let face = said(SinceCut {
        called_off: vec![on(22)],
        perhaps_called_off: vec![on(16), on(18)],
        changed: vec![
            change(23, &[CutPart::Title]),
            change(30, &[CutPart::Time, CutPart::Place]),
        ],
        ..SinceCut::default()
    });
    let [off, gone, changed] = face.lines.as_slice() else {
        panic!("{face:?}")
    };
    assert_eq!(
        off.title,
        "1 meeting was called off, but is in the new series"
    );
    assert_eq!(off.act, "Cancel it there…");
    assert_eq!(gone.title, "2 meetings are gone, perhaps called off");
    assert_eq!(gone.words, "They are in the new series.");
    assert_eq!(
        rows(gone),
        [("Wed 16 December", ""), ("Fri 18 December", "")]
    );
    assert_eq!(
        changed.title,
        "2 meetings were changed or answered on their own"
    );
    assert_eq!(changed.words, "In the new series they are like the others.");
    assert_eq!(
        rows(changed),
        [
            ("Wed 23 December", "its own title"),
            ("Wed 30 December", "other time, other place")
        ]
    );
    assert_eq!(
        face.remark,
        "my-mail changes none of this by itself, because people would be told."
    );
}

#[test]
fn earlier_meetings_that_were_set_back_are_said_with_microsofts_name() {
    let since = SinceCut {
        came_back: vec![on(8)],
        put_back: vec![change(1, &[CutPart::Title, CutPart::Time])],
        ..SinceCut::default()
    };
    let one = after(1, these(since.clone()));
    let face = face(&one, AccountKind::WorkOrSchool, &calendar(NOW));
    assert_eq!(face.title, "Earlier meetings changed");
    assert_eq!(
        face.words,
        [
            "Microsoft did this when the old series ended before Tuesday 15 December. This is in your calendar now:"
        ]
    );
    let [back, like] = face.lines.as_slice() else {
        panic!("{face:?}")
    };
    assert_eq!(
        (back.icon, back.title.as_str()),
        ("warning", "1 meeting that was called off is back")
    );
    assert_eq!(
        rows(back),
        [(
            "Tue 8 December",
            "It is in your calendar again, and perhaps in the others'. Microsoft didn't let my-mail call it off. Try it in Outlook."
        )]
    );
    assert_eq!(
        (like.icon, like.title.as_str()),
        ("pencil", "1 meeting is like the others again")
    );
    assert_eq!(
        rows(like),
        [(
            "Tue 1 December",
            "Its own title and time are gone. Open it to change it again."
        )]
    );
    assert_eq!(
        (face.act, face.back, face.focused),
        ("Show the old series", "Got it", "act")
    );
    assert_eq!(
        face.remark,
        "my-mail changes none of this by itself, because people would be told."
    );
    // The first of them, whichever line it is in.
    assert_eq!(shows(&one), Some((meeting_of(1, 1), day(1))));
    assert_eq!(
        bar(&one, AccountKind::WorkOrSchool).as_deref(),
        Some("“Design review”: Microsoft changed earlier meetings when the series ended.")
    );

    // Of what Microsoft lets nobody call off there is nothing my-mail could do.
    let face = said(SinceCut {
        came_back: vec![on(8), on(9)],
        ..SinceCut::default()
    });
    assert_eq!(face.remark, "");
    assert_eq!(
        (face.lines[0].title.as_str(), face.lines[0].words.as_str()),
        (
            "2 meetings that were called off are back",
            "They are in your calendar again, and perhaps in the others'. Microsoft didn't let my-mail call them off. Try it in Outlook."
        )
    );
    // Several that were set back each say what is gone.
    let face = said(SinceCut {
        put_back: vec![
            change(1, &[CutPart::Place]),
            change(2, &[CutPart::Answers]),
            change(3, &[CutPart::Other]),
        ],
        ..SinceCut::default()
    });
    let several = &face.lines[0];
    assert_eq!(several.title, "3 meetings are like the others again");
    assert_eq!(several.words, "Open them to change them again.");
    assert_eq!(
        rows(several),
        [
            ("Tue 1 December", "Its own place is gone."),
            ("Wed 2 December", "Its own answers are gone."),
            ("Thu 3 December", "What was different in it is gone."),
        ]
    );
}

/// There is one bar, that of what somebody did; what Microsoft did stands at the end of its dialog.
#[test]
fn both_at_once_are_one_dialog() {
    let since = SinceCut {
        called_off: vec![on(22)],
        came_back: vec![on(8)],
        put_back: vec![change(1, &[CutPart::Title])],
        ..SinceCut::default()
    };
    let one = after(1, these(since));
    let face = face(&one, AccountKind::WorkOrSchool, &calendar(NOW));
    assert_eq!(face.title, "Changed while the series was split");
    let above: Vec<&str> = face.lines.iter().map(|line| line.above.as_str()).collect();
    assert_eq!(above, ["", "Microsoft changed earlier meetings too:", ""]);
    assert_eq!(face.act, "Show the new series");
    assert_eq!(shows(&one), one.key);
    assert_eq!(
        bar(&one, AccountKind::WorkOrSchool).as_deref(),
        Some("“Design review” was changed by somebody else while the series was split.")
    );
}

#[test]
fn what_nobody_can_tell_is_a_toast_and_no_bar() {
    let more = || {
        these(SinceCut {
            may_be_more: true,
            ..SinceCut::default()
        })
    };
    for since in [CutSince::CannotTell, more()] {
        let one = after(1, since);
        assert_eq!(what(&one), What::Unsure);
        assert_eq!(bar(&one, AccountKind::Gmail), None);
        let notice = unsure(&one, &calendar(NOW));
        assert_eq!(
            notice.text,
            "“Design review” has a new series from 15 December. A change that somebody made in the same moment may be missing."
        );
        assert_eq!(
            notice.offer,
            Some((
                "Look them over",
                Offer::ShowEvent(meeting_of(2, 15), day(15))
            ))
        );
        assert!(!notice.error);
        // It was deleted since: there is nothing to look over.
        let notice = unsure(&After { key: None, ..one }, &calendar(NOW));
        assert_eq!(
            notice.text,
            "“Design review” has a new series. A change that somebody made in the same moment may be missing."
        );
        assert_eq!(notice.offer, None);
    }
    for since in [CutSince::Nothing, these(SinceCut::default())] {
        let one = after(1, since);
        assert_eq!(what(&one), What::Nothing);
        assert_eq!(bar(&one, AccountKind::Gmail), None);
    }
}

#[test]
fn a_day_leads_to_its_meeting_and_to_itself_when_that_is_not_there() {
    let since = SinceCut {
        series: vec![CutPart::Title],
        called_off: vec![on(22), on(29)],
        came_back: vec![on(8)],
        ..SinceCut::default()
    };
    let mut one = after(1, these(since));
    assert_eq!(meeting(&one, 0, 0), None);
    assert_eq!(
        meeting(&one, 1, 1),
        Some((Some(meeting_of(2, 29)), day(29)))
    );
    assert_eq!(meeting(&one, 2, 0), Some((Some(meeting_of(1, 8)), day(8))));
    for (line, day) in [(1, 2), (3, 0)] {
        assert_eq!(meeting(&one, line, day), None);
    }
    assert_eq!(
        to_cancel(&one, 1),
        Some(vec![
            (meeting_of(2, 22), day(22)),
            (meeting_of(2, 29), day(29))
        ])
    );
    assert_eq!((to_cancel(&one, 0), to_cancel(&one, 2)), (None, None));

    // One of them was called off there meanwhile: "them" would say too much.
    let cut = one.cut.as_mut().expect("it was cut");
    cut.meetings.retain(|one| one.named != on(29));
    assert_eq!(meeting(&one, 1, 1), Some((None, day(29))));
    assert_eq!(to_cancel(&one, 1), None);
    let shown = face(&one, AccountKind::Gmail, &calendar(NOW));
    assert_eq!(shown.lines[1].act, "");
    assert_eq!(rows(&shown.lines[1])[1], ("Tue 29 December", ""));
}

/// The 22nd is gone in the new series, and the one of the 23rd was moved there: a yes would cancel a meeting nobody named.
#[test]
fn a_neighbour_on_the_same_day_can_be_opened_but_is_never_cancelled() {
    for called_off in [vec![on(22)], vec![on(22), on(29)]] {
        let since = SinceCut {
            called_off,
            ..SinceCut::default()
        };
        let mut one = after(1, these(since));
        let cut = one.cut.as_mut().expect("it was cut");
        cut.meetings[0].key = meeting_of(2, 23);
        cut.meetings[0].is_certain = false;
        assert_eq!(to_cancel(&one, 0), None);
        assert_eq!(
            meeting(&one, 0, 0),
            Some((Some(meeting_of(2, 23)), day(22)))
        );
        let shown = face(&one, AccountKind::Gmail, &calendar(NOW));
        assert_eq!(shown.lines[0].act, "");
        assert!(shown.lines[0].opens);
        assert_eq!(rows(&shown.lines[0])[0], ("Tue 22 December", ""));
    }
}

#[test]
fn without_a_series_to_show_there_is_only_the_way_back() {
    let since = SinceCut {
        perhaps_called_off: vec![on(22)],
        ..SinceCut::default()
    };
    let mut one = after(1, these(since));
    one.key = None;
    let shown = face(&one, AccountKind::Gmail, &calendar(NOW));
    assert_eq!((shown.act, shown.focused), ("", "back"));
    // The day it was cut at is known all the same.
    assert_eq!(
        shown.words,
        ["The new series starts on Tuesday 15 December. It doesn't have this:"]
    );
    one.cut = None;
    let shown = face(&one, AccountKind::Gmail, &calendar(NOW));
    assert_eq!(shown.words, ["The new series doesn't have this:"]);
}

#[test]
fn what_the_server_says_in_words_of_its_own_and_who_answered_are_named() {
    let face = said(SinceCut {
        series: vec![
            CutPart::Description,
            CutPart::Time,
            CutPart::Repeats,
            CutPart::People,
            CutPart::Online,
            CutPart::Other,
        ],
        other: vec!["guestsCanModify".to_owned()],
        answers: vec![answer("Lena Fischer", "I may be late")],
        ..SinceCut::default()
    });
    let [series, answers] = face.lines.as_slice() else {
        panic!("{face:?}")
    };
    assert_eq!(
        series.title,
        "The old series has a new description, another time, another way to repeat, other people, another way to join and something my-mail doesn't know"
    );
    // Neither its title nor its place is new.
    assert_eq!(series.words, "");
    assert_eq!(series.code, "guestsCanModify");
    assert_eq!(answers.title, "Lena Fischer answered meanwhile");
    assert_eq!(answers.people[0].3, "“I may be late”");
    let face = said(SinceCut {
        answers: ["Ann", "Ben", "Cem", "Dora"]
            .map(|name| answer(name, ""))
            .to_vec(),
        ..SinceCut::default()
    });
    assert_eq!(face.lines[0].title, "4 people answered meanwhile");
    assert_eq!(
        face.lines[0].people,
        [] as [(String, String, String, String); 0]
    );
}
