//! What a batch looks like on the wire: requests packed into `multipart/mixed`, answers taken out
//! of it (<https://developers.google.com/workspace/gmail/api/guides/batch>).
//!
//! "Each response part contains a complete HTTP response", in the order of the requests, with the
//! request's `Content-ID` behind `response-`. The parts are told apart by that id, so an answer is
//! never taken for another request's. Fuzzed by `fuzz/fuzz_targets/batch.rs`.

use std::fmt::Write as _;
use std::time::{Duration, SystemTime};

use reqwest::StatusCode;

use crate::retry;

/// The most requests in one batch: "You're limited to 100 calls in a single batch request."
pub(crate) const MAX_BATCH: usize = 100;
/// The most header lines read of a part and of the answer inside it.
const MAX_HEADER_LINES: usize = 100;
/// "Content-ID: <item-7>" is answered by "Content-ID: <response-item-7>".
const ITEM: &str = "item-";

/// One request inside a batch.
#[derive(Debug, Clone)]
pub(crate) struct BatchRequest {
    pub(crate) method: &'static str,
    /// The path and query of its address.
    pub(crate) path: String,
    pub(crate) json: Option<String>,
}

/// One answer inside a batch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BatchAnswer {
    pub(crate) status: StatusCode,
    pub(crate) retry_after: Option<Duration>,
    pub(crate) body: Vec<u8>,
}

/// The body of a batch. `boundary` must be in none of the requests: they are ids and JSON of ours,
/// and it is random.
pub(crate) fn write(requests: &[&BatchRequest], boundary: &str) -> String {
    let mut out = String::new();
    for (number, request) in requests.iter().enumerate() {
        // Writing to a String cannot fail.
        let _ = write!(
            out,
            "--{boundary}\r\nContent-Type: application/http\r\nContent-ID: <{ITEM}{number}>\r\n\r\n{} {}\r\n",
            request.method, request.path
        );
        if let Some(json) = &request.json {
            let _ = write!(
                out,
                "Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{json}",
                json.len()
            );
        }
        out.push_str("\r\n");
    }
    let _ = write!(out, "--{boundary}--\r\n");
    out
}

/// The boundary a `Content-Type` names, if it is one of `multipart/mixed`.
pub(crate) fn boundary(content_type: &str) -> Option<String> {
    let mut pieces = content_type.split(';');
    if !pieces
        .next()?
        .trim()
        .eq_ignore_ascii_case("multipart/mixed")
    {
        return None;
    }
    pieces.find_map(|piece| {
        let (name, value) = piece.split_once('=')?;
        let value = value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|value| value.strip_suffix('"'))
            .unwrap_or(value);
        // RFC 2046: at most 70 characters, and the last one no space.
        let usable = !value.is_empty()
            && value.len() <= 70
            && value.bytes().all(|byte| byte.is_ascii_graphic());
        (name.trim().eq_ignore_ascii_case("boundary") && usable).then(|| value.to_owned())
    })
}

/// The answers of a batch of `count` requests, by the request's number. A request without an answer
/// has none; anything else that does not fit is refused.
pub(crate) fn read(
    body: &[u8],
    boundary: &str,
    count: usize,
    now: SystemTime,
) -> Result<Vec<Option<BatchAnswer>>, &'static str> {
    let mut answers = vec![None; count];
    for part in parts(body, boundary)? {
        let mut lines = Lines(part);
        let number = part_number(&mut lines, count)?;
        let answer = answer(&mut lines, now)?;
        let place: &mut Option<BatchAnswer> = &mut answers[number];
        if place.replace(answer).is_some() {
            return Err("the batch has two answers to one request");
        }
    }
    Ok(answers)
}

/// What is between the lines `--boundary`.
fn parts<'b>(body: &'b [u8], boundary: &str) -> Result<Vec<&'b [u8]>, &'static str> {
    let mark = format!("--{boundary}");
    let mut parts = Vec::new();
    let mut start = None;
    let mut lines = Lines(body);
    loop {
        let at = body.len() - lines.0.len();
        let Some(line) = lines.next_line() else {
            return Err("the batch in the answer has no end");
        };
        let Some(after) = line.strip_prefix(mark.as_bytes()) else {
            continue;
        };
        let last = match after.trim_ascii_end() {
            b"" => false,
            b"--" => true,
            // Another boundary that begins with this one.
            _ => continue,
        };
        if let Some(start) = start.replace(body.len() - lines.0.len()) {
            if parts.len() == MAX_BATCH {
                return Err("the batch in the answer has too many parts");
            }
            parts.push(&body[start..at]);
        }
        if last {
            return Ok(parts);
        }
    }
}

/// The number of the request a part answers, from its own header, which is read to its end.
fn part_number(lines: &mut Lines<'_>, count: usize) -> Result<usize, &'static str> {
    let mut number = None;
    header(lines, |name, value| {
        if name.eq_ignore_ascii_case("content-id") {
            let id = value.trim_matches(['<', '>']);
            number = id
                .strip_prefix("response-")
                .unwrap_or(id)
                .strip_prefix(ITEM)
                .and_then(|number| number.parse().ok());
        }
    })?;
    number
        .filter(|number| *number < count)
        .ok_or("a part of the batch does not say what it answers")
}

fn answer(lines: &mut Lines<'_>, now: SystemTime) -> Result<BatchAnswer, &'static str> {
    // `HTTP/1.1 200 OK`
    let status = lines
        .next_line()
        .and_then(|line| std::str::from_utf8(line).ok())
        .filter(|line| line.starts_with("HTTP/"))
        .and_then(|line| line.split_ascii_whitespace().nth(1))
        .filter(|code| code.len() == 3)
        .and_then(|code| code.parse().ok())
        .and_then(|code| StatusCode::from_u16(code).ok())
        .ok_or("a part of the batch is no HTTP answer")?;
    let mut retry_after = None;
    header(lines, |name, value| {
        if name.eq_ignore_ascii_case("retry-after") {
            retry_after = retry::parse_retry_after(value, now);
        }
    })?;
    Ok(BatchAnswer {
        status,
        retry_after,
        body: lines.0.trim_ascii().to_vec(),
    })
}

/// Reads header lines to the empty one. A line that is none is passed over: Google's own example
/// has one without its colon.
fn header(lines: &mut Lines<'_>, mut field: impl FnMut(&str, &str)) -> Result<(), &'static str> {
    for _ in 0..MAX_HEADER_LINES {
        let Some(line) = lines.next_line() else {
            return Ok(());
        };
        if line.is_empty() {
            return Ok(());
        }
        if let Some((name, value)) = std::str::from_utf8(line)
            .ok()
            .and_then(|line| line.split_once(':'))
        {
            field(name.trim(), value.trim());
        }
    }
    Err("a part of the batch has too many header lines")
}

/// Lines that end in CRLF or LF.
struct Lines<'b>(&'b [u8]);

impl<'b> Lines<'b> {
    fn next_line(&mut self) -> Option<&'b [u8]> {
        if self.0.is_empty() {
            return None;
        }
        let end = self.0.iter().position(|byte| *byte == b'\n');
        let line = &self.0[..end.unwrap_or(self.0.len())];
        self.0 = end.map_or(&[][..], |end| &self.0[end + 1..]);
        Some(line.strip_suffix(b"\r").unwrap_or(line))
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const NOW: SystemTime = SystemTime::UNIX_EPOCH;

    fn get(path: &str) -> BatchRequest {
        BatchRequest {
            method: "GET",
            path: path.to_owned(),
            json: None,
        }
    }

    #[test]
    fn a_batch_is_written_as_documented() {
        let requests = [
            get("/gmail/v1/users/me/messages/a?format=minimal"),
            BatchRequest {
                method: "POST",
                path: "/gmail/v1/users/me/messages/b/modify".to_owned(),
                json: Some(r#"{"addLabelIds":["STARRED"]}"#.to_owned()),
            },
        ];
        assert_eq!(
            write(&requests.iter().collect::<Vec<_>>(), "xyz"),
            "--xyz\r\nContent-Type: application/http\r\nContent-ID: <item-0>\r\n\r\n\
             GET /gmail/v1/users/me/messages/a?format=minimal\r\n\r\n\
             --xyz\r\nContent-Type: application/http\r\nContent-ID: <item-1>\r\n\r\n\
             POST /gmail/v1/users/me/messages/b/modify\r\nContent-Type: application/json\r\n\
             Content-Length: 27\r\n\r\n{\"addLabelIds\":[\"STARRED\"]}\r\n--xyz--\r\n"
        );
    }

    #[test]
    fn the_boundary_is_found() {
        for (text, found) in [
            ("multipart/mixed; boundary=batch_x-1", Some("batch_x-1")),
            (
                "Multipart/Mixed;charset=UTF-8; Boundary=\"a=b\"",
                Some("a=b"),
            ),
            ("multipart/mixed", None),
            ("multipart/mixed; boundary=", None),
            ("multipart/mixed; boundary=\"a b\"", None),
            ("application/json; boundary=x", None),
            ("", None),
        ] {
            assert_eq!(boundary(text).as_deref(), found, "{text}");
        }
        assert_eq!(
            boundary(&format!("multipart/mixed; boundary={}", "x".repeat(71))),
            None
        );
    }

    /// The answer of Google's page, its odd line without a colon included, with our ids.
    #[test]
    fn googles_example_is_read() {
        let body = "preamble\r\n--batch_foobarbaz\r\nContent-Type: application/http\r\n\
            Content-ID: <response-item-1>\r\n\r\nHTTP/1.1 200 OK\r\nContent-Type application/json\r\n\
            ETag: \"etag/pony\"\r\n\r\n{\r\n \"kind\": \"farm#animal\"\r\n}\r\n\r\n--batch_foobarbaz\n\
            Content-Type: application/http\nContent-ID: <response-item-0>\n\nHTTP/1.1 304 Not Modified\n\
            ETag: \"etag/animals\"\n\n--batch_foobarbaz\r\nContent-ID: response-item-3\r\n\r\n\
            HTTP/1.1 429\r\nretry-after: 7\r\n\r\n--batch_foobarbaz--\r\nepilogue";
        let answers = read(body.as_bytes(), "batch_foobarbaz", 4, NOW).unwrap();
        assert_eq!(answers[0].as_ref().unwrap().status, 304);
        assert_eq!(answers[0].as_ref().unwrap().body, b"");
        let pony = answers[1].as_ref().unwrap();
        assert_eq!(pony.status, 200);
        assert_eq!(pony.body, b"{\r\n \"kind\": \"farm#animal\"\r\n}");
        assert_eq!(answers[2], None);
        assert_eq!(
            answers[3].as_ref().unwrap().retry_after,
            Some(Duration::from_secs(7))
        );
    }

    #[test]
    fn what_does_not_fit_is_refused() {
        let part =
            |id: &str, answer: &str| format!("--b\r\nContent-ID: <{id}>\r\n\r\n{answer}\r\n");
        let ok = "HTTP/1.1 200 OK\r\n\r\n{}";
        let cases = [
            (String::new(), "the batch in the answer has no end"),
            (
                part("response-item-0", ok),
                "the batch in the answer has no end",
            ),
            (
                format!("{}--b--", part("response-item-2", ok)),
                "a part of the batch does not say what it answers",
            ),
            (
                format!("{}--b--", part("response-item--1", ok)),
                "a part of the batch does not say what it answers",
            ),
            (
                format!("--b\r\n\r\n{ok}\r\n--b--"),
                "a part of the batch does not say what it answers",
            ),
            (
                format!("{0}{0}--b--", part("response-item-0", ok)),
                "the batch has two answers to one request",
            ),
            (
                format!("{}--b--", part("response-item-0", "{}")),
                "a part of the batch is no HTTP answer",
            ),
            (
                format!("{}--b--", part("response-item-0", "HTTP/1.1 99999 x")),
                "a part of the batch is no HTTP answer",
            ),
            (
                format!(
                    "{}--b--",
                    part(
                        "response-item-0",
                        &format!("HTTP/1.1 200\r\n{}", "a: b\r\n".repeat(101))
                    )
                ),
                "a part of the batch has too many header lines",
            ),
            (
                format!("{}--b--", "--b\r\n".repeat(102)),
                "the batch in the answer has too many parts",
            ),
        ];
        for (body, problem) in cases {
            assert_eq!(read(body.as_bytes(), "b", 2, NOW), Err(problem), "{body}");
        }
        // A longer boundary that begins like ours is text.
        let body = format!("{}--bb\r\n--b--", part("response-item-0", ok));
        assert_eq!(
            read(body.as_bytes(), "b", 1, NOW).unwrap()[0]
                .as_ref()
                .unwrap()
                .body,
            b"{}\r\n--bb"
        );
    }

    proptest! {
        #[test]
        fn every_answer_reaches_its_request(
            answers in prop::collection::vec(prop::option::of((200u16..600, "[ -~]{0,30}")), 1..30),
            turned in any::<bool>(),
        ) {
            let mut parts: Vec<String> = answers
                .iter()
                .enumerate()
                .filter_map(|(number, answer)| {
                    let (status, body) = answer.as_ref()?;
                    Some(format!(
                        "--batch_q\r\nContent-Type: application/http\r\nContent-ID: <response-item-{number}>\r\n\r\n\
                         HTTP/1.1 {status} Any\r\nX: y\r\n\r\n{body}\r\n"
                    ))
                })
                .collect();
            if turned {
                parts.reverse();
            }
            let body = format!("{}--batch_q--", parts.concat());
            let read = read(body.as_bytes(), "batch_q", answers.len(), NOW).unwrap();
            for (read, sent) in read.iter().zip(&answers) {
                match (read, sent) {
                    (None, None) => {}
                    (Some(read), Some((status, body))) => {
                        prop_assert_eq!(read.status.as_u16(), *status);
                        prop_assert_eq!(&read.body, body.trim_ascii().as_bytes());
                    }
                    other => prop_assert!(false, "{:?}", other),
                }
            }
        }

        #[test]
        fn no_bytes_make_it_panic(
            pieces in prop::collection::vec(prop_oneof![
                Just("--b".to_owned()), Just("--b--".to_owned()), Just("\r\n".to_owned()), Just("\n".to_owned()),
                Just("Content-ID: <response-item-0>".to_owned()), Just("HTTP/1.1 200 OK".to_owned()),
                "\\PC{0,8}",
            ], 0..40),
            count in 0usize..3,
        ) {
            let _ = read(pieces.concat().as_bytes(), "b", count, NOW);
        }
    }
}
