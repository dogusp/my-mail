//! Who hears of what is done with an event. One place decides it, so that nobody is told who wasn't meant to be, and nobody is
//! forgotten without the user having said so.

use my_mail_model::{EventRecord, EventWork, Invitations, Telling, TellingChoice};

/// What to write into a call, or what has to come before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tell {
    /// This.
    As(Telling),
    /// The user is asked "Who should tell the others?".
    Ask,
    /// The server has to be asked first whether it tells people itself.
    NotKnownYet,
}

/// Whether somebody else would have to hear of a change: of a new meeting those who are invited, of a change everybody who is
/// in it or comes to it. One's own reminder, category, privacy and "shows as" are nobody else's business.
///
/// `event` is what the change is about, as it is shown; `None` for a new event.
#[must_use]
pub fn hears_of(work: &EventWork, event: Option<&EventRecord>) -> bool {
    let has_people = event.is_some_and(EventRecord::has_people);
    let is_own = event.is_some_and(|event| event.is_own);
    let invites = |people: Option<&Vec<_>>| people.is_some_and(|people| !people.is_empty());
    match work {
        EventWork::Create { draft, .. } => invites(draft.says.people.as_ref()),
        EventWork::Change { wish, .. } => {
            !wish.is_own_part() && (has_people || invites(wish.people.as_ref()))
        }
        // The new series invites everybody again, whatever is different in it.
        EventWork::Cut { wish, .. } => has_people || invites(wish.people.as_ref()),
        // An answer is for whoever holds the meeting.
        EventWork::Answer { .. } => !is_own,
        // What a mail says its sender has told everybody.
        EventWork::Take { answer, .. } => answer.is_some(),
        // Somebody else's meeting that is only deleted leaves in silence; to say so, it is declined.
        EventWork::Delete { .. } | EventWork::End { .. } => has_people && is_own,
    }
}

/// What to say in a call, where the account's server tells people like this. `always` is what the user chose once for the
/// account with "Always do this".
#[must_use]
pub const fn telling(
    somebody_hears: bool,
    invitations: Invitations,
    always: Option<TellingChoice>,
) -> Tell {
    if !somebody_hears {
        return Tell::As(Telling::Nobody);
    }
    match (invitations, always) {
        (Invitations::Unknown, _) => Tell::NotKnownYet,
        // Chosen is whether people are told. It holds too when the server says by now who does it: then the provider's side
        // makes it `People` or `Nobody`, or asks before a server tells somebody it shouldn't.
        (_, Some(choice)) => Tell::As(Telling::Chosen(choice)),
        // Where the server certainly tells nobody, my-mail writes to them itself (`super::mails`): there is nothing to ask.
        (Invitations::ByServer | Invitations::ByMail, None) => Tell::As(Telling::People),
        (Invitations::Undecided, None) => Tell::Ask,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use my_mail_model::{
        Answer, AttendeeKind, Changeable, ClaimedAddress, Day, DisplayName, EventDraft, EventKind,
        EventSeen, EventTime, EventWish, Invited, Invitee, Mailbox, NewItemKey, Online, PlaceName,
        Privacy, Reminders, Reply, ShowAs, Subject, Timestamp,
    };

    use super::*;

    pub(in crate::calendar) fn meeting(people: &[&str], is_own: bool) -> EventRecord {
        let first = Day::EPOCH;
        EventRecord {
            id: "event-1".parse().unwrap(),
            version: None,
            uid: String::new(),
            kind: EventKind::Single,
            title: Subject::new(""),
            description: None,
            place: PlaceName::default(),
            time: EventTime::AllDay {
                first,
                until: first.plus(1),
            },
            moments: None,
            zone_is_guessed: false,
            organizer: None,
            is_own,
            people: people
                .iter()
                .map(|address| Invited {
                    who: Mailbox {
                        name: DisplayName::new(""),
                        address: ClaimedAddress::new(address),
                    },
                    kind: AttendeeKind::Required,
                    answer: Answer::None,
                    note: String::new(),
                    proposes: None,
                })
                .collect(),
            unread_people: 0,
            answer: None,
            wants_answer: false,
            takes_proposals: false,
            show_as: ShowAs::Busy,
            privacy: Privacy::Normal,
            categories: Vec::new(),
            reminders: Reminders::Usual,
            online: Online::No,
            has_files: false,
            is_cancelled: false,
            is_tentative: false,
            changeable: Changeable::All,
        }
    }

    fn seen() -> EventSeen {
        EventSeen {
            id: "event-1".parse().unwrap(),
            occurrence: None,
        }
    }

    fn change(wish: EventWish) -> EventWork {
        EventWork::Change {
            seen: seen(),
            wish: Box::new(wish),
            loses: Box::default(),
        }
    }

    fn ann() -> Vec<Invitee> {
        vec![Invitee {
            address: "ann@example.com".parse().unwrap(),
            name: String::new(),
            kind: AttendeeKind::Required,
        }]
    }

    fn inviting(people: Option<Vec<Invitee>>) -> EventWish {
        EventWish {
            people,
            ..EventWish::default()
        }
    }

    fn title() -> EventWish {
        EventWish {
            title: Some("New".to_owned()),
            ..EventWish::default()
        }
    }

    fn reminder() -> EventWish {
        EventWish {
            reminder: Some(Some(10)),
            ..EventWish::default()
        }
    }

    #[test]
    fn only_those_in_a_meeting_hear_of_it() {
        let (alone, own) = (meeting(&[], true), meeting(&["ann@example.com"], true));
        let theirs = meeting(&["ann@example.com"], false);
        let key = NewItemKey::random(Timestamp::from_unix_millis(0));
        let create = |people| EventWork::Create {
            key,
            draft: Box::new(EventDraft {
                time: alone.time.clone(),
                says: inviting(people),
            }),
        };
        let cut = |wish| EventWork::Cut {
            seen: seen(),
            wish: Box::new(wish),
            key,
        };
        let delete = EventWork::Delete {
            seen: seen(),
            note: String::new(),
        };
        let answer = EventWork::Answer {
            seen: seen(),
            reply: Reply::new(Answer::Accepted),
        };
        let end = EventWork::End { seen: seen() };
        let taken = |answer| EventWork::Take {
            seen: None,
            key,
            came: Box::new(my_mail_model::CameByMail {
                text: String::new(),
                delegates: Vec::new(),
            }),
            from: "ann@example.com".parse().unwrap(),
            is_checked: false,
            by: my_mail_model::TakenBy::User,
            answer,
            shown: None,
        };
        for (work, event, hears) in [
            (create(None), None, false),
            (create(Some(Vec::new())), None, false),
            (create(Some(ann())), None, true),
            (change(title()), Some(&alone), false),
            (change(title()), Some(&own), true),
            (change(reminder()), Some(&own), false),
            (change(reminder()), Some(&theirs), false),
            (change(inviting(Some(ann()))), Some(&alone), true),
            // Who is uninvited hears of it too.
            (change(inviting(Some(Vec::new()))), Some(&own), true),
            (cut(reminder()), Some(&own), true),
            (cut(title()), Some(&alone), false),
            (cut(inviting(Some(ann()))), Some(&alone), true),
            (delete.clone(), Some(&own), true),
            (delete.clone(), Some(&alone), false),
            (delete, Some(&theirs), false),
            (end.clone(), Some(&own), true),
            (end, Some(&alone), false),
            (answer.clone(), Some(&theirs), true),
            (answer, Some(&own), false),
            // From a mail: only what the user answers with it is for anybody's ears.
            (taken(Some(Reply::new(Answer::Accepted))), None, true),
            (
                taken(Some(Reply::new(Answer::Declined))),
                Some(&theirs),
                true,
            ),
            (taken(None), Some(&theirs), false),
            (taken(None), None, false),
        ] {
            assert_eq!(hears_of(&work, event), hears, "{work:?}");
        }
    }

    #[test]
    fn who_tells_is_never_guessed() {
        let mail = Some(TellingChoice::ByMail);
        for (hears, invitations, always, tell) in [
            (false, Invitations::Unknown, None, Tell::As(Telling::Nobody)),
            (
                false,
                Invitations::ByServer,
                mail,
                Tell::As(Telling::Nobody),
            ),
            (true, Invitations::ByServer, None, Tell::As(Telling::People)),
            (true, Invitations::ByMail, None, Tell::As(Telling::People)),
            (
                true,
                Invitations::ByMail,
                Some(TellingChoice::Nobody),
                Tell::As(Telling::Chosen(TellingChoice::Nobody)),
            ),
            // What was chosen while the server said nothing still holds when it does: "nobody" stays nobody.
            (
                true,
                Invitations::ByServer,
                Some(TellingChoice::Nobody),
                Tell::As(Telling::Chosen(TellingChoice::Nobody)),
            ),
            (true, Invitations::Unknown, mail, Tell::NotKnownYet),
            (true, Invitations::Undecided, None, Tell::Ask),
            (
                true,
                Invitations::Undecided,
                mail,
                Tell::As(Telling::Chosen(TellingChoice::ByMail)),
            ),
        ] {
            assert_eq!(telling(hears, invitations, always), tell);
        }
    }
}
