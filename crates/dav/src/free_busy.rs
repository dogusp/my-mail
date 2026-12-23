//! When others are free (RFC 6638 5). Nobody is told that they were looked at, and nothing is written.

use my_mail_ical::{Address, Calendar, FreeBusy, Organizer, free_busy, free_busy_request};

use crate::answer::problem;
use crate::client::Dav;
use crate::error::{BadAnswer, DavError, Result};
use crate::homes::Homes;
use crate::http::Call;
use crate::xml::{self, Element, Space};

/// The most people of one question.
const MAX_PEOPLE: usize = 100;

/// What is known of one person's time.
#[derive(Debug, Clone)]
pub struct Availability {
    /// Who.
    pub who: Address,
    /// Their busy times, or `None` when the server knows nothing of them. That is not "free".
    pub times: Option<FreeBusy>,
}

impl Dav {
    /// Asks when `people` are busy between `from` and `until`. The answer has everybody, in the order of the question.
    /// `uid` is unlike any other (a random UUID).
    ///
    /// # Errors
    /// [`DavError::Unsupported`] when the server can't be asked, or for more than a hundred people.
    pub async fn free_busy(
        &self,
        homes: &Homes,
        people: &[Address],
        (from, until): (jiff::Timestamp, jiff::Timestamp),
        uid: &str,
        now: jiff::Timestamp,
    ) -> Result<Vec<Availability>> {
        let (Some(outbox), Some(me)) = (
            &homes.outbox,
            homes
                .addresses
                .iter()
                .find(|address| address.email().is_some())
                .or(homes.addresses.first()),
        ) else {
            return Err(DavError::Unsupported);
        };
        if people.len() > MAX_PEOPLE {
            return Err(DavError::Unsupported);
        }
        if people.is_empty() {
            return Ok(Vec::new());
        }
        let organizer = Organizer::new(me.clone(), "");
        let question = free_busy_request(uid, &organizer, people, from, until, now);
        let mut call = Call::new("POST", outbox.url())
            .header("originator", me.as_str())
            .body(question.to_text(), "text/calendar; charset=utf-8");
        for person in people {
            // Older servers read the people here.
            if let Ok(person) = person.as_str().parse() {
                call.headers.append("recipient", person);
            }
        }
        let answer = self.ask(call).await?;
        if !answer.is_success() {
            return Err(problem(&answer));
        }
        let people = people.to_vec();
        tokio::task::spawn_blocking(move || read(&answer.body, people))
            .await
            .map_err(|_| DavError::from(BadAnswer::Malformed))?
    }
}

pub(crate) fn read(body: &[u8], people: Vec<Address>) -> Result<Vec<Availability>> {
    let text = String::from_utf8_lossy(body);
    let mut found: Vec<(Address, Option<FreeBusy>)> = Vec::new();
    let root = xml::read(&text, |child| {
        if child.is(Space::CalDav, "response") && found.len() < MAX_PEOPLE {
            found.extend(one(&child));
        }
    })?;
    if !root.is(Space::CalDav, "schedule-response") {
        return Err(BadAnswer::SomethingElse.into());
    }
    Ok(people
        .into_iter()
        .map(|who| {
            let times = found
                .iter_mut()
                .find(|(address, times)| times.is_some() && address.is_same(&who))
                .and_then(|(_, times)| times.take());
            Availability { who, times }
        })
        .collect())
}

fn one(response: &Element) -> Option<(Address, Option<FreeBusy>)> {
    let recipient = response.child(Space::CalDav, "recipient")?;
    let who = recipient.href().unwrap_or_else(|| recipient.words());
    let who = Address::parse(who)?;
    // `2.0;Success`. Anything else has no times, whatever stands beside it.
    let is_known = response
        .child(Space::CalDav, "request-status")
        .is_some_and(|status| status.words().starts_with('2'));
    let times = response
        .child(Space::CalDav, "calendar-data")
        .filter(|_| is_known)
        .and_then(|data| Calendar::read(data.text.as_bytes()).ok())
        .and_then(|calendar| free_busy(&calendar).into_iter().next());
    Some((who, times))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn times(status: &str, data: &str) -> String {
        format!(
            "<C:response><C:recipient><D:href>mailto:ben@example.com</D:href></C:recipient>\
             <C:request-status>{status}</C:request-status>{data}</C:response>"
        )
    }

    const DATA: &str = "<C:calendar-data>BEGIN:VCALENDAR\nBEGIN:VFREEBUSY\nATTENDEE:mailto:ben@example.com\n\
        DTSTART:20261215T000000Z\nDTEND:20261216T000000Z\nFREEBUSY:20261215T090000Z/PT1H\nEND:VFREEBUSY\n\
        END:VCALENDAR\n</C:calendar-data>";

    fn ask(inside: &str) -> Result<Vec<Availability>> {
        let body = xml::document("C:schedule-response", inside);
        read(
            body.as_bytes(),
            vec![
                Address::mailbox("cem@example.com"),
                Address::mailbox("Ben@example.com"),
            ],
        )
    }

    #[test]
    fn not_known_is_not_free() {
        let known = |inside: &str| -> Vec<bool> {
            ask(inside)
                .unwrap()
                .iter()
                .map(|one| one.times.is_some())
                .collect()
        };
        assert_eq!(known(&times("2.0;Success", DATA)), [false, true]);
        assert_eq!(
            known(&times("3.7;Invalid calendar user", "")),
            [false, false]
        );
        assert_eq!(
            known(&times("3.7;Invalid calendar user", DATA)),
            [false, false]
        );
        assert_eq!(known(&times("2.0;Success", "")), [false, false]);
        assert_eq!(
            known(&times("2.0", "<C:calendar-data>x</C:calendar-data>")),
            [false, false]
        );
        assert_eq!(known(""), [false, false]);
    }

    #[test]
    fn another_answer_is_an_error() {
        assert!(read(b"<html/>", Vec::new()).is_err());
        assert!(read(b"", Vec::new()).is_err());
    }
}
