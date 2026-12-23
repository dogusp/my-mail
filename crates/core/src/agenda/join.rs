//! Which link of a meeting is the one to join it with.
//!
//! An invitation comes from anybody, and "Join" is pressed in a hurry, without looking where it
//! leads. So it is offered only for an address of a meeting service that is known here
//! ([`MeetingService`]): `https`, no user name in it, no port of its own, the service's host
//! exactly or under its domain, and a path its meetings have. Anything else is no join link; it stays an ordinary link of the
//! invitation's mail, which the reading pane shows with its address. The links are looked for where
//! invitations carry them, in this order: the online meeting Exchange knows, the place, the first
//! words of the description. The first good one counts.

use url::{Host, Url};

/// A service meetings are held with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum MeetingService {
    /// Microsoft Teams, for work and personal.
    Teams,
    /// Zoom.
    Zoom,
    /// Google Meet.
    GoogleMeet,
    /// Cisco Webex.
    Webex,
    /// `GoTo` Meeting.
    GoTo,
}

impl MeetingService {
    /// Its name as people know it.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Teams => "Microsoft Teams",
            Self::Zoom => "Zoom",
            Self::GoogleMeet => "Google Meet",
            Self::Webex => "Webex",
            Self::GoTo => "GoTo Meeting",
        }
    }
}

/// The services by host: the host itself, or what is under it where `true`.
const HOSTS: [(&str, bool, MeetingService); 13] = [
    ("teams.microsoft.com", false, MeetingService::Teams),
    ("teams.cloud.microsoft", false, MeetingService::Teams),
    ("teams.live.com", false, MeetingService::Teams),
    ("gov.teams.microsoft.us", false, MeetingService::Teams),
    ("dod.teams.microsoft.us", false, MeetingService::Teams),
    ("zoom.us", true, MeetingService::Zoom),
    ("zoom.com", true, MeetingService::Zoom),
    ("zoomgov.com", true, MeetingService::Zoom),
    ("meet.google.com", false, MeetingService::GoogleMeet),
    ("webex.com", true, MeetingService::Webex),
    ("meet.goto.com", false, MeetingService::GoTo),
    ("global.gotomeeting.com", false, MeetingService::GoTo),
    ("gotomeet.me", false, MeetingService::GoTo),
];

/// The longest link kept, in bytes.
const MAX_LINK_BYTES: usize = 8 * 1024;

/// The service `url` joins a meeting of, if it is a join link.
pub(super) fn service(url: &Url) -> Option<MeetingService> {
    let plain = url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.as_str().len() <= MAX_LINK_BYTES;
    let Some(Host::Domain(host)) = url.host().filter(|_| plain) else {
        return None;
    };
    HOSTS
        .iter()
        .find(|(known, under, _)| {
            host == *known
                || (*under
                    && host
                        .strip_suffix(known)
                        .is_some_and(|rest| rest.ends_with('.')))
        })
        .map(|(_, _, service)| *service)
        .filter(|service| is_meeting(*service, url))
}

/// Whether the path is one that meetings of the service have. The services have other pages too: some send on to
/// any address (`meet.google.com/linkredirect`), others ask for a password. Read on 2026-12-23:
///
/// - Teams `/l/meetup-join/{thread}/{message}`: `joinWebUrl` in
///   <https://learn.microsoft.com/graph/api/onlinemeeting-get>.
/// - Zoom `/j/{number}` (`join_url`) and `/s/{number}` (`start_url`):
///   <https://developers.zoom.us/docs/api/meetings/>; `/wc/{number}/join`, and companies under a name of their
///   own: <https://support.zoom.com> (KB0064261, KB0061540).
/// - Meet `/abc-mnop-xyz`: `meetingUri` in
///   <https://developers.google.com/workspace/meet/api/reference/rest/v2/spaces>.
/// - Webex `/{site}/j.php?MTID=…` (`webLink`) and `/meet/{name}` (`personalMeetingRoomLink`):
///   <https://developer.webex.com/meeting/docs/api/v1/meetings>. `j.php?RGID=…` is for signing up.
///
/// In use without a page of the service that shows them: Teams `/meet/{number}`, Zoom `/w/`, `/my/` and `/wc/join/`,
/// Meet `/lookup/`, Webex `/join/`, `/m/` and `/webappng/`, and those of `GoTo` (its help could not be read).
fn is_meeting(service: MeetingService, url: &Url) -> bool {
    let mut parts: Vec<&str> = url
        .path_segments()
        .map(Iterator::collect)
        .unwrap_or_default();
    // One slash at the end changes nothing; an empty part anywhere else is no page of theirs.
    if parts.last() == Some(&"") {
        parts.pop();
    }
    // What a part would be to a server that decodes it: a slash or a percent sign hidden in it could make
    // another page of it.
    let is_id = |text: &str| {
        let mut bytes = text.bytes();
        !text.is_empty()
            && std::iter::from_fn(|| {
                let byte = bytes.next()?;
                if byte != b'%' {
                    return Some(byte);
                }
                let mut digit = || char::from(bytes.next()?).to_digit(16);
                let both = digit().zip(digit());
                Some(
                    both.and_then(|(high, low)| u8::try_from(high * 16 + low).ok())
                        .unwrap_or(b'%'),
                )
            })
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.~:@=+".contains(&byte))
    };
    let is_number = |text: &str| {
        (1..=20).contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
    };
    // `abc-defg-hij`.
    let is_code = |text: &str| {
        text.split('-').map(str::len).eq([3, 4, 3])
            && text
                .bytes()
                .all(|byte| byte == b'-' || byte.is_ascii_alphabetic())
    };
    if !parts.iter().all(|part| is_id(part)) {
        return false;
    }
    match (service, parts.as_slice()) {
        (MeetingService::Teams, ["l", "meetup-join", _] | ["l", "meetup-join", _, _])
        | (MeetingService::Zoom, ["my", _])
        | (MeetingService::GoogleMeet, ["lookup", _])
        | (
            MeetingService::Webex,
            ["meet" | "join" | "m", _]
            | ["webappng", "sites", _, "meeting", "info" | "download", _],
        ) => true,
        (MeetingService::Teams, ["meet", id])
        | (MeetingService::Zoom, ["j" | "w" | "s", id] | ["wc", "join", id] | ["wc", id, "join"])
        | (MeetingService::GoTo, ["join", id]) => is_number(id),
        (MeetingService::GoogleMeet, [code]) => is_code(code),
        (MeetingService::Webex, [_, "j.php"]) => url
            .query_pairs()
            .any(|(name, value)| name.eq_ignore_ascii_case("MTID") && !value.is_empty()),
        // Under this one people have rooms by a name of their own, and there is nothing else.
        (MeetingService::GoTo, [id]) => is_number(id) || url.host_str() == Some("gotomeet.me"),
        _ => false,
    }
}

/// The join link written as `text`, checked again: it has been in the database.
pub(super) fn stored(text: &str) -> Option<(Url, MeetingService)> {
    let url = Url::parse(text).ok()?;
    let service = service(&url)?;
    Some((url, service))
}

/// The link to join a meeting with: `online` is the one Exchange knows, `texts` where else one may
/// be written.
pub(super) fn find(online: Option<&Url>, texts: [&str; 2]) -> Option<Url> {
    if let Some(url) = online
        && service(url).is_some()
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
            .filter(|url| !cut && service(url).is_some())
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
    fn known_services_can_be_joined() {
        for (link, expected) in [
            (
                "https://teams.microsoft.com/l/meetup-join/19%3ameeting_FAKE%40thread.v2/0?context=%7b%7d",
                MeetingService::Teams,
            ),
            (
                "https://teams.microsoft.com/l/meetup-join/19:meeting_FAKE@thread.v2/0",
                MeetingService::Teams,
            ),
            (
                "https://teams.microsoft.com/meet/123?p=x",
                MeetingService::Teams,
            ),
            ("https://zoom.us/j/1/", MeetingService::Zoom),
            ("https://example.zoom.us/my/ann.lee", MeetingService::Zoom),
            ("https://example.zoom.us/s/1", MeetingService::Zoom),
            ("https://zoom.us/w/1", MeetingService::Zoom),
            ("https://zoom.us/wc/join/1", MeetingService::Zoom),
            ("https://app.zoom.us/wc/1/join", MeetingService::Zoom),
            (
                "https://meet.google.com/lookup/abc",
                MeetingService::GoogleMeet,
            ),
            (
                "https://example.webex.com/example/j.php?MTID=m1",
                MeetingService::Webex,
            ),
            (
                "https://example.webex.com/webappng/sites/example/meeting/info/1",
                MeetingService::Webex,
            ),
            (
                "https://global.gotomeeting.com/join/1",
                MeetingService::GoTo,
            ),
            ("https://gotomeet.me/ann", MeetingService::GoTo),
            ("https://teams.live.com/meet/123", MeetingService::Teams),
            ("https://zoom.us/j/1", MeetingService::Zoom),
            ("https://us02web.zoom.us/j/1?pwd=x", MeetingService::Zoom),
            (
                "https://meet.google.com/abc-defg-hij",
                MeetingService::GoogleMeet,
            ),
            ("https://example.webex.com/meet/x", MeetingService::Webex),
            ("https://meet.goto.com/1", MeetingService::GoTo),
            // The usual port is no port of its own, and the case of a host does not matter.
            ("https://ZOOM.us:443/j/1", MeetingService::Zoom),
        ] {
            assert_eq!(
                stored(link).map(|(_, service)| service),
                Some(expected),
                "{link}"
            );
            assert_ne!(expected.name(), "");
        }
    }

    #[test]
    fn anything_else_cannot() {
        for link in [
            "http://zoom.us/j/1",
            "https://zoom.us",
            "https://zoom.us/",
            // Pages of the services that are no meetings; some send on to anywhere.
            "https://meet.google.com/linkredirect?dest=https://evil.example/",
            "https://meet.google.com/linkredirect/abc-defg-hij",
            "https://meet.google.com/abc-defg-hij/linkredirect",
            "https://meet.google.com/abcd-efg-hij",
            "https://meet.google.com/ab1-defg-hij",
            "https://meet.google.com/lookup/",
            "https://teams.microsoft.com/l/1",
            "https://teams.microsoft.com/l/meetup-join/",
            "https://teams.microsoft.com/l/meetup-join/a/b/c",
            "https://teams.microsoft.com/l/message/19:x@thread.v2/1",
            "https://teams.microsoft.com/meet/abc",
            "https://zoom.us/signin",
            "https://zoom.us/j/",
            "https://zoom.us/j/abc",
            "https://zoom.us/j/123456789012345678901",
            "https://zoom.us/rec/share/abc",
            "https://zoom.us/webinar/register/WN_1",
            "https://example.webex.com/example/j.php?RGID=r1",
            "https://example.webex.com/example/j.php?MTID=",
            "https://example.webex.com/webappng/sites/example/meeting/surveyPage/1",
            "https://signin.webex.com/join",
            "https://meet.goto.com/ann",
            "https://gotomeet.me/",
            // Written so that a server could read another page out of it.
            "https://zoom.us//j/1",
            "https://zoom.us/j//1",
            "https://zoom.us/j/1/../../signin",
            "https://zoom.us/j/1%2f..%2f..%2fsignin",
            "https://zoom.us/my/a%2Fb",
            "https://zoom.us/my/a%5Cb",
            "https://zoom.us/my/a%252Fb",
            "https://zoom.us/my/a%zz",
            "https://zoom.us/my/a%2",
            "https://zoom.us/my/a%00",
            "https://zoom.us/my/%C3%A4",
            "https://zoom.us./j/1",
            "https://zoom.us%2eexample.com/j/1",
            "https://\u{442}eams.microsoft.com/meet/1",
            "https://zoom.us:8443/j/1",
            "https://user@zoom.us/j/1",
            "https://user:pass@zoom.us/j/1",
            "https://notzoom.us/j/1",
            "https://zoom.us.example.com/j/1",
            "https://x.teams.microsoft.com/l/1",
            "https://teams.example.com/l/1",
            "https://127.0.0.1/j/1",
            "zoommtg://zoom.us/join?confno=1",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "zoom.us/j/1",
            "",
        ] {
            assert_eq!(stored(link), None, "{link}");
        }
        let long = format!("https://zoom.us/j/{}", "1".repeat(MAX_LINK_BYTES));
        assert_eq!(stored(&long), None);
    }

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
                prop_assert!(service(&url).is_some());
                prop_assert!(stored(url.as_str()).is_some());
            }
        }
    }
}
