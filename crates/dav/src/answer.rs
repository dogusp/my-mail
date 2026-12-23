//! What a server answers: `D:multistatus` with a reply for each address, and the reasons it gives for a refusal.

use std::borrow::Cow;
use std::sync::Arc;

use my_mail_net::ServerText;
use url::Url;

use crate::error::{BadAnswer, DavError, Result};
use crate::http::Answer;
use crate::xml::{self, Element, Space};

/// The most replies of one answer that are taken.
const MAX_REPLIES: usize = 500_000;

/// What is said about one address.
#[derive(Debug, Clone)]
pub(crate) struct Reply {
    /// The address as it is written, still to be checked.
    pub(crate) href: String,
    /// The status of the whole, where there is one instead of properties.
    pub(crate) status: Option<u16>,
    /// The properties that are there.
    pub(crate) found: Vec<Element>,
    /// The names of what stands in `D:error`. Shared: one reply can be about many addresses.
    pub(crate) conditions: Arc<[String]>,
}

impl Reply {
    pub(crate) fn property(&self, space: Space, name: &str) -> Option<&Element> {
        self.found.iter().find(|property| property.is(space, name))
    }

    /// The text of a property, unless it is empty.
    pub(crate) fn words(&self, space: Space, name: &str) -> Option<&str> {
        self.property(space, name)
            .map(Element::words)
            .filter(|text| !text.is_empty())
    }

    pub(crate) fn is_gone(&self) -> bool {
        matches!(self.status, Some(404 | 410))
    }

    /// Whether it speaks of something that is there.
    pub(crate) fn is_there(&self) -> bool {
        self.status
            .is_none_or(|status| (200..300).contains(&status))
    }

    pub(crate) fn version(&self) -> Option<String> {
        self.words(Space::Dav, "getetag").map(str::to_owned)
    }

    /// Whether the server says what it is. One that can't say it now says nothing about what is not there.
    pub(crate) fn has_type(&self) -> bool {
        self.property(Space::Dav, "resourcetype").is_some()
    }

    pub(crate) fn is_collection(&self) -> bool {
        self.property(Space::Dav, "resourcetype")
            .is_some_and(|kind| kind.has(Space::Dav, "collection"))
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Multi {
    pub(crate) replies: Vec<Reply>,
    pub(crate) token: Option<String>,
    /// How many replies could not be read.
    pub(crate) unreadable: usize,
    /// Some bytes were no text and are now `U+FFFD`.
    pub(crate) is_damaged: bool,
    /// Where it came from: relative addresses begin there.
    pub(crate) base: Option<Url>,
}

/// The text of a body. Bytes that are no text are replaced: one event with a broken letter must not take the others
/// with it.
fn text_of(body: &[u8]) -> (Cow<'_, str>, bool) {
    let body = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body);
    match String::from_utf8_lossy(body) {
        Cow::Borrowed(text) => (Cow::Borrowed(text), false),
        Cow::Owned(text) => (Cow::Owned(text), true),
    }
}

/// `HTTP/1.1 404 Not Found`.
fn status_of(element: &Element) -> Option<u16> {
    let words = element.words();
    let number = if words
        .get(..5)
        .is_some_and(|start| start.eq_ignore_ascii_case("HTTP/"))
    {
        words.split_whitespace().nth(1)
    } else {
        words.split_whitespace().next()
    }?;
    number
        .parse()
        .ok()
        .filter(|status| (100..600).contains(status))
}

impl Multi {
    /// Reads a `207`.
    pub(crate) fn read(answer: &Answer) -> Result<Self> {
        if answer.status != 207 {
            return Err(BadAnswer::SomethingElse.into());
        }
        let mut multi = Self::parse(&answer.body)?;
        multi.base = Some(answer.url.clone());
        Ok(multi)
    }

    pub(crate) fn parse(body: &[u8]) -> std::result::Result<Self, BadAnswer> {
        let (text, is_damaged) = text_of(body);
        let mut multi = Self {
            is_damaged,
            ..Self::default()
        };
        let root = xml::read(&text, |child| multi.take(child))?;
        if !root.is(Space::Dav, "multistatus") {
            return Err(BadAnswer::SomethingElse);
        }
        if multi.replies.len() >= MAX_REPLIES {
            return Err(BadAnswer::TooLarge);
        }
        Ok(multi)
    }

    fn take(&mut self, child: Element) {
        if child.is(Space::Dav, "sync-token") {
            self.token = Some(child.words().to_owned()).filter(|token| !token.is_empty());
        }
        if !child.is(Space::Dav, "response") || self.replies.len() >= MAX_REPLIES {
            return;
        }
        let mut reply = Reply {
            href: String::new(),
            status: None,
            found: Vec::new(),
            conditions: Arc::default(),
        };
        let mut hrefs = Vec::new();
        let mut has_bad_status = false;
        let mut has_properties = false;
        for part in child.children {
            if part.space() != Space::Dav {
                continue;
            }
            match part.name() {
                "href" => hrefs.push(part.words().to_owned()),
                "status" => {
                    reply.status = status_of(&part);
                    has_bad_status |= reply.status.is_none();
                }
                "error" => reply.conditions = conditions(&part).into(),
                "propstat" => {
                    has_properties = true;
                    let status = part.child(Space::Dav, "status");
                    // Without a status the properties are there; with one that can't be read nobody knows.
                    let is_found = status.is_none_or(|status| {
                        status_of(status).is_some_and(|status| (200..300).contains(&status))
                    });
                    if is_found {
                        for part in part.children {
                            if part.is(Space::Dav, "prop") {
                                reply.found.extend(part.children);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        hrefs.retain(|href| !href.is_empty());
        // Several addresses have one status in common and never properties (RFC 4918 14.24): short as such an answer
        // is, each address would have all of them, and the memory would be gone.
        if hrefs.is_empty() || has_bad_status || (has_properties && hrefs.len() > 1) {
            self.unreadable += 1;
            return;
        }
        for href in hrefs.split_off(1) {
            self.replies.push(Reply {
                href,
                ..reply.clone()
            });
        }
        reply.href = hrefs.swap_remove(0);
        self.replies.push(reply);
    }
}

fn conditions(error: &Element) -> Vec<String> {
    error
        .children
        .iter()
        .take(10)
        .map(|condition| {
            ServerText::new(condition.name().as_bytes())
                .for_user()
                .to_owned()
        })
        .collect()
}

/// A body with `D:error` in it.
#[derive(Debug, Default)]
pub(crate) struct Reasons {
    pub(crate) conditions: Vec<String>,
    pub(crate) text: ServerText,
    /// The address some conditions name: what is in the way.
    pub(crate) href: Option<String>,
}

impl Reasons {
    pub(crate) fn read(answer: &Answer) -> Self {
        // An error is short. A web page as long as a book is none.
        if answer.body.len() > 256 * 1024 {
            return Self::default();
        }
        let (text, _) = text_of(&answer.body);
        let mut parts = Vec::new();
        let Ok(root) = xml::read(&text, |child| parts.push(child)) else {
            return Self::default();
        };
        if !root.is(Space::Dav, "error") {
            return Self::default();
        }
        let is_said = |part: &&Element| matches!(part.name(), "message" | "responsedescription");
        let said = parts.iter().find(is_said).map(Element::words);
        let mut root = root;
        root.children = parts
            .iter()
            .filter(|part| part.space() != Space::Other)
            .cloned()
            .collect();
        Self {
            conditions: conditions(&root),
            text: said.map_or_else(ServerText::default, |text| ServerText::new(text.as_bytes())),
            href: parts.iter().find_map(|part| part.href().map(str::to_owned)),
        }
    }

    pub(crate) fn has(&self, condition: &str) -> bool {
        self.conditions.iter().any(|known| known == condition)
    }
}

/// What a status that is no success means. `401` and redirects never get here.
pub(crate) fn problem(answer: &Answer) -> DavError {
    let reasons = Reasons::read(answer);
    match answer.status {
        403 if reasons.has("max-resource-size") => DavError::TooLarge { limit: None },
        403 if reasons.conditions.is_empty() || reasons.has("need-privileges") => {
            DavError::Forbidden(reasons.text)
        }
        404 | 410 => DavError::NotFound,
        413 => DavError::TooLarge { limit: None },
        423 | 429 | 503 => DavError::Busy {
            retry_after: retry_after(answer),
        },
        501 => DavError::Unsupported,
        507 => DavError::Full,
        status @ 500..=599 => DavError::Server(status),
        status @ 400..=499 => DavError::Refused {
            status,
            conditions: reasons.conditions,
            text: reasons.text,
        },
        _ => BadAnswer::SomethingElse.into(),
    }
}

/// `Retry-After`: seconds, or a date.
pub(crate) fn retry_after(answer: &Answer) -> Option<std::time::Duration> {
    const LONGEST: std::time::Duration = std::time::Duration::from_hours(24);
    let text = answer.header("retry-after")?;
    let wait = if let Ok(seconds) = text.parse() {
        std::time::Duration::from_secs(seconds)
    } else {
        httpdate::parse_http_date(text)
            .ok()?
            .duration_since(std::time::SystemTime::now())
            .unwrap_or_default()
    };
    Some(wait.min(LONGEST))
}

#[cfg(test)]
mod tests {
    use reqwest::header::{HeaderMap, HeaderValue};

    use super::*;

    fn answer(status: u16, body: &str) -> Answer {
        Answer {
            status,
            headers: HeaderMap::new(),
            body: body.as_bytes().to_vec(),
            url: Url::parse("https://dav.example.org/").unwrap(),
        }
    }

    #[test]
    fn a_listing_is_read() {
        let multi = Multi::read(&answer(
            207,
            r#"<d:multistatus xmlns:d="DAV:" xmlns:s="urn:x">
             <d:response><d:href>/a.ics</d:href>
              <d:propstat><d:prop><d:getetag>"1"</d:getetag><s:getetag>no</s:getetag></d:prop>
               <d:status>HTTP/1.1 200 OK</d:status></d:propstat>
              <d:propstat><d:prop><d:displayname/></d:prop><d:status>HTTP/2 404 Not Found</d:status></d:propstat>
             </d:response>
             <d:response><d:href>/b.ics</d:href><d:href>/c.ics</d:href><d:status>HTTP/1.1 404 Not Found</d:status></d:response>
             <d:response><d:href>/d/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype></d:prop></d:propstat></d:response>
             <d:response><d:href> </d:href></d:response>
             <d:response><d:href>/e.ics</d:href><d:status>what?</d:status></d:response>
             <d:sync-token>http://x/1</d:sync-token>
            </d:multistatus>"#,
        ))
        .unwrap();
        assert_eq!(multi.token.as_deref(), Some("http://x/1"));
        assert_eq!(multi.unreadable, 2);
        let hrefs: Vec<_> = multi.replies.iter().map(|reply| &*reply.href).collect();
        assert_eq!(hrefs, ["/a.ics", "/c.ics", "/b.ics", "/d/"]);
        assert_eq!(multi.replies[0].version().as_deref(), Some("\"1\""));
        assert!(multi.replies[0].is_there());
        assert!(
            multi.replies[0]
                .property(Space::Dav, "displayname")
                .is_none()
        );
        assert!(multi.replies[1].is_gone() && multi.replies[2].is_gone());
        assert!(multi.replies[3].is_collection());
    }

    /// Many addresses in one reply cost no more than their own letters.
    #[test]
    fn what_is_said_of_many_is_kept_once() {
        let hrefs = "<href>/a</href>".repeat(10_000);
        let around = |inside: &str| {
            let text = format!(
                "<multistatus xmlns='DAV:'><response>{hrefs}{inside}</response></multistatus>"
            );
            Multi::parse(text.as_bytes()).unwrap()
        };
        let one = around("<status>HTTP/1.1 403 x</status><error><need-privileges/></error>");
        assert_eq!(one.replies.len(), 10_000);
        let first = &one.replies[0].conditions;
        assert_eq!(&**first, ["need-privileges"]);
        assert!(
            one.replies
                .iter()
                .all(|reply| Arc::ptr_eq(&reply.conditions, first) && reply.found.is_empty())
        );
        // Properties belong to one address.
        let many = around("<propstat><prop><getetag>1</getetag></prop></propstat>");
        assert_eq!((many.replies.len(), many.unreadable), (0, 1));
    }

    #[test]
    fn something_else_is_no_listing() {
        for (status, body, expected) in [
            (200, "<multistatus xmlns='DAV:'/>", BadAnswer::SomethingElse),
            (207, "<multistatus/>", BadAnswer::SomethingElse),
            (207, "<html/>", BadAnswer::SomethingElse),
            (207, "<multistatus xmlns='DAV:'>", BadAnswer::Malformed),
            (207, "", BadAnswer::Malformed),
        ] {
            let error = Multi::read(&answer(status, body)).unwrap_err();
            assert_eq!(error, DavError::BadAnswer(expected), "{body}");
        }
    }

    #[test]
    fn one_broken_letter_breaks_nothing_else() {
        let mut body = b"<multistatus xmlns='DAV:'><response><href>/a".to_vec();
        body.extend(b"\xff</href><status>200</status></response></multistatus>");
        let multi = Multi::parse(&body).unwrap();
        assert!(multi.is_damaged);
        assert_eq!(multi.replies[0].href, "/a\u{fffd}");
    }

    #[test]
    fn refusals_say_why() {
        let sabre = r#"<?xml version="1.0"?><d:error xmlns:d="DAV:" xmlns:s="http://sabredav.org/ns">
            <s:exception>Sabre\DAV\Exception\Forbidden</s:exception><s:message>No  permission</s:message></d:error>"#;
        let DavError::Forbidden(text) = problem(&answer(403, sabre)) else {
            panic!("forbidden")
        };
        assert_eq!(text.for_user(), "No permission");
        let conflict = r#"<error xmlns="DAV:"><C:no-uid-conflict xmlns:C="urn:ietf:params:xml:ns:caldav">
            <href>/other.ics</href></C:no-uid-conflict></error>"#;
        let reasons = Reasons::read(&answer(409, conflict));
        assert!(reasons.has("no-uid-conflict"));
        assert_eq!(reasons.href.as_deref(), Some("/other.ics"));
        let DavError::Refused {
            status, conditions, ..
        } = problem(&answer(409, conflict))
        else {
            panic!("refused")
        };
        assert_eq!((status, &*conditions[0]), (409, "no-uid-conflict"));
        for (status, expected) in [
            (404, DavError::NotFound),
            (410, DavError::NotFound),
            (413, DavError::TooLarge { limit: None }),
            (423, DavError::Busy { retry_after: None }),
            (500, DavError::Server(500)),
            (501, DavError::Unsupported),
            (507, DavError::Full),
            (302, DavError::BadAnswer(BadAnswer::SomethingElse)),
        ] {
            assert_eq!(problem(&answer(status, "<html>")), expected);
        }
    }

    #[test]
    fn how_long_to_wait() {
        let after = |text: &str| {
            let mut answer = answer(503, "");
            answer
                .headers
                .insert("retry-after", HeaderValue::from_str(text).unwrap());
            retry_after(&answer).map(|wait| wait.as_secs())
        };
        assert_eq!(after("7"), Some(7));
        assert_eq!(after("Wed, 21 Oct 2015 07:28:00 GMT"), Some(0));
        assert_eq!(after("Mon, 21 Oct 2199 07:28:00 GMT"), Some(86_400));
        assert_eq!(after("999999999"), Some(86_400));
        assert_eq!(after("soon"), None);
        assert_eq!(retry_after(&answer(503, "")), None);
    }

    use proptest::prelude::*;

    proptest! {
        /// An answer that was cut, wherever, is no answer: what is missing in it would be taken for gone.
        #[test]
        fn a_cut_answer_is_none(
            names in prop::collection::vec("[a-z&<\"]{1,9}", 0..5),
            is_wrapped in any::<bool>(),
            at in any::<prop::sample::Index>(),
        ) {
            let replies: Vec<_> = names
                .iter()
                .map(|name| {
                    let name = if is_wrapped { format!("<![CDATA[{name}]]>") } else { xml::escape(name) };
                    format!("<response><href>{name}</href><propstat><prop><getetag>1</getetag></prop></propstat></response>")
                })
                .collect();
            let replies = replies.concat();
            let whole = format!("<?xml version='1.0'?><multistatus xmlns='DAV:'>{replies}</multistatus>");
            let read = Multi::parse(whole.as_bytes()).unwrap();
            let hrefs: Vec<_> = read.replies.iter().map(|reply| reply.href.clone()).collect();
            prop_assert_eq!(hrefs, names);
            let at = at.index(whole.len());
            prop_assert!(Multi::parse(&whole.as_bytes()[..at]).is_err());
        }
    }
}
