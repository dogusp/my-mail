//! The states of an event between the model and `crates/ical`, whose words Google's client and that for `CalDAV` share.

use my_mail_ical::{Address, Attendee, Class, Role};
use my_mail_model::{
    Answer, AttendeeKind, ClaimedAddress, DisplayName, EmailAddress, Invited, Invitee, Mailbox,
    Privacy, Reminder, ReminderAt, Reminders, ShowAs,
};

pub(super) const fn show_as(said: my_mail_ical::ShowAs) -> ShowAs {
    use my_mail_ical::ShowAs as Ical;
    match said {
        Ical::Busy => ShowAs::Busy,
        Ical::Free => ShowAs::Free,
        Ical::Tentative => ShowAs::Tentative,
        Ical::Away => ShowAs::Away,
        Ical::Elsewhere => ShowAs::Elsewhere,
    }
}

pub(super) const fn to_show_as(wished: ShowAs) -> my_mail_ical::ShowAs {
    use my_mail_ical::ShowAs as Ical;
    match wished {
        ShowAs::Busy => Ical::Busy,
        ShowAs::Free => Ical::Free,
        ShowAs::Tentative => Ical::Tentative,
        ShowAs::Away => Ical::Away,
        ShowAs::Elsewhere => Ical::Elsewhere,
    }
}

pub(super) const fn privacy(said: Class) -> Privacy {
    match said {
        Class::Public => Privacy::Normal,
        Class::Private => Privacy::Private,
        Class::Confidential => Privacy::Confidential,
    }
}

pub(super) const fn to_class(wished: Privacy) -> Class {
    match wished {
        Privacy::Normal => Class::Public,
        Privacy::Private => Class::Private,
        Privacy::Confidential => Class::Confidential,
    }
}

pub(super) const fn answer(said: my_mail_ical::Answer) -> Answer {
    use my_mail_ical::Answer as Ical;
    match said {
        Ical::Accepted => Answer::Accepted,
        Ical::Tentative => Answer::Tentative,
        Ical::Declined => Answer::Declined,
        Ical::NeedsAction | Ical::Delegated => Answer::None,
    }
}

pub(super) const fn to_answer(given: Answer) -> my_mail_ical::Answer {
    use my_mail_ical::Answer as Ical;
    match given {
        Answer::Accepted => Ical::Accepted,
        Answer::Tentative => Ical::Tentative,
        Answer::Declined => Ical::Declined,
        Answer::None => Ical::NeedsAction,
    }
}

pub(super) fn mailbox(name: &str, address: &str) -> Mailbox {
    Mailbox {
        name: DisplayName::new(name),
        address: ClaimedAddress::new(address),
    }
}

/// An address of a file, as it is shown: without `mailto:` where it is one of mail.
pub(super) fn shown(address: &Address) -> String {
    address
        .email()
        .unwrap_or_else(|| address.as_str().to_owned())
}

pub(super) fn invited(person: &Attendee) -> Invited {
    use my_mail_ical::AttendeeKind as Ical;
    Invited {
        who: mailbox(&person.name, &shown(&person.address)),
        kind: match (person.kind, person.role) {
            (Ical::Room | Ical::Resource, _) => AttendeeKind::Resource,
            (_, Role::Optional | Role::Informed) => AttendeeKind::Optional,
            _ => AttendeeKind::Required,
        },
        answer: answer(person.answer),
        note: person.comment.clone(),
        proposes: None,
    }
}

/// Somebody to be invited. An answer is asked of a person and of a room alike.
pub(super) fn attendee(who: &Invitee) -> Attendee {
    let mut person = Attendee::new(Address::mailbox(who.address.as_str()), &who.name);
    person.asks = true;
    set_kind(&mut person, who.kind);
    person
}

pub(super) fn set_kind(person: &mut Attendee, kind: AttendeeKind) {
    use my_mail_ical::AttendeeKind as Ical;
    match kind {
        AttendeeKind::Required => person.role = Role::Required,
        AttendeeKind::Optional => person.role = Role::Optional,
        AttendeeKind::Resource if matches!(person.kind, Ical::Room | Ical::Resource) => {}
        AttendeeKind::Resource => person.kind = Ical::Resource,
    }
}

pub(super) fn emails(addresses: &[Address]) -> Vec<EmailAddress> {
    addresses
        .iter()
        .filter_map(|address| address.email()?.parse().ok())
        .collect()
}

/// The reminders after the shown one was changed ([`EventWish::reminder`](my_mail_model::EventWish::reminder)), in place of
/// those there are.
pub(super) fn with_reminder(there: &[Reminder], minutes: Option<u32>) -> Vec<Reminder> {
    let mut left = there.to_vec();
    let Some(minutes) = minutes else {
        left.retain(|reminder| reminder.by_mail);
        return left;
    };
    let made = Reminder {
        at: ReminderAt::BeforeStart(i32::try_from(minutes).unwrap_or(i32::MAX)),
        by_mail: false,
    };
    let shown = Reminders::Own(left.clone()).shown(&[]);
    let old = shown.and_then(|shown| {
        left.iter().position(|reminder| {
            !reminder.by_mail
                && matches!(reminder.at, ReminderAt::BeforeStart(at) if u32::try_from(at) == Ok(shown))
        })
    });
    match old {
        Some(at) => left[at] = made,
        None => left.push(made),
    }
    left
}

/// Whether a text is HTML, for a server that does not say it.
pub(super) fn is_html(text: &str) -> bool {
    let has_tag = text.match_indices('<').any(|(at, _)| {
        let rest = &text[at + 1..];
        rest.starts_with(|letter: char| letter.is_ascii_alphabetic() || letter == '/')
            && rest.contains('>')
    });
    has_tag
        || text.match_indices('&').any(|(at, _)| {
            let name = text[at + 1..].split(';').next().unwrap_or_default();
            text[at + 1..].len() > name.len()
                && (2..=10).contains(&name.len())
                && name
                    .bytes()
                    .all(|letter| letter.is_ascii_alphanumeric() || letter == b'#')
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn popup(minutes: i32) -> Reminder {
        Reminder {
            at: ReminderAt::BeforeStart(minutes),
            by_mail: false,
        }
    }

    #[test]
    fn one_reminder_takes_the_place_of_the_one_shown() {
        let mail = Reminder {
            by_mail: true,
            ..popup(60)
        };
        let after = popup(-5);
        let there = [popup(10), mail, popup(30), after];
        assert_eq!(
            with_reminder(&there, Some(20)),
            [popup(10), mail, popup(20), after]
        );
        assert_eq!(with_reminder(&there, None), [mail]);
        assert_eq!(with_reminder(&[mail], Some(0)), [mail, popup(0)]);
        assert_eq!(with_reminder(&[], None), []);
    }

    #[test]
    fn a_text_is_html_when_something_in_it_is() {
        for html in [
            "<b>Hi</b>",
            "a<br>b",
            "</p>",
            "Ben &amp; Ann",
            "&#39;",
            "x <a href=\"https://example.com\">y</a>",
        ] {
            assert!(is_html(html), "{html}");
        }
        for plain in [
            "",
            "1 < 2 and 3 > 2",
            "<3",
            "Ben & Ann",
            "a & b; c",
            "me <",
            "R&D",
        ] {
            assert!(!is_html(plain), "{plain}");
        }
    }

    #[test]
    fn the_words_are_the_same_both_ways() {
        for one in [
            ShowAs::Busy,
            ShowAs::Free,
            ShowAs::Tentative,
            ShowAs::Away,
            ShowAs::Elsewhere,
        ] {
            assert_eq!(show_as(to_show_as(one)), one);
        }
        for one in [Privacy::Normal, Privacy::Private, Privacy::Confidential] {
            assert_eq!(privacy(to_class(one)), one);
        }
        for one in [
            Answer::None,
            Answer::Accepted,
            Answer::Tentative,
            Answer::Declined,
        ] {
            assert_eq!(answer(to_answer(one)), one);
        }
        for kind in [
            AttendeeKind::Required,
            AttendeeKind::Optional,
            AttendeeKind::Resource,
        ] {
            let who = Invitee {
                address: "ben@example.com".parse().unwrap(),
                name: "Ben".to_owned(),
                kind,
            };
            let there = invited(&attendee(&who));
            assert_eq!(
                (there.kind, there.who.address.as_str()),
                (kind, "ben@example.com")
            );
        }
    }
}
