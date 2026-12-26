//! What a mail about a meeting does to the user's calendar: what the card offers of it, and what is done without asking (DESIGN §3.1).
//! **Nothing is done here.** Whoever does it has the mail judged once more, against the file that is about to be replaced.
//!
//! - **By itself** only what a proven sender says about their own part of a meeting the calendar has. A new meeting never is: anybody can
//!   invite.
//! - **By a button** what nobody can tell for certain. What speaks against its sender has none.
//! - **From junk and from the bin** nothing, neither way.

use my_mail_ical::{
    Address, Answer as Said, FromAttendee, Ignored, Method, SentBy, Series, Update, Verdict,
};
use my_mail_model::{Mailbox as Person, Timestamp};
use my_mail_provider::sender_check::SenderCheck;
use my_mail_store::InvitationAnswer;
use serde::{Deserialize, Serialize};

use super::{ByMail, Held, InMail, Judging, person};
use crate::reading::meeting::{Answer, Meeting, State};
use crate::reading::view::{CalendarOffer, GuestAnswer, InvitationNote};

/// What a mail does to the calendar.
#[derive(Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools, reason = "each is a fact of its own")]
pub(in crate::reading) struct Offers {
    /// Nobody can say yet whether the meeting is there, so the buttons are held back.
    pub(in crate::reading) is_looking: bool,
    /// The mail can be written into the calendar without asking.
    pub(in crate::reading) is_by_itself: bool,
    /// The user's answer is written into the calendar, and the organiser hears it after that. Otherwise the answer is a mail alone.
    pub(in crate::reading) takes_answer: bool,
    /// What a button of its own does.
    pub(in crate::reading) offer: Option<CalendarOffer>,
    /// What the user answered holds for this too, as the time is the same: they aren't asked again.
    pub(in crate::reading) stays: Option<InvitationAnswer>,
    /// What a guest answered to the user's own meeting.
    pub(in crate::reading) guest: Option<GuestAnswer>,
    /// The organiser doesn't take the time the user proposed.
    pub(in crate::reading) is_proposal_declined: bool,
    /// What is to be remembered of it for the mails that come after it.
    pub(in crate::reading) learned: Option<Learned>,
}

/// What a mail of the organiser says that the event itself can't: anybody can write into an event.
#[derive(Clone, PartialEq, Eq)]
pub(in crate::reading) struct Learned {
    /// The meeting, for accounts without a calendar.
    pub(in crate::reading) series: String,
    /// Who may send for the organiser.
    pub(in crate::reading) delegates: Vec<Delegate>,
    /// The mail is the organiser's own.
    pub(in crate::reading) is_checked: bool,
    /// When it is over; `None` for a series.
    pub(in crate::reading) last_at: Option<Timestamp>,
}

/// `who` may send for `them`; its form in the store.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::reading) struct Delegate {
    pub(in crate::reading) who: String,
    pub(in crate::reading) them: String,
}

impl Delegate {
    pub(in crate::reading) fn of(one: &my_mail_ical::Delegate) -> Option<Self> {
        Some(Self {
            who: one.who.email()?,
            them: one.them.email()?,
        })
    }

    pub(in crate::reading) fn read(&self) -> my_mail_ical::Delegate {
        my_mail_ical::Delegate {
            who: Address::mailbox(&self.who),
            them: Address::mailbox(&self.them),
        }
    }
}

impl Offers {
    /// Nothing at all.
    pub(in crate::reading) const NONE: Self = Self {
        is_looking: false,
        is_by_itself: false,
        takes_answer: false,
        offer: None,
        stays: None,
        guest: None,
        is_proposal_declined: false,
        learned: None,
    };

    /// The same where the mail can't be written into a calendar: only what the calendar does with its own is left.
    pub(in crate::reading) fn without_writing(self) -> Self {
        Self {
            is_by_itself: false,
            takes_answer: false,
            offer: self.offer.filter(|offer| *offer == CalendarOffer::Remove),
            ..self
        }
    }
}

impl ByMail {
    /// The calendar text of the one message in the mail.
    pub(in crate::reading) fn text(&self) -> Option<&str> {
        let is_it = |part: &&(String, String)| {
            let one = std::iter::once((part.0.as_str(), part.1.as_bytes()));
            matches!(my_mail_ical::Message::of_mail(one), InMail::One(_))
        };
        self.parts.iter().find(is_it).map(|(_, text)| text.as_str())
    }

    /// Whether the message itself proves who sent it. A name that shows another address speaks against it ([`Judging::new`]).
    pub(in crate::reading) fn is_checked(&self) -> bool {
        self.sender == super::Sender::Checked
    }
}

/// Something speaks against the sender, or the mail is not theirs to send.
fn is_doubted(card: &Meeting) -> bool {
    let notes = card.from_mail.iter().flat_map(|mail| &mail.notes);
    let mut doubts = notes.filter(|note| {
        matches!(
            note,
            InvitationNote::SenderFailed { .. } | InvitationNote::FromSomebodyElse { .. }
        )
    });
    doubts.next().is_some()
}

fn answer_of(said: Said) -> Option<Answer> {
    match said {
        Said::Accepted => Some(Answer::Accepted),
        Said::Tentative => Some(Answer::Tentative),
        Said::Declined => Some(Answer::Declined),
        _ => None,
    }
}

/// So many days of a series can be answered in one mail without anybody being asked. Each is written into the calendar by itself.
const FEW: usize = 10;

impl Judging<'_> {
    /// What the mail does to the calendar. It takes the buttons for an answer off `card` where the calendar has something else first.
    pub(super) fn offers(&self, verdict: &Verdict, card: Option<&mut Meeting>) -> Offers {
        let mut offers = Offers::default();
        let is_doubted = card.as_deref().is_some_and(is_doubted);
        if self.reading.is_thrown_away || self.sender == SenderCheck::Failed || is_doubted {
            return offers;
        }
        let is_proven = self.sender == SenderCheck::Checked && verdict.is_trusted();
        match verdict {
            Verdict::Update(update) => {
                offers.is_by_itself = is_proven && self.is_there() && !update.is_new;
                offers.learned = self.learned(update, is_proven);
            }
            Verdict::Answered { answers, .. } => {
                offers.is_by_itself = is_proven && self.is_there() && answers.len() <= FEW;
            }
            Verdict::ProposalDeclined { .. } => offers.is_proposal_declined = is_proven,
            _ => {}
        }
        let Some(card) = card else {
            return offers;
        };
        match card.state {
            State::Guest => {
                offers.guest = self.guest_of(card);
                let is_written = offers.guest.as_ref().is_some_and(|guest| guest.is_on_list);
                offers.offer = (!is_written).then_some(CalendarOffer::GuestList);
            }
            State::Cancelled if self.is_there() => offers.offer = Some(CalendarOffer::Remove),
            State::Open => self.offer_open(verdict, card, &mut offers),
            _ => {}
        }
        let waits = matches!(card.state, State::Cancelled) || card.asks_answer;
        if matches!(self.held, Held::Unsure) && waits {
            offers.is_looking = true;
            (card.asks_answer, card.takes_proposals) = (false, false);
        }
        offers
    }

    /// Of a meeting that takes place.
    fn offer_open(&self, verdict: &Verdict, card: &mut Meeting, offers: &mut Offers) {
        if matches!(verdict, Verdict::Ignore(Ignored::NotTheOrganizer)) {
            // The calendar has another meeting under this number, and can't have both.
            return;
        }
        let has_no_organiser = self
            .event
            .organizer()
            .is_none_or(|one| one.address.email().is_none());
        match self.held {
            Held::There(known) => {
                let unlike = self.message.unlike(&known.series, &self.reading.zone);
                let is_other_time =
                    unlike.time || unlike.repetition || unlike.status || unlike.is_missing;
                let given = self.answer_in(&known.series);
                if unlike.is_any() && !is_other_time && given.is_some() {
                    offers.stays = given.map(InvitationAnswer::from);
                    (card.asks_answer, card.takes_proposals) = (false, false);
                }
                if card.asks_answer {
                    offers.takes_answer = true;
                } else if unlike.is_any() {
                    offers.offer = Some(CalendarOffer::Update);
                }
            }
            Held::NotThere => {
                offers.takes_answer = card.asks_answer;
                offers.offer = has_no_organiser.then_some(CalendarOffer::Add);
            }
            Held::NotAsked | Held::Unsure | Held::Remembered(_) => {}
        }
    }

    fn learned(&self, update: &Update, is_proven: bool) -> Option<Learned> {
        // Whoever passed an invitation on says nothing for its organiser.
        (update.sent_by != SentBy::SomebodyElse).then(|| Learned {
            series: update.series.to_calendar().to_text(),
            // Who may send in the organiser's name only the organiser can say, and nobody proved that this is he.
            delegates: if is_proven {
                update.delegates.iter().filter_map(Delegate::of).collect()
            } else {
                Vec::new()
            },
            is_checked: is_proven,
            last_at: self.last_at(&update.series),
        })
    }

    /// When a single meeting is over.
    fn last_at(&self, series: &Series) -> Option<Timestamp> {
        let event = series.master().filter(|_| !series.repeats())?;
        let end = series.zones().moment(&event.end()?, &self.reading.zone)?;
        Some(Timestamp::from_unix_millis(end.as_millisecond()))
    }

    /// The mail brings what a guest answers.
    pub(super) fn is_of_a_guest(&self) -> bool {
        self.message.method == Method::Reply
    }

    /// What a guest answered to the user's own meeting, unless it is written down without asking.
    pub(super) fn guests_answer(&self, answers: &[FromAttendee]) -> Option<Meeting> {
        let one = answers.first()?;
        let is_theirs = one.sent_by != SentBy::SomebodyElse;
        let is_known = !one.is_uninvited && one.claims.is_empty();
        if self.reading.is_thrown_away
            || !self.is_there()
            || (self.sender == SenderCheck::Checked
                && is_theirs
                && is_known
                && answers.len() <= FEW)
        {
            return None;
        }
        let mut card = self.bare(State::Guest);
        card.answer = Some(answer_of(one.who.answer)?);
        let who = || Some(person(&one.who.address, &one.who.name));
        if self.sender == SenderCheck::Failed {
            let note = InvitationNote::SenderFailed {
                person: who(),
                is_there: true,
            };
            super::add_note(&mut card, note);
        } else if !is_theirs {
            super::add_note(&mut card, self.not_theirs(who()));
        }
        Some(card)
    }

    /// The same once the user has added it to the guest list.
    pub(super) fn answer_that_is_written(&self) -> Option<Meeting> {
        if self.sender != SenderCheck::Unknown || self.reading.is_thrown_away || !self.is_there() {
            return None;
        }
        let (_, answer) = self.guest()?;
        self.is_on_list().then_some(())?;
        let mut card = self.bare(State::Guest);
        card.answer = Some(answer);
        Some(card)
    }

    /// Who answers by this mail, and what.
    fn guest(&self) -> Option<(Person, Answer)> {
        let people = self.event.attendees();
        let own = people.iter().find(|one| one.address.is_same(&self.from));
        let who = own.or_else(|| people.first())?;
        Some((person(&who.address, &who.name), answer_of(who.answer)?))
    }

    /// Whether the calendar has the answer beside the guest already.
    fn is_on_list(&self) -> bool {
        let there = self.held.known();
        let there = there.and_then(|known| self.about_in(&known.series));
        let people = there.map(|event| event.attendees()).unwrap_or_default();
        let mut own = people
            .iter()
            .filter(|one| one.address.is_same(&self.from))
            .map(|one| answer_of(one.answer));
        let given = self.guest().map(|(_, answer)| answer);
        given.is_some() && own.any(|there| there == given)
    }

    fn guest_of(&self, card: &Meeting) -> Option<GuestAnswer> {
        let (person, _) = self.guest()?;
        // The newest words of it: those of the message, or what stands beside their name.
        let people = self.event.attendees();
        let own = people.iter().find(|one| one.address.is_same(&self.from));
        let note = Some(self.event.comment()).filter(|note| !note.is_empty());
        let note = note.or_else(|| own.map(|one| one.comment.clone()));
        Some(GuestAnswer {
            person,
            answer: card.answer?.into(),
            note: note.unwrap_or_default(),
            is_on_list: self.is_on_list(),
        })
    }
}
