//! What a contact says between the model and `crates/ical`, whose types Google's client and that for `CardDAV` share.

use jiff::civil::Date;
use my_mail_ical::{Chat, Email, Label, Name, Page, PartialDate, Phone, PostalAddress};
use my_mail_model::{
    Birthday, ContactChat, ContactDay, ContactEmail, ContactLabel, ContactPage, ContactPhone,
    ContactPostal, PersonName, is_bidi_control,
};

/// Text as it is shown: on its lines, without what steers a screen.
pub(super) fn clean(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\t', " ");
    let shown = |sign: &char| *sign == '\n' || !(sign.is_control() || is_bidi_control(*sign));
    let text: String = text.chars().filter(shown).collect();
    text.trim().to_owned()
}

/// The same on one line.
pub(super) fn line(text: &str) -> String {
    let words = clean(text);
    words.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn label(said: &Label) -> ContactLabel {
    match said {
        Label::Home => ContactLabel::Home,
        Label::Work => ContactLabel::Work,
        Label::Mobile => ContactLabel::Mobile,
        Label::Main => ContactLabel::Main,
        Label::HomeFax => ContactLabel::HomeFax,
        Label::WorkFax => ContactLabel::WorkFax,
        Label::OtherFax => ContactLabel::OtherFax,
        Label::Pager => ContactLabel::Pager,
        Label::Other => ContactLabel::Other,
        Label::Custom(words) => {
            let words = line(words);
            if words.is_empty() {
                ContactLabel::Other
            } else {
                ContactLabel::Custom(words)
            }
        }
    }
}

fn to_label(wished: &ContactLabel) -> Label {
    match wished {
        ContactLabel::Home => Label::Home,
        ContactLabel::Work => Label::Work,
        ContactLabel::Mobile => Label::Mobile,
        ContactLabel::Main => Label::Main,
        ContactLabel::HomeFax => Label::HomeFax,
        ContactLabel::WorkFax => Label::WorkFax,
        ContactLabel::OtherFax => Label::OtherFax,
        ContactLabel::Pager => Label::Pager,
        ContactLabel::Custom(words) if !words.trim().is_empty() => Label::Custom(line(words)),
        ContactLabel::Other | ContactLabel::Custom(_) => Label::Other,
    }
}

/// The name in its parts. Where a card has none of them, the name it is shown with stands as the first name, unless that is the
/// company's: it could not be seen or corrected otherwise.
pub(super) fn name(said: &Name, shown: &str, company: &str) -> PersonName {
    let name = PersonName {
        given: line(&said.given),
        middle: line(&said.middle),
        family: line(&said.family),
        prefix: line(&said.prefix),
        suffix: line(&said.suffix),
    };
    let shown = line(shown);
    if name == PersonName::default() && shown != line(company) {
        return PersonName {
            given: shown,
            ..name
        };
    }
    name
}

pub(super) fn to_name(wished: &PersonName) -> Name {
    Name {
        given: line(&wished.given),
        middle: line(&wished.middle),
        family: line(&wished.family),
        prefix: line(&wished.prefix),
        suffix: line(&wished.suffix),
    }
}

pub(super) fn emails(said: &[Email]) -> Vec<ContactEmail> {
    let all = said.iter().map(|one| ContactEmail {
        address: line(&one.address),
        label: label(&one.label),
        is_preferred: one.is_preferred,
    });
    all.collect()
}

pub(super) fn to_emails(wished: &[ContactEmail]) -> Vec<Email> {
    let all = wished.iter().map(|one| Email {
        address: line(&one.address),
        label: to_label(&one.label),
        is_preferred: one.is_preferred,
    });
    all.filter(|one| !one.address.is_empty()).collect()
}

pub(super) fn phones(said: &[Phone]) -> Vec<ContactPhone> {
    let all = said.iter().map(|one| ContactPhone {
        number: line(&one.number),
        label: label(&one.label),
        is_preferred: one.is_preferred,
    });
    all.collect()
}

pub(super) fn to_phones(wished: &[ContactPhone]) -> Vec<Phone> {
    let all = wished.iter().map(|one| Phone {
        number: line(&one.number),
        label: to_label(&one.label),
        is_preferred: one.is_preferred,
    });
    all.filter(|one| !one.number.is_empty()).collect()
}

pub(super) fn addresses(said: &[PostalAddress]) -> Vec<ContactPostal> {
    let all = said.iter().map(|one| ContactPostal {
        po_box: clean(&one.po_box),
        extended: clean(&one.extended),
        street: clean(&one.street),
        city: clean(&one.city),
        region: clean(&one.region),
        code: clean(&one.code),
        country: clean(&one.country),
        label: label(&one.label),
    });
    all.collect()
}

pub(super) fn to_addresses(wished: &[ContactPostal]) -> Vec<PostalAddress> {
    let all = wished.iter().map(|one| PostalAddress {
        po_box: clean(&one.po_box),
        extended: clean(&one.extended),
        street: clean(&one.street),
        city: clean(&one.city),
        region: clean(&one.region),
        code: clean(&one.code),
        country: clean(&one.country),
        label: to_label(&one.label),
    });
    let nowhere = |one: &PostalAddress| {
        let label = one.label.clone();
        *one == PostalAddress {
            label,
            ..PostalAddress::default()
        }
    };
    all.filter(|one| !nowhere(one)).collect()
}

pub(super) fn pages(said: &[Page]) -> Vec<ContactPage> {
    let all = said.iter().map(|one| ContactPage {
        address: line(&one.address),
        label: label(&one.label),
    });
    all.collect()
}

pub(super) fn to_pages(wished: &[ContactPage]) -> Vec<Page> {
    let all = wished.iter().map(|one| Page {
        address: line(&one.address),
        label: to_label(&one.label),
    });
    all.filter(|one| !one.address.is_empty()).collect()
}

pub(super) fn chats(said: &[Chat]) -> Vec<ContactChat> {
    let all = said.iter().map(|one| ContactChat {
        address: line(&one.address),
        service: line(&one.service),
        label: label(&one.label),
    });
    all.collect()
}

pub(super) fn to_chats(wished: &[ContactChat]) -> Vec<Chat> {
    let all = wished.iter().map(|one| Chat {
        address: line(&one.address),
        service: line(&one.service),
        label: to_label(&one.label),
    });
    all.filter(|one| !one.address.is_empty()).collect()
}

/// A day. `words` is what stands there when it is not known whole.
pub(super) fn day(said: PartialDate, words: &str) -> ContactDay {
    let whole = said.month_day().and_then(|(month, day)| {
        let year = said.year().map(u16::try_from).transpose().ok()?;
        Birthday::new(year, month.try_into().ok()?, day.try_into().ok()?)
    });
    match (whole, said.year()) {
        (Some(day), _) => ContactDay::Day(day),
        (None, Some(year)) if words.is_empty() => ContactDay::Words(year.to_string()),
        (None, _) if words.is_empty() => ContactDay::Unsaid,
        (None, _) => ContactDay::Words(line(words)),
    }
}

/// `None` when there is no such day in the calendar.
pub(super) fn to_day(wished: Birthday) -> Option<PartialDate> {
    let (month, day) = (
        wished.month().try_into().ok()?,
        wished.day().try_into().ok()?,
    );
    match wished.year() {
        Some(year) => Date::new(year.try_into().ok()?, month, day)
            .ok()
            .map(PartialDate::full),
        None => PartialDate::yearly(month, day),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_label_comes_back() {
        for one in [
            ContactLabel::Home,
            ContactLabel::Work,
            ContactLabel::Mobile,
            ContactLabel::Main,
            ContactLabel::HomeFax,
            ContactLabel::WorkFax,
            ContactLabel::OtherFax,
            ContactLabel::Pager,
            ContactLabel::Other,
            ContactLabel::Custom("Boat".to_owned()),
        ] {
            assert_eq!(label(&to_label(&one)), one);
        }
        let empty = Label::Custom(" \u{202e}".to_owned());
        assert_eq!(label(&empty), ContactLabel::Other);
    }

    #[test]
    fn a_day_is_shown_as_far_as_it_is_known() {
        for (year, month, of) in [(Some(1984), 2, 2), (None, 2, 29)] {
            let birthday = Birthday::new(year, month, of).unwrap();
            let there = to_day(birthday).unwrap();
            assert_eq!(day(there, ""), ContactDay::Day(birthday));
        }
    }

    #[test]
    fn what_steers_a_screen_is_not_shown() {
        assert_eq!(clean(" a\u{202e}b\r\nc\u{7}\td "), "ab\nc d");
        assert_eq!(line("a\n b"), "a b");
    }

    #[test]
    fn a_name_said_as_a_whole_can_be_seen() {
        let none = Name::default();
        assert_eq!(name(&none, "Lena Fischer", "Example").given, "Lena Fischer");
        assert_eq!(name(&none, "Example", "Example"), PersonName::default());
        let given = Name {
            given: "Lena".to_owned(),
            ..Name::default()
        };
        assert_eq!(name(&given, "Boss", "").given, "Lena");
    }
}
