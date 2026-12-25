//! An invitation at Gmail, where the calendar judges the mail with its own copy of it (`docs/ARCHITECTURE.md` §9.8).
//!
//! What Google has of the meeting is compared with the mail as anywhere else, for what the card says. **What it does is less**: nothing of
//! the mail is written into the calendar, and the answer goes through Google only when Google has the time the card shows. A change that
//! Google doesn't have can be on its way there: Google is asked once more before the card says so. A meeting Google doesn't have is
//! answered by mail, and not put there.

use my_mail_ical::{Ignored, InMail, Known, Method, Unlike, Verdict};

use super::{ByMail, Found, Held, Judging, Offers, Reading};
use crate::reading::meeting::State;
use crate::reading::view::CalendarOffer;

/// The calendar has another time, or doesn't have what the mail is about.
const fn is_other_time(unlike: Unlike) -> bool {
    unlike.time || unlike.repetition || unlike.status || unlike.is_missing
}

impl ByMail {
    /// Whether the mail says something of the meeting that the calendar doesn't have, though it is not older: Google may be about to take
    /// it over. It takes time in proportion to the text.
    pub(in crate::reading) fn is_ahead_of(&self, reading: &Reading, known: &Known) -> bool {
        let InMail::One(message) = self.message() else {
            return false;
        };
        let is_news = Judging::new(self, reading, Held::There(known), &message)
            .and_then(|judging| judging.verdict())
            .is_some_and(|verdict| {
                matches!(
                    verdict,
                    Verdict::Update(_) | Verdict::Ignore(Ignored::Known)
                )
            });
        is_news
            && message.method != Method::Reply
            && message.unlike(&known.series, reading.zone()).is_any()
    }

    /// As [`judge_all`](Self::judge_all), against what Google has of the meeting. `is_invited`: it says that the user is, so that it takes an
    /// answer.
    pub(in crate::reading) fn judge_beside_google(
        &self,
        reading: &Reading,
        known: &Known,
        is_invited: bool,
    ) -> (Found, Offers) {
        let held = Held::There(known);
        let InMail::One(message) = self.message() else {
            return self.judge_all(reading, held);
        };
        if message.method == Method::Reply {
            // Google writes down what guests answer, and the mail says all of it.
            return (Found::Nothing, Offers::default());
        }
        let (found, offers) = self.judge_all(reading, held);
        let unlike = message.unlike(&known.series, reading.zone());
        let offers = Offers {
            is_by_itself: false,
            takes_answer: offers.takes_answer && is_invited && !is_other_time(unlike),
            // What was called off can be taken out of any calendar.
            offer: offers.offer.filter(|offer| *offer == CalendarOffer::Remove),
            guest: None,
            ..offers
        };
        if matches!(found, Found::Nothing)
            && message.method == Method::Cancel
            && let Some(judging) = Judging::new(self, reading, held, &message)
            && matches!(
                judging.verdict(),
                Some(Verdict::Ignore(Ignored::NotInCalendar))
            )
        {
            // Google took the day out already.
            return (Found::Card(judging.bare(State::NotInCalendar)), offers);
        }
        (found, offers)
    }
}
