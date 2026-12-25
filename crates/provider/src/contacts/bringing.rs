//! A contact out of a file, as the address book that gets it can keep it. **What it has no place for goes into the notes**, as the words it
//! is: a fourth address, a number of a kind it does not know, a second company.

use my_mail_ical::Contact;
use my_mail_model::{
    ContactAbilities, ContactCard, ContactChat, ContactDay, ContactEmail, ContactLabel,
    ContactLimits, ContactPage, ContactPhone, ContactPostal, EmailAddress,
};

use super::dav;
use super::files::SHOWN;
use super::words;

/// Of the names programs make up, those that say something about a person. The others are how a program finds its own things again.
const TELLING: [&str; 8] = [
    "X-ABDATE",
    "X-ABRELATEDNAMES",
    "X-ANNIVERSARY",
    "X-ASSISTANT",
    "X-MANAGER",
    "X-PHONETIC-FIRST-NAME",
    "X-PHONETIC-LAST-NAME",
    "X-SPOUSE",
];

/// What says nothing about a person.
const TECHNICAL: [&str; 6] = [
    "CLASS",
    "CLIENTPIDMAP",
    "MAILER",
    "PROFILE",
    "SORT-STRING",
    "SOURCE",
];

/// The group everybody is in at Google, as it writes that into its files.
const EVERYBODY: &str = "* myContacts";

/// What a contact of a file is to be, and whether something of it does not come along: a picture, a spouse, the groups it was in.
#[must_use]
pub fn bring_contact(said: &Contact, can: &ContactAbilities) -> (ContactCard, bool) {
    let mut card = dav::card(said);
    let mut lines: Vec<String> = Vec::new();
    lines.extend(dav::others(said).into_iter().map(|more| more.text));
    if let Some(limits) = &can.limits {
        fit(&mut card, limits, &mut lines);
    }
    if !can.kinds_of_email {
        for email in &mut card.emails {
            let label = std::mem::replace(&mut email.label, ContactLabel::Other);
            if let ContactLabel::Custom(_) = &label {
                lines.push(line(&label, &email.address));
            }
        }
    }
    // Only a file can say a birthday in words. Google, which has favourites, wants a day, and so does Microsoft.
    let day = match &card.birthday {
        ContactDay::Words(text) if can.limits.is_some() || can.favourites => Some(text.clone()),
        ContactDay::Day(day) if day.year().is_none() && !can.birthday_without_year => {
            Some(format!("--{:02}-{:02}", day.month(), day.day()))
        }
        _ => None,
    };
    if let Some(day) = day {
        card.birthday = ContactDay::Unsaid;
        lines.push(day);
    }
    lines.retain(|line| !line.trim().is_empty() && !card.notes.contains(line.as_str()));
    if !lines.is_empty() {
        let notes = card.notes.trim_end();
        let gap = if notes.is_empty() { "" } else { "\n\n" };
        card.notes = format!("{notes}{gap}{}", lines.join("\n"));
    }
    (card, is_more_said(said))
}

fn is_more_said(said: &Contact) -> bool {
    let is_told = |name: &str| {
        let is_in = |names: &[&str]| names.iter().any(|own| name.eq_ignore_ascii_case(own));
        let is_made_up = name
            .get(..2)
            .is_some_and(|start| start.eq_ignore_ascii_case("X-"));
        !is_in(&SHOWN) && !is_in(&TECHNICAL) && (!is_made_up || is_in(&TELLING))
    };
    let mut properties = said.component().properties().iter();
    properties.any(|property| is_told(property.name()))
        || said.categories().iter().any(|group| group != EVERYBODY)
}

/// Something with the name somebody gave it.
fn line(label: &ContactLabel, text: &str) -> String {
    let text = words::line(text);
    match label {
        ContactLabel::Custom(name) if !name.trim().is_empty() && !text.is_empty() => {
            format!("{}: {text}", words::line(name))
        }
        _ => text,
    }
}

/// Leaves of a list what has a place, and the rest as words.
fn split<T>(
    list: &mut Vec<T>,
    lines: &mut Vec<String>,
    mut has_place: impl FnMut(&T) -> bool,
    words: impl Fn(&T) -> String,
) {
    let (stay, go): (Vec<T>, Vec<T>) = std::mem::take(list)
        .into_iter()
        .partition(|one| has_place(one));
    *list = stay;
    lines.extend(go.iter().map(words));
}

/// Counts places of a kind: says whether there is one more.
fn takes(places: &mut usize) -> bool {
    let is_one = *places > 0;
    *places = places.saturating_sub(1);
    is_one
}

fn fit(card: &mut ContactCard, limits: &ContactLimits, lines: &mut Vec<String>) {
    // The one to write to, and the one to call, are not those that have no place.
    card.emails.sort_by_key(|one| !one.is_preferred);
    card.phones.sort_by_key(|one| !one.is_preferred);
    let mut emails = limits.emails;
    split(
        &mut card.emails,
        lines,
        |one: &ContactEmail| {
            words::line(&one.address).parse::<EmailAddress>().is_ok() && takes(&mut emails)
        },
        |one| line(&one.label, &one.address),
    );
    let (mut work, mut home) = (limits.work_phones, limits.home_phones);
    let mut mobile = limits.mobile_phones;
    split(
        &mut card.phones,
        lines,
        |one: &ContactPhone| match one.label {
            ContactLabel::Work => takes(&mut work),
            ContactLabel::Home => takes(&mut home),
            ContactLabel::Mobile => takes(&mut mobile),
            _ => false,
        },
        |one| line(&one.label, &one.number),
    );
    let mut there: Vec<ContactLabel> = Vec::new();
    split(
        &mut card.addresses,
        lines,
        |one: &ContactPostal| {
            let is_known = matches!(
                one.label,
                ContactLabel::Work | ContactLabel::Home | ContactLabel::Other
            );
            let own = there.iter().filter(|label| **label == one.label).count();
            there.push(one.label.clone());
            is_known && own < limits.addresses
        },
        |one| line(&one.label, &postal(one)),
    );
    let mut pages = limits.pages;
    split(
        &mut card.pages,
        lines,
        |_: &ContactPage| takes(&mut pages),
        |one| line(&one.label, &one.address),
    );
    for page in &mut card.pages {
        // The one page there is room for is that of the company.
        page.label = ContactLabel::Work;
    }
    let mut chats = limits.chats;
    split(
        &mut card.chats,
        lines,
        |one: &ContactChat| one.service.trim().is_empty() && takes(&mut chats),
        |one| line(&ContactLabel::Custom(one.service.clone()), &one.address),
    );
    for chat in &mut card.chats {
        chat.label = ContactLabel::Other;
    }
}

fn postal(one: &ContactPostal) -> String {
    let parts = [
        &one.po_box,
        &one.extended,
        &one.street,
        &one.code,
        &one.city,
        &one.region,
        &one.country,
    ];
    let parts = parts.map(|part| words::line(part));
    let parts = parts.into_iter().filter(|part| !part.is_empty());
    parts.collect::<Vec<_>>().join(", ")
}

#[cfg(test)]
mod tests {
    use my_mail_model::AccountKind;

    use super::*;
    use crate::contacts::abilities;

    const MICROSOFT: ContactAbilities = abilities::at_microsoft(AccountKind::Personal);
    const SERVER: ContactAbilities = abilities::at_server();

    fn brought(lines: &str, can: &ContactAbilities) -> (ContactCard, bool) {
        let lines = lines.replace('\n', "\r\n");
        let text = format!(
            "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Ann Lee\r\nN:Lee;Ann;;;\r\n{lines}\r\nEND:VCARD\r\n"
        );
        let all = Contact::read_all(text.as_bytes()).unwrap();
        bring_contact(&all[0], can)
    }

    #[test]
    fn a_server_of_files_keeps_it_as_it_is() {
        let lines = "EMAIL;TYPE=HOME:a@example.com\nEMAIL:b@example.com\nEMAIL:c@example.com\nEMAIL:d@example.com\nTEL;TYPE=PAGER:1\nIMPP:xmpp:ann@example.com\nBDAY:--0412\nNOTE:Rows";
        let (card, is_more) = brought(lines, &SERVER);
        assert_eq!(
            (card.emails.len(), card.phones.len(), card.chats.len()),
            (4, 1, 1)
        );
        assert_eq!(card.emails[0].label, ContactLabel::Home);
        assert!(matches!(card.birthday, ContactDay::Day(_)));
        assert_eq!((card.notes.as_str(), is_more), ("Rows", false));
    }

    #[test]
    fn what_has_no_place_goes_into_the_notes() {
        let lines = "EMAIL:a@example.com\nEMAIL:b@example.com\nEMAIL:c@example.com\nEMAIL;TYPE=PREF:d@example.com\nEMAIL:nobody\n\
            TEL;TYPE=CELL:1\nTEL;TYPE=CELL:2\nTEL;TYPE=WORK:3\nTEL;TYPE=PAGER:4\nitem1.TEL:5\nitem1.X-ABLabel:Boat\n\
            URL:https://a.example\nURL:https://b.example\nADR;TYPE=HOME:;;Mole 1;Kiel;;24103;\nADR;TYPE=HOME:;;Mole 2;Kiel;;24103;\n\
            BDAY:--0412\nNOTE:Rows";
        let (card, is_more) = brought(lines, &MICROSOFT);
        let emails: Vec<_> = card.emails.iter().map(|one| one.address.as_str()).collect();
        assert_eq!(emails, ["d@example.com", "a@example.com", "b@example.com"]);
        assert!(
            card.emails
                .iter()
                .all(|one| one.label == ContactLabel::Other)
        );
        let phones: Vec<_> = card.phones.iter().map(|one| one.number.as_str()).collect();
        assert_eq!(phones, ["1", "3"]);
        assert_eq!((card.pages.len(), card.addresses.len()), (1, 1));
        assert_eq!(card.birthday, ContactDay::Unsaid);
        let expected = "Rows\n\nc@example.com\nnobody\n2\n4\nBoat: 5\nMole 2, 24103, Kiel\nhttps://b.example\n--04-12";
        assert_eq!((card.notes.as_str(), is_more), (expected, false));
    }

    #[test]
    fn what_it_says_twice_stands_in_the_notes_too() {
        let (card, _) = brought("ORG:Club;Boats\nORG:Yard\nTITLE:Cox\nTITLE:Smith", &SERVER);
        assert_eq!(
            (card.company.as_str(), card.job_title.as_str()),
            ("Club", "Cox")
        );
        assert_eq!(card.notes, "Yard\nSmith");
    }

    #[test]
    fn what_does_not_come_along_is_noticed() {
        for (lines, is_more) in [
            ("X-ABUID:1", false),
            ("CATEGORIES:* myContacts", false),
            ("CATEGORIES:Rowing", true),
            ("PHOTO;ENCODING=b;TYPE=PNG:AAAA", true),
            ("item1.X-ABRELATEDNAMES:Ben", true),
            ("ROLE:Captain", true),
        ] {
            assert_eq!(brought(lines, &SERVER).1, is_more, "{lines}");
        }
    }
}
