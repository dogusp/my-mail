//! When people are busy.
//!
//! **What nobody knows is not free.** Who is outside the organisation, shares nothing or does not exist has no times at all,
//! which is something else than having none that are busy.

use my_mail_gmail::AccessTokens as GoogleTokens;
use my_mail_graph::AccessTokens as GraphTokens;
use my_mail_model::{EmailAddress, ShowAs, Timestamp, address_key};

use super::error::{CalendarError, Refusal};
use super::{Calendars, Span};

/// How much is asked for at once: Microsoft takes less than 62 days, Google about three months.
const PIECE: i64 = 60 * 86_400_000;
/// The longest time that is asked for (a calendar of blocks is read a good year back and ahead), and the most people.
const MAX_SPAN: i64 = 1_100 * 86_400_000;
const MAX_PEOPLE: usize = 200;

/// Some time somebody is not free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusyTime {
    /// From here on.
    pub from: Timestamp,
    /// Up to here.
    pub until: Timestamp,
    /// How. [`ShowAs::Busy`] where the server says no more; never [`ShowAs::Free`].
    pub show_as: ShowAs,
}

/// What is known of somebody's time. `Debug` does not show whose it is.
#[derive(Clone, PartialEq, Eq)]
pub struct PersonsTime {
    /// Whose.
    pub who: EmailAddress,
    /// When they are not free, by the start, within the span asked for; they can overlap. `None`: it is not known.
    pub busy: Option<Vec<BusyTime>>,
}

impl std::fmt::Debug for PersonsTime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PersonsTime")
            .field("busy", &self.busy.as_ref().map(Vec::len))
            .finish_non_exhaustive()
    }
}

/// Servers do not tell apart how an address is written.
fn is_same(one: &EmailAddress, other: &EmailAddress) -> bool {
    address_key(one.as_str()) == address_key(other.as_str())
}

/// `span` in pieces a server takes.
pub(super) fn pieces(span: Span) -> Result<Vec<Span>, Refusal> {
    let (first, last) = (span.from.unix_millis(), span.until.unix_millis());
    if last <= first {
        return Err(Refusal::Invalid("a time that ends before it begins"));
    }
    if last.saturating_sub(first) > MAX_SPAN {
        return Err(Refusal::Invalid("busy times of more than three years"));
    }
    let mut pieces = Vec::new();
    let mut from = first;
    while from < last {
        let until = last.min(from.saturating_add(PIECE));
        pieces.push(Span {
            from: Timestamp::from_unix_millis(from),
            until: Timestamp::from_unix_millis(until),
        });
        from = until;
    }
    Ok(pieces)
}

/// What the pieces say together: within `span`, by the start, the same once, and what the end of a piece cut in two whole.
pub(super) fn joined(mut all: Vec<BusyTime>, span: Span, pieces: &[Span]) -> Vec<BusyTime> {
    for time in &mut all {
        time.from = time.from.max(span.from);
        time.until = time.until.min(span.until);
    }
    all.retain(|time| time.from < time.until && time.show_as != ShowAs::Free);
    all.sort_by_key(|time| (time.from, time.until));
    let mut joined: Vec<BusyTime> = Vec::with_capacity(all.len());
    for time in all {
        if joined.contains(&time) {
            continue;
        }
        let is_cut = pieces.iter().any(|piece| piece.from == time.from);
        let before = joined
            .iter_mut()
            .find(|one| is_cut && one.until == time.from && one.show_as == time.show_as);
        match before {
            Some(before) => before.until = time.until,
            None => joined.push(time),
        }
    }
    joined
}

impl<M: GraphTokens, G: GoogleTokens> Calendars<M, G> {
    /// When `people` are busy, one answer for each in their order. Nobody hears that they were looked at. Where the account
    /// cannot ask ([`CalendarAbilities::free_busy`](my_mail_model::CalendarAbilities::free_busy)) nothing is known of anybody.
    ///
    /// # Errors
    ///
    /// Any [`CalendarError`]: nothing is known then, of nobody.
    pub async fn busy(
        &self,
        people: &[EmailAddress],
        span: Span,
    ) -> Result<Vec<PersonsTime>, CalendarError> {
        if people.len() > MAX_PEOPLE {
            return Err(Refusal::Invalid("the times of more than 200 people").into());
        }
        let pieces = pieces(span)?;
        let mut wanted: Vec<EmailAddress> = Vec::new();
        for who in people {
            if !wanted.iter().any(|known| is_same(known, who)) {
                wanted.push(who.clone());
            }
        }
        let mut found: Vec<Option<Vec<BusyTime>>> = vec![Some(Vec::new()); wanted.len()];
        if !wanted.is_empty() {
            for piece in &pieces {
                let answers = match self {
                    Self::Microsoft(client) => client.busy(&wanted, *piece).await?,
                    Self::Google(client) => client.busy(&wanted, *piece).await?,
                    Self::Dav(client) => client.busy(&wanted, *piece).await?,
                };
                let mut answers = answers.into_iter();
                for one in &mut found {
                    // One piece that is not known leaves the whole of it open.
                    *one = one
                        .take()
                        .zip(answers.next().flatten())
                        .map(|(mut before, more)| {
                            before.extend(more);
                            before
                        });
                }
            }
        }
        let found: Vec<_> = found
            .into_iter()
            .map(|one| one.map(|times| joined(times, span, &pieces)))
            .collect();
        Ok(people
            .iter()
            .map(|who| {
                let at = wanted.iter().position(|known| is_same(known, who));
                PersonsTime {
                    who: who.clone(),
                    busy: at.and_then(|at| found.get(at).cloned().flatten()),
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    const DAY: i64 = 86_400_000;

    fn span(from: i64, until: i64) -> Span {
        Span {
            from: Timestamp::from_unix_millis(from),
            until: Timestamp::from_unix_millis(until),
        }
    }

    fn time(from: i64, until: i64, show_as: ShowAs) -> BusyTime {
        let Span { from, until } = span(from, until);
        BusyTime {
            from,
            until,
            show_as,
        }
    }

    #[test]
    fn a_long_time_is_asked_for_in_pieces_without_a_gap() {
        assert_eq!(pieces(span(5, 6)).unwrap(), [span(5, 6)]);
        assert_eq!(pieces(span(0, 60 * DAY)).unwrap().len(), 1);
        let all = pieces(span(7, 130 * DAY)).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!((all[0].from, all[2].until), {
            let whole = span(7, 130 * DAY);
            (whole.from, whole.until)
        });
        assert!(all.windows(2).all(|two| two[0].until == two[1].from));
        for bad in [
            span(6, 6),
            span(6, 5),
            span(0, 1_101 * DAY),
            span(i64::MIN, i64::MAX),
        ] {
            assert!(pieces(bad).is_err());
        }
    }

    #[test]
    fn a_person_is_the_same_however_the_address_is_written() {
        let same = |one: &str, other: &str| is_same(&one.parse().unwrap(), &other.parse().unwrap());
        assert!(same("Ann@Example.com", "ann@example.com"));
        assert!(same(
            "ann@m\u{fc}nchen.example",
            "ANN@xn--mnchen-3ya.example"
        ));
        assert!(!same("ann@munchen.example", "ann@m\u{fc}nchen.example"));
        assert!(!same("kim@example.com", "\u{212a}im@example.com"));
    }

    #[test]
    fn what_the_pieces_say_becomes_one() {
        use ShowAs::{Away, Busy, Free, Tentative};
        let whole = span(10, 100);
        let both = [span(10, 50), span(50, 100)];
        let all = vec![
            // Said by both pieces.
            time(45, 55, Busy),
            time(45, 55, Busy),
            // Cut by the server where a piece ends.
            time(30, 50, Away),
            time(50, 70, Away),
            // One after the other, and nothing was cut.
            time(12, 20, Busy),
            time(20, 25, Busy),
            // Cut, but these are two: one is not certain.
            time(48, 50, Tentative),
            time(50, 60, Busy),
            // Sticks out, is outside, is free, has no length.
            time(0, 11, Busy),
            time(99, 200, Busy),
            time(100, 120, Busy),
            time(13, 14, Free),
            time(15, 15, Busy),
        ];
        assert_eq!(
            joined(all, whole, &both),
            [
                time(10, 11, Busy),
                time(12, 20, Busy),
                time(20, 25, Busy),
                time(30, 70, Away),
                time(45, 55, Busy),
                time(48, 50, Tentative),
                time(50, 60, Busy),
                time(99, 100, Busy),
            ]
        );
    }

    #[test]
    fn nobody_is_named_in_a_log() {
        let one = PersonsTime {
            who: "ben@example.com".parse().unwrap(),
            busy: Some(vec![time(1, 2, ShowAs::Busy)]),
        };
        assert_eq!(format!("{one:?}"), "PersonsTime { busy: Some(1), .. }");
    }
}
