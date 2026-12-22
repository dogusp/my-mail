//! Many requests in one: `POST /$batch` (<https://learn.microsoft.com/graph/json-batching>).
//!
//! A batch holds at most twenty requests and answers `200` whatever became of them: each has a
//! status, headers and a body of its own, and comes back in any order. So each is judged by itself,
//! with the rules of every other request: a throttled one waits out its own `Retry-After` and goes
//! again ("you might retry all the failed requests in a new batch after the longest `retry-after`
//! value", <https://learn.microsoft.com/graph/throttling>), a refused token is replaced once, and
//! one that must not be done twice is never sent again when its outcome is in doubt.
//!
//! **Concurrency.** Microsoft Graph runs the requests of a batch up to four at a time, which is all
//! a mailbox may have, so a batch takes that many of the mailbox's slots, and batches go one after
//! the other. While a download holds
//! some of them for as long as its file is large, a batch is made small enough for the rest
//! instead of waiting for the file (and everything else behind the batch).
//!
//! **Order.** The requests of one batch run side by side. Two that concern the same thing (their
//! [`Part::lane`]) are never in one batch; the later one goes after the earlier one is done, and not
//! at all when that failed. [`GraphClient::in_turn`] is the other kind of batch: a few requests that
//! Graph itself runs one after the other, each only if the one before was done.

use std::collections::{HashMap, HashSet, VecDeque};
use std::time::SystemTime;

use reqwest::StatusCode;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde_json::{Value, json};
use tokio::sync::SemaphorePermit;
use tokio::time::Instant;

use crate::challenge;
use crate::client::{Call, GraphClient, Repeat};
use crate::error::{GraphError, ServiceError};
use crate::retry;
use crate::tokens::AccessTokens;

/// The most requests in one batch.
pub(crate) const MAX_PARTS: usize = 20;
/// The most requests of one batch Microsoft Graph runs at a time.
const PARALLEL_PARTS: usize = 4;

/// One request of a batch.
pub(crate) struct Part<'a> {
    /// What it concerns: requests with the same lane run one after the other, in their order.
    pub(crate) lane: &'a str,
    pub(crate) method: &'static str,
    /// Relative to the service: `/me/…`.
    pub(crate) url: String,
    /// The value of its `Prefer` header.
    pub(crate) prefer: &'static str,
    pub(crate) body: Option<Value>,
    pub(crate) repeat: Repeat,
}

/// What became of one request.
#[derive(Debug)]
pub(crate) enum PartOutcome {
    /// Done, with the body of its answer (null when it has none).
    Done(Value),
    /// Refused, or its outcome is unknown.
    Failed(GraphError),
    /// Not known to have been done, and asking again does no harm: never sent, or turned away.
    Pending,
    /// Never sent, because an earlier request of its lane failed or is in doubt.
    Skipped,
}

impl<T: AccessTokens> GraphClient<T> {
    /// Sends `parts`, as many at a time as fit; the outcomes are in the order of `parts`.
    ///
    /// The error is what ended the run early (no connection, a long throttling, a refused token):
    /// it concerns the mailbox, not one request, and what was not done by then is
    /// [`PartOutcome::Pending`].
    pub(crate) async fn batch(&self, parts: &[Part<'_>]) -> (Vec<PartOutcome>, Option<GraphError>) {
        let mut run = Run {
            parts,
            outcomes: parts.iter().map(|_| PartOutcome::Pending).collect(),
            attempts: vec![0; parts.len()],
            queue: (0..parts.len()).collect(),
            refreshed: false,
        };
        let stopped = loop {
            if run.queue.is_empty() {
                break None;
            }
            let round = self.batch_round(&mut run).await;
            run.skip_failed_lanes();
            if let Err(error) = round {
                break Some(error);
            }
        };
        (run.outcomes, stopped)
    }

    /// One batch: the next requests of the queue, and what their answers mean.
    async fn batch_round(&self, run: &mut Run<'_>) -> Result<(), GraphError> {
        let Ok(turn) = self.inner.batching.acquire().await else {
            unreachable!("the batches' semaphore is never closed")
        };
        let (room, downloads) = self.batch_room();
        let sent = run.next(room);
        let call = Call::post(self.inner.config.endpoint.batch(), run.repeat(&sent))
            .json(&run.request(&sent))
            .weight(sent.len().min(PARALLEL_PARTS));
        let answer = match self.call(&call).await {
            // It was done, as far as each request in it was; what became of them is lost.
            Ok(body) => parse_answer(&body.bytes)
                .map_err(|problem| call.failed(crate::client::unexpected(body.status, problem))),
            Err(error) => Err(error),
        };
        drop((downloads, turn));
        let mut answers = match answer {
            Ok(answers) => answers,
            Err(error) => return Err(run.lost(&sent, error)),
        };
        let mut wait = None;
        let mut again = Vec::new();
        let mut refused = None;
        for &index in &sent {
            let verdict = match answers.remove(&index) {
                Some(answer) => self.judge(answer, &run.parts[index], run.attempts[index]),
                None => Verdict::Outcome(PartOutcome::Failed(no_answer(run.parts[index].repeat))),
            };
            match verdict {
                Verdict::Outcome(outcome) => run.outcomes[index] = outcome,
                Verdict::Again(asked) => {
                    wait = wait.max(Some(asked));
                    run.attempts[index] += 1;
                    again.push(index);
                }
                Verdict::Unauthorized { error, claims } => {
                    refused = Some(GraphError::Unauthorized { error, claims });
                    again.push(index);
                }
                Verdict::Stop(error) => {
                    // The rest of this batch is judged first: it was answered.
                    refused.get_or_insert(error);
                }
            }
        }
        // In front, in their order: whatever waits behind them in the same lane stays behind.
        for index in again.into_iter().rev() {
            run.queue.push_front(index);
        }
        match refused {
            Some(GraphError::Unauthorized {
                error,
                claims: None,
            }) if !run.refreshed => {
                tracing::debug!(%error, "Microsoft Graph refused the token inside a batch");
                run.refreshed = true;
                self.replace_token().await?;
            }
            Some(error) => return Err(error),
            None => {}
        }
        if let Some(wait) = wait {
            tokio::time::sleep(wait).await;
        }
        Ok(())
    }

    /// The token was refused inside a batch: the next request takes a new one.
    async fn replace_token(&self) -> Result<(), GraphError> {
        let token = self.inner.tokens.access_token().await?;
        self.inner.tokens.reject(&token).await;
        Ok(())
    }

    /// Sends `parts` (all of them [`Repeat::Checked`], twenty at most) as one batch in which each
    /// request runs after the one before it, and only if that was done. Sent once, and not after `latest`.
    ///
    /// The error is that of the first request that was not done, and then the last one was not done
    /// either, unless the error says that the answer was lost.
    pub(crate) async fn in_turn(
        &self,
        parts: &[Part<'_>],
        latest: Instant,
    ) -> Result<(), GraphError> {
        // Graph runs one of them at a time, so it counts as one.
        let call = Call::post(self.inner.config.endpoint.batch(), Repeat::Checked)
            .json(&request_in_turn(parts))
            .not_after(latest);
        let body = self.call(&call).await?;
        let mut answers = parse_answer(&body.bytes)
            .map_err(|problem| crate::client::unexpected(body.status, problem))?;
        let last = parts.len().saturating_sub(1);
        if answers
            .get(&last)
            .is_some_and(|answer| answer.status.is_success())
        {
            return Ok(());
        }
        for (index, part) in parts.iter().enumerate() {
            let Some(answer) = answers.remove(&index) else {
                return Err(no_answer(part.repeat));
            };
            match self.judge(answer, part, 0) {
                Verdict::Outcome(PartOutcome::Failed(error)) | Verdict::Stop(error) => {
                    return Err(error);
                }
                Verdict::Outcome(_) => {}
                Verdict::Unauthorized {
                    error,
                    claims: None,
                } => {
                    tracing::debug!(%error, "Microsoft Graph refused the token inside a batch");
                    self.replace_token().await?;
                    return Err(GraphError::CheckAgain);
                }
                Verdict::Unauthorized { error, claims } => {
                    return Err(GraphError::Unauthorized { error, claims });
                }
                // Not of a request that is sent once.
                Verdict::Again(_) => return Err(GraphError::CheckAgain),
            }
        }
        // Every request was done but, as the first look at its answer said, the last: not both.
        Err(no_answer(Repeat::Checked))
    }

    /// How many requests the next batch may hold, and, while no download runs, the hold that keeps
    /// one from starting before the batch has its slots.
    fn batch_room(&self) -> (usize, Option<SemaphorePermit<'_>>) {
        let downloads = self.inner.config.max_downloads();
        let all = u32::try_from(downloads).unwrap_or(u32::MAX);
        if let Ok(hold) = self.inner.downloads.try_acquire_many(all) {
            return (MAX_PARTS, Some(hold));
        }
        let free = self
            .inner
            .config
            .max_concurrent_requests
            .saturating_sub(downloads);
        (free.clamp(1, PARALLEL_PARTS), None)
    }

    /// What one answer of a batch means.
    fn judge(&self, answer: PartAnswer, part: &Part<'_>, attempts: u32) -> Verdict {
        let PartAnswer {
            status,
            headers,
            body,
        } = answer;
        if status.is_success() {
            return Verdict::Outcome(PartOutcome::Done(body));
        }
        let error = ServiceError::parse(status, body.to_string().as_bytes());
        if status == StatusCode::UNAUTHORIZED {
            return Verdict::Unauthorized {
                error,
                claims: challenge::claims(&headers),
            };
        }
        let asked = retry::retry_after(&headers, SystemTime::now());
        let error = GraphError::from_answer(error, false, asked);
        let in_doubt = part.repeat == Repeat::Never && retry::leaves_open(status);
        if !retry::is_retryable(status) && !in_doubt {
            return Verdict::Outcome(PartOutcome::Failed(error));
        }
        let policy = self.inner.config.retry;
        let backoff = policy.backoff(attempts, retry::jitter());
        let wait = asked.map_or(backoff, |asked| asked.max(backoff));
        let throttled = retry::is_throttling(status);
        if throttled || asked.is_some() {
            self.inner.limiter.pause(wait);
        }
        if in_doubt {
            return Verdict::Outcome(PartOutcome::Failed(GraphError::unknown(error)));
        }
        let last = part.repeat == Repeat::Checked || attempts >= policy.max_retries;
        if last || wait > policy.max_delay {
            // A mailbox that is held back is held back for the rest too; a server that fails one
            // request may do the others.
            return if throttled || asked.is_some() {
                Verdict::Stop(error)
            } else {
                Verdict::Outcome(PartOutcome::Failed(error))
            };
        }
        Verdict::Again(if asked.is_some() {
            retry::spread(wait, retry::jitter())
        } else {
            wait
        })
    }
}

/// What to do about one answer.
enum Verdict {
    Outcome(PartOutcome),
    /// Send it again after this wait.
    Again(std::time::Duration),
    Unauthorized {
        error: ServiceError,
        claims: Option<String>,
    },
    /// The mailbox has to wait longer than the client sits through.
    Stop(GraphError),
}

/// The requests on their way.
struct Run<'a> {
    parts: &'a [Part<'a>],
    outcomes: Vec<PartOutcome>,
    /// How many times each was turned away.
    attempts: Vec<u32>,
    queue: VecDeque<usize>,
    /// The token was replaced once.
    refreshed: bool,
}

impl Run<'_> {
    /// Takes up to `room` requests off the queue, stopping before one whose lane is taken.
    fn next(&mut self, room: usize) -> Vec<usize> {
        let mut lanes = HashSet::new();
        let mut taken = Vec::new();
        while taken.len() < room
            && let Some(&index) = self.queue.front()
            && lanes.insert(self.parts[index].lane)
        {
            self.queue.pop_front();
            taken.push(index);
        }
        taken
    }

    /// Takes what waits behind a failed request of its lane off the queue: "copy it, then delete it
    /// for good" must not delete what was not copied.
    fn skip_failed_lanes(&mut self) {
        let (parts, outcomes) = (self.parts, &mut self.outcomes);
        let failed: HashSet<&str> = parts
            .iter()
            .zip(outcomes.iter())
            .filter(|(_, outcome)| matches!(outcome, PartOutcome::Failed(_)))
            .map(|(part, _)| part.lane)
            .collect();
        if failed.is_empty() {
            return;
        }
        self.queue.retain(|&index| {
            let goes_on = !failed.contains(parts[index].lane);
            if !goes_on {
                outcomes[index] = PartOutcome::Skipped;
            }
            goes_on
        });
    }

    /// A batch may be sent again when each of its requests may.
    fn repeat(&self, sent: &[usize]) -> Repeat {
        if sent
            .iter()
            .any(|&index| self.parts[index].repeat != Repeat::Harmless)
        {
            Repeat::Never
        } else {
            Repeat::Harmless
        }
    }

    /// The JSON of a batch; each request's id is its place in `parts`.
    fn request(&self, sent: &[usize]) -> Value {
        let requests: Vec<Value> = sent
            .iter()
            .map(|&index| request(index, &self.parts[index]))
            .collect();
        json!({ "requests": requests })
    }

    /// The batch as a whole failed: what must not be done twice is in doubt when the batch is,
    /// everything else is still to do.
    fn lost(&mut self, sent: &[usize], error: GraphError) -> GraphError {
        let GraphError::OutcomeUnknown(cause) = error else {
            return error;
        };
        for &index in sent {
            if self.parts[index].repeat == Repeat::Never {
                self.outcomes[index] =
                    PartOutcome::Failed(GraphError::OutcomeUnknown(cause.clone()));
            }
        }
        GraphError::OutcomeUnknown(cause)
    }
}

/// One request in the JSON of a batch, under its number.
fn request(index: usize, part: &Part<'_>) -> Value {
    let mut headers = json!({ "Prefer": part.prefer });
    let mut request = json!({
        "id": index.to_string(),
        "method": part.method,
        "url": part.url,
    });
    if let Some(body) = &part.body {
        // "When the body is supplied, a Content-Type header must be included."
        headers["Content-Type"] = json!("application/json");
        request["body"] = body.clone();
    }
    request["headers"] = headers;
    request
}

/// The JSON of a batch in which each request depends on the one before it.
fn request_in_turn(parts: &[Part<'_>]) -> Value {
    let requests: Vec<Value> = parts
        .iter()
        .enumerate()
        .map(|(index, part)| {
            let mut request = request(index, part);
            if let Some(before) = index.checked_sub(1) {
                request["dependsOn"] = json!([before.to_string()]);
            }
            request
        })
        .collect();
    json!({ "requests": requests })
}

/// The error of a request the answer leaves out.
fn no_answer(repeat: Repeat) -> GraphError {
    let error = crate::client::unexpected(200, "the batch answer leaves out a request");
    match repeat {
        Repeat::Never => GraphError::unknown(error),
        Repeat::Harmless | Repeat::Checked => error,
    }
}

/// One answer of a batch.
#[derive(Debug)]
pub(crate) struct PartAnswer {
    pub(crate) status: StatusCode,
    /// The headers that decide what to do (`Retry-After`, `WWW-Authenticate`).
    pub(crate) headers: HeaderMap,
    pub(crate) body: Value,
}

/// Reads a batch answer: each request's answer under its number. One that cannot be read counts as
/// left out; of two with the same id the first counts.
pub(crate) fn parse_answer(body: &[u8]) -> Result<HashMap<usize, PartAnswer>, &'static str> {
    let mut answer: Value =
        serde_json::from_slice(body).map_err(|_| "the batch answer is not JSON")?;
    let Some(Value::Array(responses)) = answer.get_mut("responses").map(Value::take) else {
        return Err("the batch answer has no responses");
    };
    let mut answers = HashMap::new();
    for mut response in responses {
        let id = response
            .get("id")
            .and_then(Value::as_str)
            .and_then(|id| id.parse::<usize>().ok());
        let status = response
            .get("status")
            .and_then(Value::as_u64)
            .and_then(|status| u16::try_from(status).ok())
            .and_then(|status| StatusCode::from_u16(status).ok());
        let (Some(id), Some(status)) = (id, status) else {
            continue;
        };
        let headers = parse_headers(response.get("headers"));
        let body = response
            .get_mut("body")
            .map(Value::take)
            .unwrap_or_default();
        answers.entry(id).or_insert(PartAnswer {
            status,
            headers,
            body,
        });
    }
    Ok(answers)
}

/// The headers of one answer; those that are not text or not a header are left out.
fn parse_headers(headers: Option<&Value>) -> HeaderMap {
    let mut read = HeaderMap::new();
    for (name, value) in headers.and_then(Value::as_object).into_iter().flatten() {
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            _ => continue,
        };
        if let (Ok(name), Ok(value)) = (
            HeaderName::from_bytes(name.as_bytes()),
            HeaderValue::from_str(&text),
        ) {
            read.append(name, value);
        }
    }
    read
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn part(lane: &str, repeat: Repeat) -> Part<'_> {
        Part {
            lane,
            method: "POST",
            url: "/me/messages/x/move".into(),
            prefer: "IdType=\"ImmutableId\"",
            body: Some(json!({"destinationId": "archive"})),
            repeat,
        }
    }

    fn run<'a>(parts: &'a [Part<'a>]) -> Run<'a> {
        Run {
            parts,
            outcomes: parts.iter().map(|_| PartOutcome::Pending).collect(),
            attempts: vec![0; parts.len()],
            queue: (0..parts.len()).collect(),
            refreshed: false,
        }
    }

    #[test]
    fn answers_are_read_by_id_in_any_order() {
        let answers = parse_answer(
            br#"{"responses":[
                {"id":"1","status":429,"headers":{"retry-after":"7","X":["a"]},"body":{"error":{"code":"TooManyRequests"}}},
                {"id":"0","status":204},
                {"id":"0","status":500},
                {"id":"x","status":200},
                {"id":"3"},
                {"id":"4","status":99},
                {"id":"5","status":200,"headers":{"Retry-After":3,"bad header":"x"},"body":"aGk="},
                7
            ]}"#,
        )
        .unwrap();
        assert_eq!(answers.len(), 3);
        assert_eq!(answers[&0].status, StatusCode::NO_CONTENT);
        assert_eq!(answers[&0].body, Value::Null);
        assert_eq!(answers[&1].headers["Retry-After"], "7");
        assert_eq!(answers[&1].headers.len(), 1);
        assert_eq!(answers[&5].headers["retry-after"], "3");
        assert_eq!(answers[&5].body, json!("aGk="));
        for (body, problem) in [
            (&b"<html>"[..], "the batch answer is not JSON"),
            (b"{}", "the batch answer has no responses"),
            (br#"{"responses":{}}"#, "the batch answer has no responses"),
            (b"[]", "the batch answer has no responses"),
        ] {
            assert_eq!(parse_answer(body).err(), Some(problem));
        }
    }

    #[test]
    fn a_request_has_an_id_headers_and_its_body() {
        let mut bare = part("b", Repeat::Harmless);
        bare.body = None;
        let parts = [part("a", Repeat::Harmless), bare];
        assert_eq!(
            run(&parts).request(&[0, 1]),
            json!({"requests": [
                {
                    "id": "0", "method": "POST", "url": "/me/messages/x/move",
                    "headers": {"Prefer": "IdType=\"ImmutableId\"", "Content-Type": "application/json"},
                    "body": {"destinationId": "archive"}
                },
                {
                    "id": "1", "method": "POST", "url": "/me/messages/x/move",
                    "headers": {"Prefer": "IdType=\"ImmutableId\""}
                }
            ]})
        );
    }

    #[test]
    fn a_batch_repeats_only_when_all_of_it_may() {
        let parts = [
            part("a", Repeat::Harmless),
            part("b", Repeat::Never),
            part("c", Repeat::Harmless),
        ];
        let run = run(&parts);
        assert_eq!(run.repeat(&[0, 2]), Repeat::Harmless);
        assert_eq!(run.repeat(&[0, 1]), Repeat::Never);
    }

    proptest! {
        /// Whatever the lanes: every request is sent once, no batch has two of one lane, and each
        /// lane keeps its order.
        #[test]
        fn lanes_keep_their_order(lanes in prop::collection::vec("[a-d]", 0..60), room in 1_usize..=20) {
            let parts: Vec<Part<'_>> = lanes.iter().map(|lane| part(lane, Repeat::Harmless)).collect();
            let mut run = run(&parts);
            let mut sent = Vec::new();
            while !run.queue.is_empty() {
                let batch = run.next(room);
                prop_assert!(!batch.is_empty() && batch.len() <= room);
                let distinct: HashSet<_> = batch.iter().map(|&index| parts[index].lane).collect();
                prop_assert_eq!(distinct.len(), batch.len());
                sent.extend(batch);
            }
            prop_assert_eq!(sent, (0..parts.len()).collect::<Vec<_>>());
        }

        #[test]
        fn any_answer_is_read_or_refused(body in prop::collection::vec(any::<u8>(), 0..300)) {
            let _ = parse_answer(&body);
        }
    }
}
