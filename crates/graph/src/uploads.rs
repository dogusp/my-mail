//! Attaching files to a draft or an event: small ones in one request, larger ones in an upload session.
//!
//! Microsoft's pages, read 2026-12-22: `message-post-attachments` (under 3 MB),
//! `attachment-createuploadsession` and "Attach large files to Outlook messages" (3 MB to 150 MB),
//! `attachment-delete`.
//!
//! **The two ways.** "Under 3 MB" is a single `POST` with the file as base64; from there on a
//! session is opened and the file goes up in ranges, in order, each answered with where the next
//! one begins (`nextExpectedRanges`). Microsoft does not say whether its MB are 1000² or 1024²
//! bytes; a file between the two is offered to a session first and sent in one request when Graph
//! says it is too small for one (`ErrorAttachmentSizeShouldNotBeLessThanMinimumSize`).
//!
//! **The session's address** is on another server (`outlook.office.com`) and carries its own
//! authorisation: whoever has it can write to the draft until it expires. So the access token is
//! never sent there, the address is only ever used over HTTPS, and it is kept in memory: never
//! logged, shown or stored. An upload therefore resumes as long as its [`AttachmentUpload`] lives
//! and starts over after a restart of the app.
//!
//! **A lost answer.** A range sent twice is harmless: the server says what it still expects. The
//! last range (and the single `POST`) makes the attachment: when its answer is lost and the server
//! does not confirm it, the outcome is unknown, and the draft's attachments say
//! ([`GraphClient::attachments`]).
//!
//! **Which attachment it became.** The single `POST` answers with the attachment. The last range only
//! has an address with an id in it (`Location`), made by another server, and nothing says that this id
//! has the form the message's list gives. It is good for removing what was just attached and is not
//! handed out; the list says.

use std::fmt;
use std::future::Future;
use std::io::{Error as IoError, ErrorKind as IoErrorKind, SeekFrom};
use std::pin::{Pin, pin};
use std::sync::Arc;
use std::task::{Context, Poll, ready};
use std::time::SystemTime;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use bytes::Bytes;
use reqwest::header::{ACCEPT, CONTENT_RANGE, CONTENT_TYPE, HeaderMap, LOCATION};
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncSeek, AsyncSeekExt as _};
use url::Url;

use crate::attachments::AttachmentId;
use crate::calendar::EventId;
use crate::client::{
    Call, GraphClient, IMMUTABLE_IDS, MAX_ERROR_BODY_BYTES, Repeat, read_body, transport_error,
    unexpected,
};
use crate::drafts::{SendState, in_doubt};
use crate::error::{ErrorKind, GraphError, ServiceError};
use crate::messages::MessageId;
use crate::retry;
use crate::text;
use crate::tokens::AccessTokens;

/// The largest file Outlook takes, in bytes: "up to 150 MB". The mailbox's own limit for a whole
/// message is usually lower (35 MB unless an administrator changed it) and only the server knows
/// it: [`GraphError::TooLarge`].
pub const MAX_ATTACHMENT_BYTES: u64 = 150 * 1024 * 1024;
/// Below this a file goes in one request, whichever MB Microsoft means.
const SINGLE_REQUEST_BELOW: u64 = 3_000_000;
/// From this on it never does.
const SESSION_FROM: u64 = 3 * 1024 * 1024;
/// The size of a range: the size of Microsoft's example. "Up to 4 MB each time"; smaller ones cost
/// little and lose less when a connection breaks.
const RANGE_BYTES: u64 = 2 * 1024 * 1024;
/// How often a session that ended early is opened again for one upload.
const MAX_SESSIONS: u32 = 3;
/// The longest name of a file sent, in characters.
const MAX_NAME_CHARS: usize = 255;
/// The longest content id or media type sent.
const MAX_HEADER_LEN: usize = 255;
/// Graph's answer to a session for a file that is too small for one.
const TOO_SMALL_FOR_A_SESSION: &str = "ErrorAttachmentSizeShouldNotBeLessThanMinimumSize";

/// A file to attach. `Debug` does not show its name.
#[derive(Clone, PartialEq, Eq)]
pub struct NewAttachment {
    /// The name the recipients see.
    pub name: String,
    /// Its media type (`application/pdf`), when known.
    pub media_type: Option<String>,
    /// Its size in bytes, exactly.
    pub size: u64,
    /// For a picture in the text: the id the body refers to it by (`<img src="cid:…">`), without
    /// the angle brackets.
    pub content_id: Option<String>,
}

impl fmt::Debug for NewAttachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewAttachment")
            .field("media_type", &self.media_type)
            .field("size", &self.size)
            .field("inline", &self.content_id.is_some())
            .finish_non_exhaustive()
    }
}

/// What a file is attached to.
#[derive(Debug, Clone)]
enum Target {
    /// A message, as long as it is a draft.
    Draft(MessageId),
    /// An event of the user's own mailbox.
    Event(EventId),
}

impl Target {
    /// Where its attachments are, under `/me`.
    fn path<'a>(&'a self, rest: Option<&'a str>) -> impl Iterator<Item = &'a str> {
        let (kind, id) = match self {
            Self::Draft(message) => ("messages", message.as_str()),
            Self::Event(event) => ("events", event.as_str()),
        };
        [kind, id, "attachments"].into_iter().chain(rest)
    }
}

/// One file on its way to one draft, or to one event. Keep it when [`GraphClient::attach`] fails for lack of a
/// connection, and call that again with it: it goes on where it stopped.
#[derive(Debug)]
pub struct AttachmentUpload {
    to: Target,
    file: NewAttachment,
    session: Option<UploadSession>,
    /// How many sessions were opened.
    sessions: u32,
    /// Why nobody knows whether the file is attached: what makes the attachment was sent, and no
    /// answer says what became of it.
    doubt: Option<Arc<GraphError>>,
    /// An attachment of a cancelled upload that could not be removed.
    leftover: Option<AttachmentId>,
}

impl AttachmentUpload {
    /// A file for a draft; nothing is sent yet.
    ///
    /// # Errors
    ///
    /// [`GraphError::AttachmentTooLarge`] over [`MAX_ATTACHMENT_BYTES`];
    /// [`GraphError::InvalidInput`] without a name or with an unusable content id. A media type
    /// that is none is left out.
    pub fn new(draft: MessageId, file: NewAttachment) -> Result<Self, GraphError> {
        Self::to(Target::Draft(draft), file)
    }

    /// A file for an event of the user's own mailbox; nothing is sent yet. (Outlook opens no upload session
    /// for an event in somebody else's: a known issue of Microsoft Graph.)
    ///
    /// Attaching tells nobody. The invited get the file with the next change of the event
    /// ([`EventDraft::without_people`](crate::EventDraft::without_people) says how to send it with the
    /// invitation).
    ///
    /// # Errors
    ///
    /// As [`AttachmentUpload::new`].
    pub fn for_event(event: EventId, file: NewAttachment) -> Result<Self, GraphError> {
        Self::to(Target::Event(event), file)
    }

    fn to(to: Target, file: NewAttachment) -> Result<Self, GraphError> {
        Ok(Self {
            to,
            file: checked(file)?,
            session: None,
            sessions: 0,
            doubt: None,
            leftover: None,
        })
    }

    /// The file.
    #[must_use]
    pub fn file(&self) -> &NewAttachment {
        &self.file
    }

    /// How many of its bytes the server has.
    #[must_use]
    pub fn sent(&self) -> u64 {
        self.session.as_ref().map_or(0, |session| session.next)
    }

    /// The attachment a cancelled upload left behind, because removing it failed. Remove it
    /// ([`GraphClient::remove_attachment`]); calling [`GraphClient::attach`] again does that first.
    #[must_use]
    pub fn leftover(&self) -> Option<&AttachmentId> {
        self.leftover.as_ref()
    }

    /// Says that the file is not attached to the draft, as [`GraphClient::attachments`] told after
    /// a [`GraphError::OutcomeUnknown`]: the next [`GraphClient::attach`] starts from the beginning.
    /// Without it, that would refuse to send a file that may be there already.
    pub fn is_not_attached(&mut self) {
        self.session = None;
        self.sessions = 0;
        self.doubt = None;
        self.leftover = None;
    }

    /// The error of an upload that is cancelled now: nothing is attached, or nobody knows.
    fn cancelled(&self) -> GraphError {
        match &self.doubt {
            Some(cause) => GraphError::OutcomeUnknown(Arc::clone(cause)),
            None => GraphError::Cancelled,
        }
    }
}

/// The caller's wish to cancel, which may be asked for again after it ended.
struct Cancel<'a, F> {
    wish: Pin<&'a mut F>,
    ended: bool,
}

impl<F: Future<Output = ()>> Future for Cancel<'_, F> {
    type Output = ();

    fn poll(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if !self.ended {
            ready!(self.wish.as_mut().poll(context));
            self.ended = true;
        }
        Poll::Ready(())
    }
}

impl<F: Future<Output = ()>> Cancel<'_, F> {
    /// Whether it ended by now.
    async fn is_wished(&mut self) -> bool {
        tokio::select! {
            biased;
            () = self => true,
            () = std::future::ready(()) => false,
        }
    }
}

/// An open upload session.
struct UploadSession {
    url: Url,
    /// The first byte the server does not have.
    next: u64,
}

impl fmt::Debug for UploadSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UploadSession")
            .field("url", &"[redacted]")
            .field("next", &self.next)
            .finish()
    }
}

/// What the answer to one range says.
#[derive(Debug, PartialEq, Eq)]
enum RangeAnswer {
    /// The next range begins here.
    Next(u64),
    /// That was the last: the file is attached.
    Attached(Option<AttachmentId>),
}

impl<T: AccessTokens> GraphClient<T> {
    /// Attaches a file to its draft or its event, reading it from `source`, and returns the attachment's id
    /// as [`GraphClient::attachments`] gives it, or `None` when that list has to be asked: a file
    /// that went up in ranges is attached under an id that may be written in another form.
    ///
    /// `progress` is told how many bytes the server has, after each range. When `cancel` ends, so
    /// does the upload: the session is deleted, and an attachment that was made in that moment is
    /// removed again. One that ended before the start sends nothing.
    ///
    /// A file goes only to a draft: that it still is one is asked right before each request that makes the
    /// attachment, and before an upload session is opened.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`]: [`GraphError::Cancelled`]; [`GraphError::NotADraft`] when the message was sent
    /// or deleted meanwhile and the file is not attached; [`GraphError::TooLarge`] when the mailbox
    /// takes less; [`GraphError::AttachmentRead`] when the file cannot be read or is not
    /// [`NewAttachment::size`] bytes long; [`GraphError::OutcomeUnknown`] when nobody knows
    /// whether it is attached: ask [`GraphClient::attachments`], and say so when it is not
    /// ([`AttachmentUpload::is_not_attached`]); until then a file that may be attached is not sent
    /// again, and calling this ends the same way unless the server can still tell. After a
    /// connection problem, call this again with the same `upload` to go on.
    pub async fn attach<S>(
        &self,
        upload: &mut AttachmentUpload,
        source: &mut S,
        mut progress: impl FnMut(u64) + Send,
        cancel: impl Future<Output = ()> + Send,
    ) -> Result<Option<AttachmentId>, GraphError>
    where
        S: AsyncRead + AsyncSeek + Unpin + Send,
    {
        let mut cancel = Cancel {
            wish: pin!(cancel),
            ended: false,
        };
        if let Some(id) = upload.leftover.clone() {
            self.clean_up(upload, id).await?;
            upload.is_not_attached();
        }
        if cancel.is_wished().await {
            let error = upload.cancelled();
            if matches!(error, GraphError::Cancelled) {
                self.close_session(upload).await;
            }
            return Err(error);
        }
        let size = upload.file.size;
        if let Some(cause) = &upload.doubt
            && upload.session.is_none()
        {
            // Only an open session could still tell.
            return Err(GraphError::OutcomeUnknown(Arc::clone(cause)));
        }
        if size >= SINGLE_REQUEST_BELOW {
            loop {
                if upload.session.is_none() {
                    // A session opened and not used expires by itself.
                    let opening = async {
                        self.still_takes_files(&upload.to).await?;
                        self.open_session(&upload.to, &upload.file).await
                    };
                    let opened = tokio::select! {
                        biased;
                        () = &mut cancel => return Err(GraphError::Cancelled),
                        opened = opening => opened,
                    };
                    match opened {
                        Ok(session) => {
                            upload.session = Some(session);
                            upload.sessions += 1;
                        }
                        Err(error) if size < SESSION_FROM && is_too_small(&error) => break,
                        Err(error) => return Err(error),
                    }
                }
                match self
                    .upload_ranges(upload, source, &mut progress, &mut cancel)
                    .await?
                {
                    // Its id is one of the other server's.
                    Some(_) => return Ok(None),
                    // The session ended early (it expires): another one, from the start.
                    None => upload.session = None,
                }
            }
        }
        let content = read_range(source, 0, size, size).await?;
        let mut body = json!({
            "@odata.type": "#microsoft.graph.fileAttachment",
            "name": upload.file.name,
            "contentBytes": BASE64.encode(&content),
        });
        describe(&upload.file, &mut body);
        self.still_takes_files(&upload.to).await?;
        // Once, and right after that look. Turned away, it is looked at again before the next attempt.
        let call = Call::post(self.me(upload.to.path(None)), Repeat::Checked)
            .prefer(IMMUTABLE_IDS)
            .json(&body)
            .upload();
        let attached = async {
            let answer = self.answer(&call, |attachment| {
                attachment
                    .get("id")
                    .and_then(Value::as_str)
                    .and_then(AttachmentId::from_stored)
                    .map(|id| RangeAnswer::Attached(Some(id)))
                    .ok_or("the attachment in the answer has no usable id")
            });
            answer.await.map_err(in_doubt)
        };
        match self.make(upload, attached, &mut cancel).await? {
            RangeAnswer::Attached(id) => {
                progress(size);
                Ok(id)
            }
            RangeAnswer::Next(_) => Err(unexpected(200, "the file is not attached")),
        }
    }

    /// Removes an attachment from a draft. One that is gone already is no error. That the message still is
    /// a draft is asked right before.
    ///
    /// # Errors
    ///
    /// Any [`GraphError`] but "not found"; [`GraphError::NotADraft`] when the message was sent or deleted
    /// meanwhile. It is asked for once; asking again looks again.
    pub async fn remove_attachment(
        &self,
        draft: &MessageId,
        attachment: &AttachmentId,
    ) -> Result<(), GraphError> {
        self.still_a_draft(draft).await?;
        self.gone(
            &Call::delete_checked(self.me([
                "messages",
                draft.as_str(),
                "attachments",
                attachment.as_str(),
            ]))
            .prefer(IMMUTABLE_IDS),
        )
        .await
    }

    /// [`GraphError::NotADraft`] when `message` is none at this moment.
    async fn still_a_draft(&self, message: &MessageId) -> Result<(), GraphError> {
        match self.send_state(message).await? {
            SendState::StillDraft => Ok(()),
            SendState::Sent | SendState::Gone => Err(GraphError::NotADraft),
        }
    }

    /// A file goes only to a draft. An event takes files at any time.
    async fn still_takes_files(&self, to: &Target) -> Result<(), GraphError> {
        match to {
            Target::Draft(message) => self.still_a_draft(message).await,
            Target::Event(_) => Ok(()),
        }
    }

    /// Runs the step that makes the attachment, to its end even when `cancel` ends meanwhile: cut
    /// off in the middle, nobody would know whether the file is attached. When it was cancelled,
    /// the attachment is removed again.
    ///
    /// The upload is in doubt while the step runs, so that a caller who drops the whole upload in
    /// that moment does not attach the file twice either; afterwards as the answer says.
    async fn make(
        &self,
        upload: &mut AttachmentUpload,
        step: impl Future<Output = Result<RangeAnswer, GraphError>> + Send,
        cancel: &mut Cancel<'_, impl Future<Output = ()> + Send>,
    ) -> Result<RangeAnswer, GraphError> {
        if cancel.is_wished().await {
            return Err(upload.cancelled());
        }
        upload
            .doubt
            .get_or_insert_with(|| Arc::new(GraphError::Cancelled));
        let mut step = pin!(step);
        let answered = tokio::select! {
            biased;
            answer = &mut step => Some(answer),
            () = &mut *cancel => None,
        };
        let cancelled = answered.is_none();
        let answer = match answered {
            Some(answer) => answer,
            None => step.await,
        };
        upload.doubt = match &answer {
            Err(GraphError::OutcomeUnknown(cause)) => Some(Arc::clone(cause)),
            _ => None,
        };
        if !cancelled {
            return answer;
        }
        match answer {
            Ok(RangeAnswer::Attached(Some(id))) => {
                self.clean_up(upload, id).await?;
                Err(GraphError::Cancelled)
            }
            // Attached, and the server did not say as what.
            Ok(RangeAnswer::Attached(None)) => {
                let cause = Arc::new(GraphError::Cancelled);
                upload.doubt = Some(Arc::clone(&cause));
                Err(GraphError::OutcomeUnknown(cause))
            }
            Err(error @ GraphError::OutcomeUnknown(_)) => Err(error),
            Ok(RangeAnswer::Next(_)) | Err(_) => Err(GraphError::Cancelled),
        }
    }

    /// Removes the attachment of a cancelled upload. When that fails, it is an outcome nobody
    /// knows, never an error of the upload itself, and the upload keeps the id to try again.
    async fn clean_up(
        &self,
        upload: &mut AttachmentUpload,
        id: AttachmentId,
    ) -> Result<(), GraphError> {
        // Before asking, for a caller who does not wait for the answer.
        upload.leftover = Some(id.clone());
        let removed = match &upload.to {
            Target::Draft(message) => self.remove_attachment(message, &id).await,
            Target::Event(event) => self.remove_event_attachment(event, &id).await,
        };
        match removed {
            Ok(()) => {
                upload.leftover = None;
                Ok(())
            }
            Err(error) => {
                let cause = Arc::new(error);
                upload.doubt = Some(Arc::clone(&cause));
                Err(GraphError::OutcomeUnknown(cause))
            }
        }
    }

    /// `POST …/attachments/createUploadSession`. One that is opened and not used expires, so
    /// asking twice is harmless.
    async fn open_session(
        &self,
        to: &Target,
        file: &NewAttachment,
    ) -> Result<UploadSession, GraphError> {
        let mut item = json!({
            "attachmentType": "file",
            "name": file.name,
            "size": file.size,
        });
        describe(file, &mut item);
        let call = Call::post(
            self.me(to.path(Some("createUploadSession"))),
            Repeat::Harmless,
        )
        .prefer(IMMUTABLE_IDS)
        .json(&json!({ "AttachmentItem": item }));
        let url = self.answer(&call, parse_session).await?;
        let trusted = url.scheme() == "https"
            || (self.inner.config.endpoint.is_loopback() && url.scheme() == "http");
        if !trusted || !url.has_host() || !url.username().is_empty() || url.password().is_some() {
            return Err(GraphError::ForeignLink);
        }
        Ok(UploadSession { url, next: 0 })
    }

    /// Sends ranges until the file is attached; `None` when the session ended before that and
    /// another may be opened.
    async fn upload_ranges<S>(
        &self,
        upload: &mut AttachmentUpload,
        source: &mut S,
        progress: &mut (impl FnMut(u64) + Send),
        cancel: &mut Cancel<'_, impl Future<Output = ()> + Send>,
    ) -> Result<Option<Option<AttachmentId>>, GraphError>
    where
        S: AsyncRead + AsyncSeek + Unpin + Send,
    {
        let size = upload.file.size;
        let mut stuck = 0;
        while let Some(session) = &upload.session {
            let (url, start) = (session.url.clone(), session.next);
            let length = RANGE_BYTES.min(size - start);
            let last = start + length == size;
            let content = read_range(source, start, length, size).await?;
            let to = upload.to.clone();
            let makes = last.then_some(&to);
            let range = self.put_range(&url, start, size, content, makes, upload.doubt.is_some());
            let answer = if last {
                self.make(upload, range, cancel).await
            } else {
                tokio::select! {
                    biased;
                    () = &mut *cancel => Err(GraphError::Cancelled),
                    answer = range => answer,
                }
            };
            match answer {
                Ok(RangeAnswer::Attached(id)) => {
                    progress(size);
                    return Ok(Some(id));
                }
                Ok(RangeAnswer::Next(next)) if next < size => {
                    // The server says where to go on, also backwards; but not for ever.
                    stuck = if next > start { 0 } else { stuck + 1 };
                    if stuck > self.inner.config.retry.max_retries {
                        return Err(unexpected(200, "the upload does not get on"));
                    }
                    if let Some(session) = &mut upload.session {
                        session.next = next;
                    }
                    progress(next);
                }
                Ok(RangeAnswer::Next(_)) => {
                    let cause = Arc::new(unexpected(
                        200,
                        "the whole file was sent and the server does not say it is attached",
                    ));
                    upload.doubt = Some(Arc::clone(&cause));
                    return Err(GraphError::OutcomeUnknown(cause));
                }
                Err(GraphError::Cancelled) => {
                    self.close_session(upload).await;
                    return Err(GraphError::Cancelled);
                }
                // An outcome nobody knows is not among those (`is_ended`).
                Err(error) if is_ended(&error) && upload.sessions < MAX_SESSIONS => {
                    tracing::debug!(%error, "an upload session ended early; opening another");
                    return Ok(None);
                }
                Err(error) => return Err(error),
            }
        }
        Ok(None)
    }

    /// `PUT` of one range, without the access token. `makes` says that it makes the attachment (it
    /// is the last one), `in_doubt` that it was sent before and the answer was lost.
    ///
    /// A connection that breaks or a server that fails is tried again within the retry policy: the
    /// same bytes at the same place do no harm. After a last range with a lost answer, a session
    /// that is gone may have ended *because* the file is attached.
    async fn put_range(
        &self,
        url: &Url,
        start: u64,
        size: u64,
        content: Bytes,
        makes: Option<&Target>,
        mut in_doubt: bool,
    ) -> Result<RangeAnswer, GraphError> {
        let policy = self.inner.config.retry;
        let end = start + u64::try_from(content.len()).unwrap_or(u64::MAX);
        let mut retry = 0;
        loop {
            if let Some(to) = makes {
                // Minutes may have passed since the first range, or the last attempt.
                let still = self.still_takes_files(to).await;
                still.map_err(|error| doubted(error, in_doubt))?;
            }
            let slot = self
                .inner
                .limiter
                .slots(1, policy.max_delay)
                .await
                .map_err(|left| GraphError::MailboxPaused { retry_after: left })
                .map_err(|error| doubted(error, in_doubt))?;
            #[cfg(feature = "test-endpoints")]
            my_mail_auth::guard::local_only(url);
            let sent = self
                .inner
                .http
                .put(url.clone())
                .header(ACCEPT, "application/json")
                .header(CONTENT_TYPE, "application/octet-stream")
                .header(CONTENT_RANGE, format!("bytes {start}-{}/{size}", end - 1))
                .timeout(self.inner.config.upload_timeout)
                .body(content.clone())
                .send()
                .await;
            let (error, asked) = match sent {
                Ok(response) if response.status().is_success() => {
                    let status = response.status();
                    if status == StatusCode::CREATED {
                        return Ok(RangeAnswer::Attached(attachment_in(response.headers())));
                    }
                    match read_body(response, MAX_ERROR_BODY_BYTES).await {
                        Ok(body) => {
                            return Ok(RangeAnswer::Next(next_range(&body).unwrap_or(end)));
                        }
                        // What it said is asked for again.
                        Err(error) => {
                            in_doubt |= makes.is_some();
                            (error, None)
                        }
                    }
                }
                Ok(response) => {
                    let status = response.status();
                    let asked = retry::retry_after(response.headers(), SystemTime::now());
                    let body = read_body(response, MAX_ERROR_BODY_BYTES)
                        .await
                        .unwrap_or_default();
                    let error =
                        GraphError::from_answer(ServiceError::parse(status, &body), false, asked);
                    in_doubt |= makes.is_some() && retry::leaves_open(status);
                    if !retry::is_retryable(status) {
                        return Err(doubted(error, in_doubt));
                    }
                    if retry::is_throttling(status) || asked.is_some() {
                        self.inner
                            .limiter
                            .pause(asked.unwrap_or_default().max(policy.base_delay));
                    }
                    (error, asked)
                }
                Err(error) => {
                    let error = transport_error(error);
                    if matches!(error, GraphError::Tls(_)) {
                        return Err(doubted(error, in_doubt));
                    }
                    in_doubt |= makes.is_some() && !matches!(error, GraphError::Offline(_));
                    (error, None)
                }
            };
            drop(slot);
            let backoff = policy.backoff(retry, retry::jitter());
            let wait = asked.map_or(backoff, |asked| asked.max(backoff));
            if retry >= policy.max_retries || wait > policy.max_delay {
                return Err(doubted(error, in_doubt));
            }
            tokio::time::sleep(wait).await;
            retry += 1;
        }
    }

    /// `DELETE` of the session, so the server drops what it has. A failure is only logged: the
    /// session expires by itself.
    async fn close_session(&self, upload: &mut AttachmentUpload) {
        let Some(session) = upload.session.take() else {
            return;
        };
        let Ok(_slot) = self
            .inner
            .limiter
            .slots(1, self.inner.config.retry.max_delay)
            .await
        else {
            return;
        };
        #[cfg(feature = "test-endpoints")]
        my_mail_auth::guard::local_only(&session.url);
        let answer = self
            .inner
            .http
            .request(Method::DELETE, session.url)
            .send()
            .await;
        match answer {
            Ok(answer) => tracing::debug!(status = answer.status().as_u16(), "upload cancelled"),
            Err(error) => {
                tracing::debug!(error = %transport_error(error), "upload cancelled");
            }
        }
    }
}

/// An error after which the outcome is known, unless an earlier try left it open.
fn doubted(error: GraphError, in_doubt: bool) -> GraphError {
    if in_doubt {
        GraphError::unknown(error)
    } else {
        error
    }
}

/// A file as it may be sent, for a message or an event.
fn checked(mut file: NewAttachment) -> Result<NewAttachment, GraphError> {
    if file.size > MAX_ATTACHMENT_BYTES {
        return Err(GraphError::AttachmentTooLarge {
            size: file.size,
            limit: MAX_ATTACHMENT_BYTES,
        });
    }
    file.name = text::one_line(&file.name, MAX_NAME_CHARS);
    if file.name.is_empty() {
        return Err(GraphError::InvalidInput("an attachment needs a name"));
    }
    if let Some(id) = &file.content_id
        && (text::identifier(id, MAX_HEADER_LEN).is_none() || id.contains(['<', '>', '"']))
    {
        return Err(GraphError::InvalidInput(
            "the content id of an inline attachment is unusable",
        ));
    }
    file.media_type = file.media_type.filter(|media| is_media_type(media));
    Ok(file)
}

/// The properties `fileAttachment` and `attachmentItem` share.
fn describe(file: &NewAttachment, value: &mut Value) {
    if let Some(media) = &file.media_type {
        value["contentType"] = json!(media);
    }
    if let Some(id) = &file.content_id {
        value["isInline"] = json!(true);
        value["contentId"] = json!(id);
    }
}

/// `type/subtype`, with parameters or without.
fn is_media_type(media: &str) -> bool {
    media.len() <= MAX_HEADER_LEN
        && media.bytes().all(|byte| (b' '..=b'~').contains(&byte))
        && media
            .split_once('/')
            .is_some_and(|(kind, rest)| !kind.trim().is_empty() && !rest.trim().is_empty())
}

fn is_too_small(error: &GraphError) -> bool {
    error
        .service_error()
        .is_some_and(|error| error.has_code(TOO_SMALL_FOR_A_SESSION))
}

/// The session is not there any more, or does not take what it is given. Never an outcome nobody
/// knows, whatever is underneath it.
fn is_ended(error: &GraphError) -> bool {
    match error.kind() {
        ErrorKind::OutcomeUnknown => false,
        ErrorKind::NotFound | ErrorKind::AccessDenied | ErrorKind::DeltaExpired => true,
        _ => matches!(
            error,
            GraphError::Rejected(answer) if matches!(answer.status(), 400 | 401 | 409 | 416)
        ),
    }
}

/// Reads `length` bytes at `start`. A file that ends early, or goes on after `size`, changed since
/// it was measured.
async fn read_range<S>(
    source: &mut S,
    start: u64,
    length: u64,
    size: u64,
) -> Result<Bytes, GraphError>
where
    S: AsyncRead + AsyncSeek + Unpin,
{
    let read = async {
        source.seek(SeekFrom::Start(start)).await?;
        let mut content = vec![0; usize::try_from(length).map_err(IoError::other)?];
        source.read_exact(&mut content).await?;
        if start + length == size && source.read(&mut [0]).await? != 0 {
            return Err(IoError::new(
                IoErrorKind::InvalidData,
                "the file is longer than it was",
            ));
        }
        Ok(Bytes::from(content))
    };
    read.await.map_err(GraphError::AttachmentRead)
}

/// The address in a new `uploadSession`.
pub(crate) fn parse_session(session: &Value) -> Result<Url, &'static str> {
    session
        .get("uploadUrl")
        .and_then(Value::as_str)
        .and_then(|url| Url::parse(url).ok())
        .ok_or("the upload session has no usable address")
}

/// Where the next range begins: the first of `nextExpectedRanges`, `"2097152"` for Outlook,
/// `"2097152-"` or `"2097152-3483321"` elsewhere.
pub(crate) fn next_range(body: &[u8]) -> Option<u64> {
    let answer: Value = serde_json::from_slice(body).ok()?;
    let ranges = answer
        .get("nextExpectedRanges")
        .or_else(|| answer.get("NextExpectedRanges"))?;
    let first = ranges.get(0)?.as_str()?;
    first.split('-').next()?.trim().parse().ok()
}

/// The id in the `Location` of a finished upload: `…/Attachments('{id}')`.
fn attachment_in(headers: &HeaderMap) -> Option<AttachmentId> {
    attachment_in_location(headers.get(LOCATION)?.to_str().ok()?)
}

pub(crate) fn attachment_in_location(location: &str) -> Option<AttachmentId> {
    let lower = location.to_ascii_lowercase();
    let start = lower.rfind("/attachments('")? + "/attachments('".len();
    let id = &location[start..];
    AttachmentId::from_stored(&percent_decoded(&id[..id.find("')")?])?)
}

/// `%3D` and the like, decoded; `None` for a broken one or for what is not ASCII.
fn percent_decoded(text: &str) -> Option<String> {
    let mut decoded = String::with_capacity(text.len());
    let mut bytes = text.bytes();
    while let Some(byte) = bytes.next() {
        let byte = if byte == b'%' {
            let digit = |byte: Option<u8>| char::from(byte?).to_digit(16);
            u8::try_from(digit(bytes.next())? * 16 + digit(bytes.next())?).ok()?
        } else {
            byte
        };
        if !byte.is_ascii() {
            return None;
        }
        decoded.push(char::from(byte));
    }
    Some(decoded)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use proptest::prelude::*;

    use super::*;

    fn draft() -> MessageId {
        MessageId::from_stored("draft-1").unwrap()
    }

    fn file(name: &str, size: u64) -> NewAttachment {
        NewAttachment {
            name: name.into(),
            media_type: None,
            size,
            content_id: None,
        }
    }

    #[test]
    fn a_file_is_checked_before_anything_is_sent() {
        let upload = AttachmentUpload::new(
            draft(),
            NewAttachment {
                media_type: Some("nonsense".into()),
                ..file("Plan\n2026.pdf", MAX_ATTACHMENT_BYTES)
            },
        )
        .unwrap();
        assert_eq!(upload.file().name, "Plan 2026.pdf");
        assert_eq!(upload.file().media_type, None);
        assert_eq!(upload.sent(), 0);
        assert!(!format!("{upload:?}").contains("Plan"));
        assert!(matches!(
            AttachmentUpload::new(draft(), file("x", MAX_ATTACHMENT_BYTES + 1)),
            Err(GraphError::AttachmentTooLarge { .. })
        ));
        assert!(matches!(
            AttachmentUpload::new(draft(), file(" \n", 1)),
            Err(GraphError::InvalidInput(_))
        ));
        for bad in ["", "a b", "<a@b>", "a\"b", "é"] {
            let file = NewAttachment {
                content_id: Some(bad.into()),
                ..file("x", 1)
            };
            assert!(
                matches!(
                    AttachmentUpload::new(draft(), file),
                    Err(GraphError::InvalidInput(_))
                ),
                "{bad:?}"
            );
        }
        assert!(is_media_type("text/plain; charset=utf-8"));
        for bad in ["", "text", "/plain", "text/", "text/pl\nain"] {
            assert!(!is_media_type(bad), "{bad:?}");
        }
    }

    #[test]
    fn a_session_never_shows_its_address() {
        let session = UploadSession {
            url: Url::parse("https://outlook.example/x?authtoken=secret").unwrap(),
            next: 7,
        };
        let shown = format!("{session:?}");
        assert!(!shown.contains("secret") && !shown.contains("outlook"));
    }

    #[test]
    fn ranges_and_locations_are_read() {
        for (body, next) in [
            (r#"{"nextExpectedRanges":["2097152"]}"#, Some(2_097_152)),
            (r#"{"NextExpectedRanges":["0-"]}"#, Some(0)),
            (r#"{"nextExpectedRanges":["26-99","120-"]}"#, Some(26)),
            (r#"{"nextExpectedRanges":[]}"#, None),
            (r#"{"nextExpectedRanges":["x"]}"#, None),
            (r#"{"nextExpectedRanges":[5]}"#, None),
            ("", None),
        ] {
            assert_eq!(next_range(body.as_bytes()), next, "{body}");
        }
        let id = |location: &str| attachment_in_location(location).map(|id| id.as_str().to_owned());
        assert_eq!(
            id("https://outlook.office.com/api/v2.0/Users('u')/Messages('m')/Attachments('AAMk-_FAKE=')").as_deref(),
            Some("AAMk-_FAKE=")
        );
        assert_eq!(
            id("https://x/messages('m')/attachments('AAMk%3D')").as_deref(),
            Some("AAMk=")
        );
        for bad in [
            "",
            "https://x/Attachments",
            "https://x/Attachments('a",
            "https://x/Attachments('')",
            "https://x/Attachments('%4')",
            "https://x/Attachments('%zz')",
            "https://x/Attachments('%ff')",
            "https://x/Attachments('a%20b')",
        ] {
            assert_eq!(id(bad), None, "{bad}");
        }
    }

    #[tokio::test]
    async fn a_file_that_changed_is_not_sent() {
        let mut source = Cursor::new(b"0123456789".to_vec());
        assert_eq!(
            &read_range(&mut source, 4, 6, 10).await.unwrap()[..],
            b"456789"
        );
        assert_eq!(
            &read_range(&mut source, 0, 4, 10).await.unwrap()[..],
            b"0123"
        );
        for size in [9, 11] {
            assert!(
                matches!(
                    read_range(&mut source, 0, size, size).await,
                    Err(GraphError::AttachmentRead(_))
                ),
                "{size}"
            );
        }
        assert_eq!(
            &read_range(&mut Cursor::new(vec![]), 0, 0, 0).await.unwrap()[..],
            b""
        );
    }

    proptest! {
        #[test]
        fn any_answer_is_read_or_refused(text in "\\PC{0,80}") {
            let _ = next_range(text.as_bytes());
            let _ = attachment_in_location(&text);
            if let Some(id) = attachment_in_location(&format!("/Attachments('{text}')")) {
                prop_assert!(id.as_str().bytes().all(|byte| byte.is_ascii_graphic()));
            }
        }
    }
}
