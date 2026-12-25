//! Which link of a meeting is the one to join it with.
//!
//! An invitation comes from anybody, and "Join" is pressed in a hurry, without looking where it
//! leads. So it is offered only for an address of a meeting service that is known here
//! ([`MeetingService`]): `https`, no user name in it, no port of its own, the service's host
//! exactly or under its domain, and a path its meetings have. Anything else is no join link; it stays an ordinary link of the
//! invitation's mail, which the reading pane shows with its address. The links are looked for where
//! invitations carry them, in this order: the online meeting Exchange knows, the place, the first
//! words of the description. The first good one counts.

use my_mail_model::{MeetingService, meeting_service};
use url::Url;

/// The join link written as `text`, checked again: it has been in the database.
pub(crate) fn stored(text: &str) -> Option<(Url, MeetingService)> {
    let url = Url::parse(text).ok()?;
    let service = meeting_service(&url)?;
    Some((url, service))
}

/// The link to join a meeting with: `online` is the one Exchange knows, `texts` where else one may
/// be written.
pub(super) fn find(online: Option<&Url>, texts: [&str; 2]) -> Option<Url> {
    if let Some(url) = online
        && meeting_service(url).is_some()
    {
        return Some(url.clone());
    }
    texts.into_iter().find_map(first_in)
}

/// The first join link written in `text`.
fn first_in(text: &str) -> Option<Url> {
    text.match_indices("https://").find_map(|(at, _)| {
        let link = text[at..]
            .split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '|'))
            .next()?
            .trim_end_matches(['.', ',', ';', ':', ')', ']', '}', '!']);
        // A link the description's end cuts through would lead to no meeting, or to another.
        let cut = at + link.len() == text.len() && text.chars().count() >= CUT_AT;
        Url::parse(link)
            .ok()
            .filter(|url| !cut && meeting_service(url).is_some())
    })
}

/// Descriptions end after this many characters, wherever that is.
const CUT_AT: usize = 250;

/// Whether `place` only says that a meeting is online, and names no room.
pub(super) fn says_online(place: &str) -> bool {
    const WORDS: [&str; 9] = [
        "microsoft teams meeting",
        "microsoft teams-besprechung",
        "microsoft teams",
        "teams meeting",
        "teams",
        "zoom",
        "zoom meeting",
        "google meet",
        "online",
    ];
    let place = place.trim();
    let lower = place.to_lowercase();
    WORDS.contains(&lower.as_str())
        || (lower.starts_with("https://") && !place.contains(char::is_whitespace))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn the_first_good_link_counts() {
        let url = |text: &str| Url::parse(text).unwrap();
        let teams = url("https://teams.microsoft.com/meet/1");
        let elsewhere = url("https://meet.example.com/1");
        let place = "Room 4 / https://zoom.us/j/2.";
        let words = "Join: <https://meet.google.com/abc-defg-hij>, or https://zoom.us/j/3";
        assert_eq!(find(Some(&teams), [place, words]), Some(teams));
        assert_eq!(
            find(Some(&elsewhere), [place, words]),
            Some(url("https://zoom.us/j/2"))
        );
        assert_eq!(
            find(None, ["Room 4", words]),
            Some(url("https://meet.google.com/abc-defg-hij"))
        );
        assert_eq!(
            find(
                None,
                ["", "see https://example.com/ and https://zoom.us/j/3)"]
            ),
            Some(url("https://zoom.us/j/3"))
        );
        assert_eq!(find(Some(&elsewhere), ["", "https://"]), None);
    }

    #[test]
    fn a_link_that_is_cut_off_is_none() {
        let mut words = "x".repeat(CUT_AT - 10);
        words.push_str(" https://zoom.us/j/12");
        assert_eq!(find(None, ["", &words]), None);
        words.push_str(" ok");
        assert!(find(None, ["", &words]).is_some());
    }

    #[test]
    fn a_place_that_is_no_room_is_known() {
        for place in ["Microsoft Teams Meeting", " Online ", "https://zoom.us/j/1"] {
            assert!(says_online(place), "{place}");
        }
        for place in ["", "Room 4", "https://zoom.us/j/1 or Room 4", "Zoom room"] {
            assert!(!says_online(place), "{place}");
        }
    }

    proptest! {
        #[test]
        fn what_is_found_is_always_a_join_link(text in "(\\PC|https://|zoom\\.us/|[ .@:]){0,60}") {
            if let Some(url) = find(None, [&text, ""]) {
                prop_assert!(meeting_service(&url).is_some());
                prop_assert!(stored(url.as_str()).is_some());
            }
        }
    }
}
