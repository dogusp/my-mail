//! Sending a whole message to Gmail: a resumable upload.
//!
//! <https://developers.google.com/workspace/gmail/api/guides/uploads>: a first request says what is
//! coming and gets the address of a session (`Location`); the message follows in pieces of a
//! multiple of 256 KiB, each but the last answered with `308` and how much arrived; the last one is
//! answered with the draft or message. After a lost answer the session itself says how far it got,
//! or that everything arrived. So the one thing that must not happen twice (making a draft, putting
//! a message in) does not: the session makes one, and only a session that is lost after its last
//! piece leaves the outcome open.
//!
//! Every message goes this way, also a small one: it is one request more, and Gmail's other ways
//! have no answer to "did it arrive?".
//!
//! What replaces a draft's content has no condition at Gmail. So the draft is looked at once more before its last piece, unless that is the
//! first request after the session began.
//!
//! The session's address is a secret of its own. No access token is sent to it, as in Google's
//! examples, and it is never logged.

use std::fmt;
use std::io::SeekFrom;
use std::time::Duration;

use bytes::Bytes;
use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE, HeaderMap, HeaderValue, LOCATION, RANGE};
use reqwest::{Method, StatusCode};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncSeek, AsyncSeekExt as _};
use url::Url;

use crate::client::{
    Answer, Call, Failure, GmailClient, Repeat, read_body, transport_error, unexpected,
};
use crate::drafts::Draft;
use crate::error::GmailError;
use crate::tokens::AccessTokens;

/// The largest draft and sent message (`maxSize` of `drafts.create`, `drafts.update` and
/// `drafts.send`).
pub const MAX_DRAFT_BYTES: u64 = 36_700_160;
/// The largest message put in (`maxSize` of `messages.insert` and `messages.import`).
pub const MAX_INSERT_BYTES: u64 = 157_286_400;
/// "Create chunks in multiples of 256 KB."
const PIECE_UNIT: u64 = 256 * 1024;
/// One piece: large enough that a usual message is one.
const PIECE: u64 = 32 * PIECE_UNIT;
/// The largest answer to a piece: a draft or message without content.
const MAX_ANSWER_BYTES: usize = 1024 * 1024;
/// How often a lost session is begun again.
const MAX_SESSIONS: u32 = 3;

/// A message that is read as it is needed, such as a file. A piece that got lost is read again.
pub trait MessageFile: AsyncRead + AsyncSeek + Send + Unpin {}

impl<T: AsyncRead + AsyncSeek + Send + Unpin> MessageFile for T {}

/// Where the message is.
pub(crate) enum Content<'a> {
    /// In memory.
    Here(Bytes),
    /// In a file, with its size.
    File(&'a mut dyn MessageFile, u64),
}

impl Content<'_> {
    fn size(&self) -> u64 {
        match self {
            Self::Here(bytes) => bytes.len() as u64,
            Self::File(_, size) => *size,
        }
    }

    /// The bytes from `start` to `end`.
    async fn piece(&mut self, start: u64, end: u64) -> Result<Bytes, GmailError> {
        match self {
            Self::Here(bytes) => {
                let index = |at: u64| usize::try_from(at).unwrap_or(usize::MAX);
                Ok(bytes.slice(index(start)..index(end)))
            }
            Self::File(file, _) => {
                let mut piece = Vec::with_capacity(usize::try_from(end - start).unwrap_or(0));
                file.seek(SeekFrom::Start(start))
                    .await
                    .map_err(GmailError::Source)?;
                (&mut **file)
                    .take(end - start)
                    .read_to_end(&mut piece)
                    .await
                    .map_err(GmailError::Source)?;
                if piece.len() as u64 == end - start {
                    Ok(piece.into())
                } else {
                    // Shorter than it was said to be: what Google has of it is never finished.
                    Err(GmailError::Source(std::io::ErrorKind::UnexpectedEof.into()))
                }
            }
        }
    }
}

/// The address of a session. Whoever has it can write to it.
struct Session(Url);

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Session([redacted])")
    }
}

/// How a session stands.
enum Standing {
    /// So many bytes arrived; the rest is still to come.
    Has(u64),
    /// Everything arrived, and this came of it.
    Done(Answer),
    /// It does not exist any more.
    Lost(GmailError),
}

/// What to upload and for what.
pub(crate) struct Upload<'a> {
    pub(crate) method: Method,
    /// An address of [`GmailEndpoint::upload`](crate::GmailEndpoint).
    pub(crate) url: Url,
    /// What is said beside the message: labels, the conversation.
    pub(crate) about: Value,
    pub(crate) limit: u64,
    /// Whether it may be done twice: replacing a draft's content may, making one may not.
    pub(crate) repeat: Repeat,
    pub(crate) units: u32,
    /// The draft whose content it replaces, as it was seen right before. The last piece does that, and it can come long after.
    pub(crate) last_seen: Option<&'a Draft>,
    /// Told how many bytes arrived, after each piece.
    pub(crate) progress: &'a (dyn Fn(u64) + Send + Sync),
}

/// The error an upload ends in: in doubt when the message may be there. Also one that may be repeated: whoever takes it for not done would
/// take their own message for somebody else's.
fn ends(error: GmailError, in_doubt: bool) -> GmailError {
    if in_doubt && !matches!(error, GmailError::OutcomeUnknown(_)) {
        GmailError::unknown(error)
    } else {
        error
    }
}

impl<T: AccessTokens> GmailClient<T> {
    /// Uploads a message (RFC 5322) and reads what came of it with `parse`.
    pub(crate) async fn upload<R>(
        &self,
        upload: &Upload<'_>,
        mut message: Content<'_>,
        parse: impl FnOnce(&Value) -> Result<R, &'static str>,
    ) -> Result<R, GmailError> {
        let size = message.size();
        if size == 0 {
            return Err(GmailError::InvalidInput("an empty message"));
        }
        if size > upload.limit {
            return Err(GmailError::MessageTooLarge {
                size,
                limit: upload.limit,
            });
        }
        let mut sessions = 0;
        loop {
            let session = self.begin(upload, size).await?;
            sessions += 1;
            let is_first = sessions == 1;
            let filled = self.fill(upload, &mut message, &session, size, is_first);
            match filled.await? {
                Ok(answer) => return answer.read(parse).map_err(|error| ends(error, true)),
                Err(lost) if sessions >= MAX_SESSIONS => return Err(lost),
                Err(_) => tracing::debug!("the upload's session is gone; beginning another"),
            }
        }
    }

    /// Opens a session. That makes nothing yet, so it may be repeated.
    async fn begin(&self, upload: &Upload<'_>, size: u64) -> Result<Session, GmailError> {
        let call = if upload.method == Method::PUT {
            Call::put(upload.url.clone(), upload.units)
        } else {
            Call::post(upload.url.clone(), Repeat::Harmless, upload.units)
        };
        let call = call
            .json(&upload.about)
            .header(
                "x-upload-content-type",
                HeaderValue::from_static("message/rfc822"),
            )
            .header("x-upload-content-length", HeaderValue::from(size));
        let headers = self.headers(&call).await?;
        let session = headers
            .get(LOCATION)
            .and_then(|link| link.to_str().ok())
            .and_then(|link| Url::parse(link).ok())
            .ok_or_else(|| unexpected(200, "the upload has no address"))?;
        if !self.inner.config.endpoint.owns_upload(&session) {
            return Err(GmailError::ForeignLink);
        }
        Ok(Session(session))
    }

    /// Sends the message to a session. The inner error is a session that was lost while nothing can
    /// have come of it.
    async fn fill(
        &self,
        upload: &Upload<'_>,
        message: &mut Content<'_>,
        session: &Session,
        size: u64,
        mut was_just_seen: bool,
    ) -> Result<Result<Answer, GmailError>, GmailError> {
        let (mut arrived, mut most, mut retry) = (0, 0, 0);
        // The last piece left and nobody said what became of it.
        let mut in_doubt = false;
        loop {
            let end = (arrived + PIECE).min(size);
            if let Some(draft) = upload.last_seen
                && !was_just_seen
                && (arrived < size && end == size)
            {
                // The session has done nothing yet: whatever is in the draft now is not from this piece.
                self.is_still(draft)
                    .await
                    .map_err(|error| ends(error, in_doubt))?;
            }
            was_just_seen = false;
            let sent = if arrived < size {
                self.piece(message, session, arrived, end, size).await
            } else {
                self.standing(session, size).await
            };
            in_doubt |= end == size && sent.as_ref().is_err_and(leaves_open);
            let mut standing = sent;
            loop {
                // It has every byte and does not say what it made of them: that is open too.
                in_doubt |= matches!(standing, Ok(Standing::Has(now)) if now == size);
                let failed = match standing {
                    Ok(Standing::Done(answer)) => {
                        (upload.progress)(size);
                        return Ok(Ok(answer));
                    }
                    Ok(Standing::Has(now)) if now > most => {
                        (arrived, most, retry) = (now, now, 0);
                        (upload.progress)(arrived);
                        break;
                    }
                    // Nothing more than before: it counts as failed, or this would never end.
                    Ok(Standing::Has(now)) => {
                        arrived = now;
                        let failed = unexpected(308, "a piece of the upload did not arrive");
                        self.wait(failed, retry)
                            .await
                            .map_err(|error| ends(error, in_doubt))?;
                        retry += 1;
                        break;
                    }
                    Ok(Standing::Lost(lost)) if in_doubt && upload.repeat == Repeat::Never => {
                        return Err(ends(lost, true));
                    }
                    Ok(Standing::Lost(lost)) => return Ok(Err(lost)),
                    Err(failed) => failed,
                };
                self.wait(failed, retry)
                    .await
                    .map_err(|error| ends(error, in_doubt))?;
                retry += 1;
                // How far did it get? The session knows, and asking changes nothing.
                standing = self.standing(session, size).await;
                if let Ok(Standing::Has(now)) = standing
                    && now <= most
                {
                    arrived = now;
                    break;
                }
            }
        }
    }

    /// Waits before a session is asked again after `failed`; gives `failed` back when it is final.
    pub(crate) async fn wait(&self, failed: GmailError, retry: u32) -> Result<(), GmailError> {
        let policy = self.inner.config.retry;
        let passing = matches!(
            failed,
            GmailError::Offline(_)
                | GmailError::Network(_)
                | GmailError::Timeout
                | GmailError::Throttled { .. }
                | GmailError::ServiceUnavailable { .. }
                | GmailError::UnexpectedResponse { status: 308, .. }
        );
        let backoff = policy.backoff(retry, my_mail_web::Jitter::Longer);
        let wait = failed
            .retry_after()
            .map_or(backoff, |asked| asked.max(backoff));
        if matches!(failed, GmailError::Throttled { .. }) {
            self.inner.limiter.pause(wait);
        }
        if !passing || retry >= policy.max_retries || wait > policy.max_delay {
            return Err(failed);
        }
        tokio::time::sleep(wait).await;
        Ok(())
    }

    async fn piece(
        &self,
        message: &mut Content<'_>,
        session: &Session,
        start: u64,
        end: u64,
        size: u64,
    ) -> Result<Standing, GmailError> {
        let bytes = message.piece(start, end).await?;
        let range = format!("bytes {start}-{}/{size}", end - 1);
        self.put(
            session,
            bytes,
            &range,
            size,
            self.inner.config.upload_timeout,
        )
        .await
    }

    /// Asks a session how much it has.
    async fn standing(&self, session: &Session, size: u64) -> Result<Standing, GmailError> {
        let range = format!("bytes */{size}");
        self.put(
            session,
            Bytes::new(),
            &range,
            size,
            self.inner.config.request_timeout,
        )
        .await
    }

    async fn put(
        &self,
        session: &Session,
        bytes: Bytes,
        range: &str,
        size: u64,
        limit: Duration,
    ) -> Result<Standing, GmailError> {
        let _slot = self
            .inner
            .limiter
            .slot(self.inner.config.retry.max_delay)
            .await
            .map_err(|retry_after| GmailError::Paused { retry_after })?;
        #[cfg(feature = "test-endpoints")]
        my_mail_auth::guard::local_only(&session.0);
        let response = self
            .inner
            .http
            .put(session.0.clone())
            .header(CONTENT_LENGTH, bytes.len())
            .header(CONTENT_RANGE, range)
            .timeout(limit)
            .body(bytes)
            .send()
            .await
            .map_err(transport_error)?;
        let status = response.status();
        if status == StatusCode::PERMANENT_REDIRECT {
            return has(response.headers(), size).map(Standing::Has);
        }
        if status.is_success() {
            let body = read_body(response, MAX_ANSWER_BYTES).await?;
            // What came of it is there, whatever this says; asked again, the session tells it once
            // more.
            let value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            return Ok(Standing::Done(Answer {
                status: status.as_u16(),
                value,
            }));
        }
        let Failure { error, retry_after } = Failure::read(response).await;
        match status {
            StatusCode::NOT_FOUND | StatusCode::GONE => {
                Ok(Standing::Lost(GmailError::from_answer(error, retry_after)))
            }
            // No token was sent, so none was refused: signing in again would not help.
            StatusCode::UNAUTHORIZED => Err(GmailError::AccessDenied(error)),
            _ => Err(GmailError::from_answer(error, retry_after)),
        }
    }
}

/// Whether a piece that failed so may have arrived all the same.
fn leaves_open(failed: &GmailError) -> bool {
    matches!(
        failed,
        GmailError::Network(_)
            | GmailError::Timeout
            | GmailError::Decode(_)
            | GmailError::ServiceUnavailable { .. }
            | GmailError::UnexpectedResponse { .. }
    )
}

/// How much a session has, by the `Range` of its `308`: `bytes=0-42`, or `0-42` as one of Google's
/// examples writes it; without one, nothing.
fn has(headers: &HeaderMap, size: u64) -> Result<u64, GmailError> {
    let Some(range) = headers.get(RANGE) else {
        return Ok(0);
    };
    range
        .to_str()
        .ok()
        .map(|range| range.trim().trim_start_matches("bytes=").trim())
        .and_then(|range| range.strip_prefix("0-"))
        .and_then(|last| last.parse::<u64>().ok())
        .and_then(|last| last.checked_add(1))
        .filter(|has| *has <= size)
        .ok_or_else(|| unexpected(308, "the upload does not say how much arrived"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_says_how_much_it_has() {
        let with = |range: &str| {
            let mut headers = HeaderMap::new();
            headers.insert(RANGE, HeaderValue::from_str(range).unwrap());
            has(&headers, 100).ok()
        };
        assert_eq!(has(&HeaderMap::new(), 100).unwrap(), 0);
        assert_eq!(with("bytes=0-42"), Some(43));
        assert_eq!(with("0-42"), Some(43));
        assert_eq!(with("bytes=0-99"), Some(100));
        for bad in [
            "bytes=0-100",
            "bytes=1-5",
            "bytes=0-",
            "x",
            "0-99999999999999999999999",
        ] {
            assert_eq!(with(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_session_is_never_shown() {
        let session = Session(Url::parse("https://gmail.example/upload?upload_id=secret").unwrap());
        assert_eq!(format!("{session:?}"), "Session([redacted])");
    }
}
