//! Whether an answer is the calendar server's word at all.
//!
//! Between my-mail and the server stand proxies, sign-in pages and hotel networks, and they answer too: often with `200`,
//! often after a redirect at the very same host. **Here alone it is decided what counts as the server's answer.** What
//! does not is [`BadAnswer::SomethingElse`](crate::BadAnswer::SomethingElse): nobody knows then what became of a request,
//! and nothing is taken for saved, deleted, gone or unreadable because of it.
//!
//! | Asked with | The server's answer |
//! | --- | --- |
//! | `PROPFIND`, `REPORT`, `PROPPATCH` | `207` (RFC 4918 9.1, 9.2; RFC 3253 3.6); that it is a `multistatus` is checked where it is read |
//! | `GET` | `200` with a calendar or a contact, by its media type or by how it begins |
//! | `PUT`, `MOVE` | `201`, `204` (RFC 4918 9.7, 9.9.4) |
//! | `MKCALENDAR`, `MKCOL` | `201` (RFC 4791 5.3.1, RFC 5689 3) |
//! | `DELETE` | `204`, and `207` for a collection that did not go whole (RFC 4918 9.6) |
//! | `OPTIONS` | any success with a `DAV` header (RFC 4918 10.1) |
//! | `POST` | `200` that is no web page; what it says is checked where it is read (RFC 6638 5) |
//!
//! A success that is none of these proves nothing: a server that answers a `PUT` with `200` is asked what is there.
//! After a redirect somebody else may have answered, so there neither "done" nor "not there" is the server's word about the
//! address that was asked; what came back whole, a list or an event, still proves itself.

use reqwest::Method;

use crate::http::Answer;

/// Media types of events and contacts, the old ones too.
const CONTENT: [&str; 4] = [
    "text/calendar",
    "text/vcard",
    "text/x-vcard",
    "text/directory",
];

/// Whether `answer` to a request with `method` is the server's. `was_moved`: a redirect led there.
///
/// Every refusal is taken for its word: none of them makes my-mail save, delete or mark anything.
pub(crate) fn is_genuine(method: &Method, answer: &Answer, was_moved: bool) -> bool {
    match answer.status {
        404 | 410 => !was_moved,
        400..=599 => true,
        status => match method.as_str() {
            "PROPFIND" | "REPORT" | "PROPPATCH" => status == 207,
            "GET" => status == 200 && has_content(answer),
            "PUT" | "MOVE" => matches!(status, 201 | 204) && !was_moved,
            "MKCALENDAR" | "MKCOL" => status == 201 && !was_moved,
            "DELETE" => matches!(status, 204 | 207) && !was_moved,
            "OPTIONS" => (200..300).contains(&status) && answer.header("dav").is_some(),
            "POST" => status == 200 && !begins_with(&answer.body, "<html") && !is_html(answer),
            _ => false,
        },
    }
}

fn media_type(answer: &Answer) -> String {
    let named = answer.header("content-type").unwrap_or_default();
    let named = named.split(';').next().unwrap_or_default();
    named.trim().to_ascii_lowercase()
}

fn is_html(answer: &Answer) -> bool {
    media_type(answer) == "text/html"
}

/// An event or contact, however broken: the server says that it is one, or it begins like one.
fn has_content(answer: &Answer) -> bool {
    CONTENT.contains(&&*media_type(answer)) || begins_with(&answer.body, "BEGIN:")
}

fn begins_with(body: &[u8], word: &str) -> bool {
    let body = body.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(body);
    body.trim_ascii_start()
        .get(..word.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(word.as_bytes()))
}

#[cfg(test)]
mod tests {
    use reqwest::header::{HeaderMap, HeaderName, HeaderValue};

    use super::*;

    fn is_so(method: &str, status: u16, header: (&str, &str), body: &str, was_moved: bool) -> bool {
        let mut headers = HeaderMap::new();
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(header.0.as_bytes()),
            HeaderValue::from_str(header.1),
        ) {
            headers.insert(name, value);
        }
        let answer = Answer {
            status,
            headers,
            body: body.as_bytes().to_vec(),
            url: url::Url::parse("https://dav.example.org/").unwrap(),
        };
        is_genuine(
            &Method::from_bytes(method.as_bytes()).unwrap(),
            &answer,
            was_moved,
        )
    }

    const HTML: (&str, &str) = ("content-type", "Text/HTML; charset=utf-8");
    const NONE: (&str, &str) = ("", "");
    const ALL: [&str; 10] = [
        "PROPFIND",
        "REPORT",
        "PROPPATCH",
        "GET",
        "PUT",
        "MOVE",
        "MKCALENDAR",
        "MKCOL",
        "DELETE",
        "OPTIONS",
    ];

    #[test]
    fn a_web_page_is_nobodys_word() {
        for method in ALL.into_iter().chain(["POST"]) {
            for was_moved in [false, true] {
                let page = "<html><body>Please sign in</body></html>";
                assert!(!is_so(method, 200, HTML, page, was_moved), "{method}");
                assert!(!is_so(method, 200, NONE, page, was_moved), "{method}");
                assert!(!is_so(method, 202, NONE, "", was_moved), "{method}");
                assert!(!is_so(method, 304, NONE, "", was_moved), "{method}");
            }
        }
    }

    #[test]
    fn each_question_has_its_own_answers() {
        for (method, expected) in [
            ("PROPFIND", &[207][..]),
            ("REPORT", &[207]),
            ("PROPPATCH", &[207]),
            ("GET", &[]),
            ("PUT", &[201, 204]),
            ("MOVE", &[201, 204]),
            ("MKCALENDAR", &[201]),
            ("MKCOL", &[201]),
            ("DELETE", &[204, 207]),
            ("OPTIONS", &[]),
            ("POST", &[200]),
        ] {
            let taken: Vec<u16> = (200..400)
                .filter(|status| is_so(method, *status, NONE, "", false))
                .collect();
            assert_eq!(taken, expected, "{method}");
        }
        // Apache says with a web page that it saved something.
        assert!(is_so("PUT", 201, HTML, "<html>Created</html>", false));
        assert!(is_so("OPTIONS", 200, ("dav", "1, 3"), "", false));
        assert!(is_so("OPTIONS", 204, ("dav", "1"), "", true));
    }

    #[test]
    fn an_event_is_known_by_its_type_or_its_beginning() {
        let calendar = ("content-type", "text/calendar; charset=utf-8");
        for (header, body, expected) in [
            (calendar, "", true),
            (calendar, "broken", true),
            (("content-type", "text/x-vcard"), "", true),
            (NONE, "\u{feff}\r\n begin:vcalendar", true),
            (HTML, "BEGIN:VCARD", true),
            (NONE, "", false),
            (("content-type", "text/plain"), "Sign in", false),
        ] {
            assert_eq!(is_so("GET", 200, header, body, false), expected, "{body}");
        }
        assert!(!is_so("GET", 206, calendar, "BEGIN:VCALENDAR", false));
        assert!(is_so("GET", 200, calendar, "BEGIN:VCALENDAR", true));
    }

    #[test]
    fn a_redirect_leads_to_somebody_else() {
        for method in ALL {
            assert!(is_so(method, 404, NONE, "", false), "{method}");
            assert!(!is_so(method, 404, NONE, "", true), "{method}");
            assert!(!is_so(method, 410, NONE, "", true), "{method}");
            assert!(is_so(method, 403, NONE, "", true), "{method}");
            assert!(is_so(method, 500, NONE, "", true), "{method}");
        }
        for method in ["PUT", "MOVE", "MKCALENDAR", "MKCOL", "DELETE"] {
            for status in [201, 204] {
                assert!(!is_so(method, status, NONE, "", true), "{method}");
            }
        }
        assert!(is_so("PROPFIND", 207, NONE, "", true));
    }
}
