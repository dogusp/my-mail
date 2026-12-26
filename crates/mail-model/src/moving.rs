//! An event that goes to another calendar, and what the user's own calendars are changed to.
//!
//! Within an account a server may be able to move an event: then it stays what it is. Everywhere else it is **made there
//! first and deleted here afterwards**, so whatever goes wrong, it is there twice for a while and never missing. What the
//! other server cannot take is known before ([`MoveLosses`]) and the user agrees to it.
//!
//! Both calls are stored before their first request, like an [`EventCall`](crate::EventCall), and **the same value handed in
//! again is the same call**.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    AccountId, CalendarRecord, CutLosses, EventField, EventNews, Kept, NewItemKey, OccurrenceKey,
    RemoteId, Rgb, Telling, TellingChoice, Timestamp, Told,
};

/// An event or a whole series that is to go to another calendar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MoveCall {
    /// The calendar it is in.
    pub from: RemoteId,
    /// The event, or the series. One occurrence alone cannot be moved.
    pub event: RemoteId,
    /// The other account; `None` within the same one.
    pub account: Option<AccountId>,
    /// The calendar it goes to.
    pub to: RemoteId,
    /// What it is made under there.
    pub key: NewItemKey,
    /// Whether people hear of it. When it is made anew there, they are invited to the new one and hear that the old one is
    /// called off, each once.
    pub telling: Telling,
    /// Whether they hear that the old one is called off, where another account's server says that and something else holds for it. `None`: as
    /// `telling` says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub called_off: Option<Telling>,
    /// When the user asked for it.
    pub at: Timestamp,
}

impl MoveCall {
    /// Whether people hear that the event is gone from where it was.
    #[must_use]
    pub fn telling_here(&self) -> Telling {
        self.called_off.unwrap_or(self.telling)
    }

    /// Whether anybody hears of anything.
    #[must_use]
    pub fn tells_people(&self) -> bool {
        self.telling.is_wanted() || self.telling_here().is_wanted()
    }

    /// The same call with what the user says now to "Who should tell the others?". "Nobody" is about the whole move: no mail goes from
    /// either calendar, but where something else always holds for its account. Otherwise what was chosen for one of the two before was not
    /// asked about, and stays. An account that is silent for good but for its server stays that too.
    ///
    /// `is_always` says for the calendar it goes to, and for the one it is in, whether "Always do this" was said of its account.
    #[must_use]
    pub fn told_by(&self, choice: TellingChoice, is_always: [bool; 2]) -> Self {
        let is_chosen = |telling| matches!(telling, Telling::Chosen(_));
        // One that is left to its server is no question, so it does not count.
        let is_settled = |telling| is_chosen(telling) || telling == Telling::ByServerOnly;
        let is_new = is_settled(self.telling) && is_settled(self.telling_here());
        let said = |telling, is_always| {
            let stays = match choice {
                TellingChoice::Nobody => is_always,
                TellingChoice::ByMail => !is_new,
            };
            if telling == Telling::ByServerOnly || (is_chosen(telling) && stays) {
                telling
            } else {
                Telling::Chosen(choice)
            }
        };
        let [stays_there, always_here] = is_always;
        let there = said(self.telling, stays_there);
        let here = said(self.telling_here(), always_here);
        Self {
            telling: there,
            called_off: (here != there).then_some(here),
            ..self.clone()
        }
    }
}

/// What does not come along. With nothing in it nothing is asked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MoveLosses {
    /// What is lost as when a series is cut: answers, the way to join, files, and of a series with people in it every
    /// occurrence that differs.
    pub event: CutLosses,
    /// What the other calendar has no word for, or says in another way.
    pub fields: Vec<EventField>,
}

impl MoveLosses {
    /// Whether nothing is lost.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.event.is_empty() && self.fields.is_empty()
    }
}

/// How many people get mails when a meeting is made anew and they are told. Rooms are not counted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MoveMails {
    /// So many get two: an invitation to the new one, and the cancellation of this one.
    pub two: usize,
    /// So many get the cancellation alone: they were invited to single occurrences only, which do not come along.
    pub only_cancelled: usize,
}

/// A move that can be made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovePlan {
    /// It is made anew there and deleted here. Where people are in it, they hear of both.
    pub is_made_anew: bool,
    /// Who hears of that. Nobody where the server moves it by itself.
    pub mails: MoveMails,
    /// What is lost.
    pub losses: MoveLosses,
    /// What is stored with the [`MoveCall`] as its kept text, in place of the event's: the event as it is, and what the user
    /// agreed to.
    pub kept: Kept,
}

impl MovePlan {
    /// Whether the user has to be asked first: people get mails, or something is lost.
    #[must_use]
    pub fn has_to_be_asked(&self) -> bool {
        self.mails != MoveMails::default() || !self.losses.is_empty()
    }
}

/// How a move begins.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveStart {
    /// It can be made.
    Ready(Box<MovePlan>),
    /// Somebody changed the event since the user saw it. This is what it is now.
    ChangedElsewhere(Vec<EventNews>),
    /// It is not there any more.
    Gone,
}

/// An event in its new calendar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moved {
    /// What it comes to in the calendar it was in.
    pub here: Vec<EventNews>,
    /// And in the one it is in now. Both are stored in one transaction.
    pub there: Vec<EventNews>,
    /// Who heard that the old one is called off.
    pub told_here: Told,
    /// Who heard of the new one, or that it was moved.
    pub told_there: Told,
    /// The server made of it what was wished, but for what the user agreed to.
    pub is_as_wished: bool,
}

/// How a move ended. When nobody knows how it ended, that is an error and not one of these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MoveOutcome {
    /// One stage of it is over and the next begins: until that has its outcome too, the event can be there twice. This text is
    /// stored in place of the one that went with the call, and is on the disk **before the same call is made again**, as one
    /// that was never made: what is found out about a try that broke off holds for one stage alone.
    GoesOn(Kept),
    /// It is there, and not here any more. When somebody deleted it here before all of it was there, what was made stays, as the last
    /// there is; [`Moved::is_as_wished`] says whether something is missing in it.
    Done(Box<Moved>),
    /// It is here as before: somebody changed it since the user agreed, and this is what it is now. Nothing of it is there.
    ChangedElsewhere(Vec<EventNews>),
    /// It is in both: somebody changed what was made there before the move was over, so neither is deleted. This is what it is here. The same
    /// call, made again, says so once more and writes nothing, until one of the two is gone.
    BothStay(Vec<EventNews>),
    /// It is in neither: somebody deleted it.
    Gone,
    /// It is here as before, and nothing of it is there: these occurrences were called off, and the other server would not
    /// leave them out.
    WouldComeBack(Vec<OccurrenceKey>),
}

/// One change to the user's own calendars. Hiding one is none: that is only said on this computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarCall {
    /// What is to be done.
    pub work: CalendarWork,
    /// When the user asked for it.
    pub at: Timestamp,
}

/// What is to be done with a calendar. `Debug` shows no name.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CalendarWork {
    /// Make one ([`CalendarAbilities::new_calendars`](crate::CalendarAbilities::new_calendars)).
    Create {
        /// What it is made under.
        key: NewItemKey,
        /// Its name.
        name: String,
        /// Its colour.
        #[serde(with = "crate::stored::colour")]
        colour: Option<Rgb>,
        /// **Every** calendar the account has when the call is stored. Two providers take no name of ours for a new one: it
        /// is found again by not being one of these.
        known: Vec<RemoteId>,
    },
    /// Give one another name ([`CalendarRights::rename`](crate::CalendarRights::rename)) or colour
    /// ([`CalendarRecord::keeps_colour`]). What is `None` stays.
    Change {
        /// Which one.
        calendar: RemoteId,
        /// Its name.
        name: Option<String>,
        /// Its colour.
        #[serde(with = "crate::stored::colour")]
        colour: Option<Rgb>,
    },
    /// Delete one with everything in it ([`CalendarRights::remove`](crate::CalendarRights::remove)). Nothing brings it back.
    /// Whoever makes the call says first that there are events in it, and how many: no provider does.
    Delete {
        /// Which one.
        calendar: RemoteId,
    },
}

impl fmt::Debug for CalendarWork {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Create { colour, .. } => write!(formatter, "Create({colour:?})"),
            Self::Change { name, colour, .. } => {
                write!(formatter, "Change(name: {}, {colour:?})", name.is_some())
            }
            Self::Delete { .. } => formatter.write_str("Delete"),
        }
    }
}

/// How a change to a calendar ended. When nobody knows how it ended, that is an error and not one of these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CalendarOutcome {
    /// It is made or changed, and this is what it is now.
    Saved {
        /// The calendar.
        calendar: Box<CalendarRecord>,
        /// The server made of it what was wished. Without it a colour is one near to it, or stays on this computer.
        is_as_wished: bool,
    },
    /// It was deleted, or is not there any more.
    Gone,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CutPart, LostChange, StoredError};

    fn id(text: &str) -> RemoteId {
        text.parse().unwrap()
    }

    fn at(ms: i64) -> Timestamp {
        Timestamp::from_unix_millis(ms)
    }

    fn moving() -> MoveCall {
        MoveCall {
            from: id("c-main"),
            event: id("FAKE-1"),
            account: None,
            to: id("c-club"),
            key: NewItemKey::from_stored("00000000000000000000000000000007", at(7)).unwrap(),
            telling: Telling::People,
            called_off: None,
            at: at(11),
        }
    }

    #[test]
    fn calls_come_back_as_they_were() {
        let other = MoveCall {
            account: Some(AccountId::random()),
            telling: Telling::Nobody,
            called_off: Some(Telling::Chosen(TellingChoice::ByMail)),
            ..moving()
        };
        for call in [moving(), other] {
            assert_eq!(MoveCall::from_stored(&call.to_stored().unwrap()), Ok(call));
        }
        for work in [
            CalendarWork::Create {
                key: moving().key,
                name: "Club".to_owned(),
                colour: Some(Rgb([1, 2, 255])),
                known: vec![id("c-main")],
            },
            CalendarWork::Change {
                calendar: id("c-club"),
                name: None,
                colour: None,
            },
            CalendarWork::Delete {
                calendar: id("c-club"),
            },
        ] {
            let call = CalendarCall { work, at: at(11) };
            assert_eq!(
                CalendarCall::from_stored(&call.to_stored().unwrap()),
                Ok(call)
            );
        }
        let text = moving().to_stored().unwrap();
        assert_eq!(
            CalendarCall::from_stored(&text),
            Err(StoredError::Unreadable)
        );
    }

    /// As with every stored form, this text may only change together with its number.
    #[test]
    fn the_words_on_disk_stay() {
        assert_eq!(
            moving().to_stored().unwrap(),
            r#"{"form":1,"what":"move call","value":{"from":"c-main","event":"FAKE-1","account":null,"to":"c-club","key":["00000000000000000000000000000007",7],"telling":"people","at":11}}"#
        );
        let work = CalendarWork::Change {
            calendar: id("c-club"),
            name: Some("Club".to_owned()),
            colour: Some(Rgb([1, 2, 255])),
        };
        let call = CalendarCall { work, at: at(11) };
        assert_eq!(
            call.to_stored().unwrap(),
            r#"{"form":1,"what":"calendar call","value":{"work":{"change":{"calendar":"c-club","name":"Club","colour":[1,2,255]}},"at":11}}"#
        );
    }

    #[test]
    fn each_of_two_mails_has_an_answer_of_its_own() {
        use Telling::{Chosen, Nobody, People};
        use TellingChoice::ByMail;
        let silent = Chosen(TellingChoice::Nobody);
        let call = |telling, called_off| MoveCall {
            telling,
            called_off,
            ..moving()
        };
        assert_eq!(call(People, None).telling_here(), People);
        assert_eq!(call(People, Some(Nobody)).telling_here(), Nobody);
        for (told, call) in [
            (true, call(People, Some(silent))),
            (true, call(silent, Some(People))),
            (true, call(People, None)),
            (false, call(silent, None)),
            (false, call(Nobody, Some(silent))),
        ] {
            assert_eq!(call.tells_people(), told, "{call:?}");
        }
        // The answer is for what nobody had chosen yet.
        for (before, after) in [
            (call(People, None), call(Chosen(ByMail), None)),
            (
                call(People, Some(silent)),
                call(Chosen(ByMail), Some(silent)),
            ),
            (
                call(silent, Some(People)),
                call(silent, Some(Chosen(ByMail))),
            ),
            (call(People, Some(Nobody)), call(Chosen(ByMail), None)),
            // Asked again, it is said anew.
            (call(silent, None), call(Chosen(ByMail), None)),
        ] {
            assert_eq!(before.told_by(ByMail, [false; 2]), after);
            assert_eq!(before.told_by(ByMail, [true; 2]), after);
        }
        // What is only for a server that can't keep quiet is no answer to who tells people elsewhere, whatever is said now.
        for choice in [ByMail, TellingChoice::Nobody] {
            for before in [
                call(People, Some(Telling::ByServerOnly)),
                call(silent, Some(Telling::ByServerOnly)),
            ] {
                let after = before.told_by(choice, [false, true]);
                let told = [after.telling, after.telling_here()];
                assert_eq!(told, [Chosen(choice), Telling::ByServerOnly]);
            }
            let after = call(Telling::ByServerOnly, Some(People)).told_by(choice, [true, false]);
            let told = [after.telling, after.telling_here()];
            assert_eq!(told, [Telling::ByServerOnly, Chosen(choice)]);
        }
        // "Nobody" is about the whole move, but for what always holds of one of the two accounts.
        let by_mail = Chosen(ByMail);
        for (before, is_always, there, here) in [
            (call(People, None), [false; 2], silent, silent),
            (call(People, Some(by_mail)), [false; 2], silent, silent),
            (call(by_mail, Some(People)), [false; 2], silent, silent),
            (call(People, Some(by_mail)), [false, true], silent, by_mail),
            (call(by_mail, Some(People)), [true, false], by_mail, silent),
            // Nothing was chosen here yet, whatever holds: it is what was asked about.
            (call(People, Some(by_mail)), [true, false], silent, silent),
        ] {
            let after = before.told_by(TellingChoice::Nobody, is_always);
            assert_eq!([after.telling, after.telling_here()], [there, here]);
        }
    }

    #[test]
    fn a_calendars_name_is_in_no_log() {
        let work = CalendarWork::Change {
            calendar: id("ann@example.com"),
            name: Some("Jonas and Ann".to_owned()),
            colour: None,
        };
        let shown = format!("{:?}", CalendarCall { work, at: at(1) });
        assert!(
            !shown.contains("Jonas") && !shown.contains("ann@"),
            "{shown}"
        );
    }

    #[test]
    fn mails_or_losses_have_to_be_asked_about() {
        let mut plan = MovePlan {
            is_made_anew: true,
            mails: MoveMails::default(),
            losses: MoveLosses::default(),
            kept: Kept::new(String::new()),
        };
        assert!(!plan.has_to_be_asked());
        plan.losses.fields.push(EventField::Categories);
        assert!(plan.has_to_be_asked());
        plan.losses = MoveLosses::default();
        for (two, only_cancelled) in [(1, 0), (0, 1)] {
            plan.mails = MoveMails {
                two,
                only_cancelled,
            };
            assert!(plan.has_to_be_asked());
        }
    }

    #[test]
    fn nothing_is_lost_when_nothing_is_named() {
        assert!(MoveLosses::default().is_empty());
        let field = MoveLosses {
            fields: vec![EventField::Categories],
            ..MoveLosses::default()
        };
        assert!(!field.is_empty());
        let mut event = MoveLosses::default();
        event.event.changed.push(LostChange {
            key: "20270316".parse().unwrap(),
            parts: vec![CutPart::Title],
            invited: Vec::new(),
            answers: 0,
            other: Vec::new(),
        });
        assert!(!event.is_empty());
    }
}
