//! What a card says several times: one of them is shown and changed, and the others are neither lost nor kept from the reader.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

use my_mail_ical::{CardDate, Contact, Name, PartialDate};

const LINES: [&str; 13] = [
    "N;SORT-AS=\"Fischer\":Fischer;Lena,Marie;;;;x",
    "FN:Lena",
    "FN;LANGUAGE=ja:\u{30ec}\u{30ca}",
    "NICKNAME:Le,Ni\\,na",
    "NICKNAME:Boss",
    "ORG;TYPE=work:A;B;C",
    "ORG:Second",
    "TITLE:",
    "TITLE;TYPE=work:One",
    "TITLE:Two",
    "NOTE:first",
    "NOTE:second\\nline",
    "BDAY:19840202",
];

fn card() -> Contact {
    let lines = LINES.join("\r\n");
    let text = format!("BEGIN:VCARD\r\nVERSION:4.0\r\nUID:1\r\n{lines}\r\nEND:VCARD\r\n");
    Contact::read_all(text.as_bytes()).unwrap().remove(0)
}

/// The lines that are not in the card any more, and the new ones.
fn changed(change: impl FnOnce(&mut Contact)) -> (Vec<String>, Vec<String>) {
    let lines = |card: &Contact| -> Vec<String> {
        let text = card.to_text();
        text.lines().map(str::to_owned).collect()
    };
    let before = card();
    let mut after = before.clone();
    change(&mut after);
    let (before, after) = (lines(&before), lines(&after));
    let beside = |some: &[String], others: &[String]| {
        let some = some.iter().filter(|line| !others.contains(line));
        some.cloned().collect::<Vec<_>>()
    };
    (beside(&before, &after), beside(&after, &before))
}

#[test]
fn the_first_is_shown_and_the_others_are_said() {
    let card = card();
    assert_eq!(card.full_name(), "Lena");
    assert_eq!(card.other_full_names(), ["\u{30ec}\u{30ca}"]);
    assert_eq!(card.nickname(), "Le");
    assert_eq!(card.other_nicknames(), ["Ni,na", "Boss"]);
    assert_eq!(card.company(), ("A".to_owned(), "B, C".to_owned()));
    assert_eq!(
        card.other_companies(),
        [("Second".to_owned(), String::new())]
    );
    // An empty one says nothing.
    assert_eq!(
        (card.title(), card.other_titles()),
        ("One".to_owned(), vec!["Two".to_owned()])
    );
    assert_eq!(
        (card.note(), card.other_notes()),
        ("first".to_owned(), vec!["second\nline".to_owned()])
    );
}

#[test]
fn a_change_touches_the_one_that_was_shown() {
    type Change = fn(&mut Contact);
    let cases: [(Change, &str, Option<&str>); 11] = [
        (
            |card| card.set_note("mine"),
            "NOTE:first",
            Some("NOTE:mine"),
        ),
        (|card| card.set_note(""), "NOTE:first", None),
        (
            |card| card.set_title("J"),
            "TITLE;TYPE=work:One",
            Some("TITLE;TYPE=work:J"),
        ),
        (|card| card.set_title(""), "TITLE;TYPE=work:One", None),
        (
            |card| card.set_company("Z", "B, C"),
            "ORG;TYPE=work:A;B;C",
            Some("ORG;TYPE=work:Z;B;C"),
        ),
        (
            |card| card.set_company("Z", "D"),
            "ORG;TYPE=work:A;B;C",
            Some("ORG;TYPE=work:Z;D"),
        ),
        (|card| card.set_company("", ""), "ORG;TYPE=work:A;B;C", None),
        (
            |card| card.set_nickname("Leni"),
            "NICKNAME:Le,Ni\\,na",
            Some("NICKNAME:Leni,Ni\\,na"),
        ),
        (
            |card| card.set_nickname(""),
            "NICKNAME:Le,Ni\\,na",
            Some("NICKNAME:Ni\\,na"),
        ),
        (
            |card| card.set_full_name("Lena F."),
            "FN:Lena",
            Some("FN:Lena F."),
        ),
        (|card| card.set_birthday(None), "BDAY:19840202", None),
    ];
    for (change, gone, new) in cases {
        let (was, now) = changed(change);
        assert_eq!(was, [gone]);
        assert_eq!(now, new.into_iter().collect::<Vec<_>>(), "{gone}");
    }
}

#[test]
fn a_new_family_name_leaves_the_other_parts_as_they_are_written() {
    let (was, now) = changed(|card| {
        let family = "Weber".to_owned();
        let name = Name {
            family,
            ..card.name()
        };
        card.set_name(&name);
    });
    assert_eq!(was, [LINES[0], "FN:Lena"]);
    assert_eq!(now, ["N:Weber;Lena,Marie;;;;x", "FN:Lena Marie Weber"]);
}

#[test]
fn the_day_written_in_another_script_stays() {
    let text = "BEGIN:VCARD\r\nVERSION:4.0\r\nUID:1\r\nFN:A\r\nBDAY;ALTID=1:19840202\r\n\
                BDAY;ALTID=1;VALUE=text:Showa 59\r\nEND:VCARD\r\n";
    let mut card = Contact::read_all(text.as_bytes()).unwrap().remove(0);
    let day = PartialDate::yearly(3, 4).unwrap();
    card.set_birthday(Some(&CardDate::Day(day)));
    let text = card.to_text();
    assert!(text.contains("BDAY;ALTID=1:--0304\r\n"), "{text}");
    assert!(text.contains("Showa 59"), "{text}");
}

#[test]
fn what_is_not_there_is_added() {
    let text = "BEGIN:VCARD\r\nVERSION:3.0\r\nUID:1\r\nN:;A;;;\r\nFN:A\r\nTITLE:\r\nEND:VCARD\r\n";
    let mut card = Contact::read_all(text.as_bytes()).unwrap().remove(0);
    card.set_note("a, b");
    card.set_title("Lead");
    card.set_company("", "Platform");
    card.set_nickname("Al");
    let text = card.to_text();
    for line in [
        "NOTE:a\\, b\r\n",
        "TITLE:Lead\r\n",
        "ORG:;Platform\r\n",
        "NICKNAME:Al\r\n",
    ] {
        assert!(text.contains(line), "{line}: {text}");
    }
    assert_eq!(text.matches("TITLE").count(), 1);
}
