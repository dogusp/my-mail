//! Microsoft Graph for my-mail: a mailbox's folders and message lists, kept current by delta
//! queries.
//!
//! One [`GraphClient`] per account, cloned where it is needed. It takes its access tokens from an
//! [`AccessTokens`] source (auth's [`Session`](my_mail_auth::Session), or the core's token
//! service) and follows auth's contract when Graph refuses one: reject it, take a new one, send
//! once more, report a second refusal.
//!
//! - **Folders**: [`GraphClient::folder_round`] reads `GET /me/mailFolders/delta` to its end and
//!   returns every change and the [`DeltaLink`] for the next round;
//!   [`GraphClient::well_known_folders`] finds Inbox, Drafts and the rest by their well-known
//!   names, whatever the mailbox's language calls them.
//! - **Messages**: [`GraphClient::message_delta`] reads one page of
//!   `GET /me/mailFolders/{id}/messages/delta` with the list's fields, newest first, with
//!   immutable ids; the caller stores each page and follows [`PageNext::More`] until
//!   [`PageNext::Done`] hands it the link of the next round.
//! - **Reading**: [`GraphClient::message_body`] opens a message (body, Reply-To, Bcc);
//!   [`GraphClient::attachments`] lists what is attached and
//!   [`GraphClient::download_attachment`] streams it to a writer, never whole in memory.
//! - **Meetings**: [`GraphClient::meeting_message`] opens an invitation with its event,
//!   [`GraphClient::answer_meeting`] answers it, and [`GraphClient::calendar_view`] reads the
//!   calendar for [`conflicts`], the day's agenda and the [`next_meeting`].
//! - **Calendars**: [`GraphClient::calendars`] lists them, [`GraphClient::events_in`] and
//!   [`GraphClient::event_round`] read what is in one, [`GraphClient::create_event`],
//!   [`GraphClient::change_event`] and [`GraphClient::cancel_event`] write it, and
//!   [`GraphClient::split_series`] changes one meeting of a series and all later ones. Every call
//!   takes a [`CalendarPlace`]: the main calendar, another one, or a colleague's.
//! - **Contacts**: [`GraphClient::contact_round`] follows a folder of them,
//!   [`GraphClient::create_contact`] and [`GraphClient::change_contact`] write them, and
//!   [`GraphClient::search_directory`] asks the user's organisation.
//! - **Rules**: [`GraphClient::rules`] reads those that run at Microsoft;
//!   [`RuleWish::for_microsoft`] says whether one can.
//! - **Actions**: [`GraphClient::act`] reads, flags, categorises, moves, copies and
//!   deletes (to Deleted Items) any number of messages, twenty per request, and says what became of each;
//!   [`GraphClient::mark_all_read`] does a folder. Folders, the category list, Focused and Other
//!   for a sender and automatic replies have methods of their own.
//! - **Deleting for good**: [`GraphClient::delete_message_forever`] and
//!   [`GraphClient::delete_folder_forever`], one at a time and only where it was just seen.
//! - **Writing**: [`GraphClient::create_draft`], [`GraphClient::create_answer`],
//!   [`GraphClient::update_draft`], [`GraphClient::attach`] and [`GraphClient::send_draft`]. What
//!   must not happen twice is never sent again when its answer is lost:
//!   [`GraphError::OutcomeUnknown`] says so, [`GraphClient::settle_send`] finds out.
//! - **The user's addresses**: [`GraphClient::mailbox_addresses`], for the "To me" filter.
//! - **Throttling** is normal: `429` and `503` are retried after their `Retry-After` (never
//!   sooner), other transient failures after a back-off with jitter, at most four requests run
//!   at once per mailbox, and a throttled answer holds the whole mailbox back.
//! - **Errors** are typed and sorted by what to do ([`GraphError::kind`]): sign in again, offline,
//!   throttled, start the delta round again, … Microsoft's own message is never kept or shown;
//!   its codes and request id are.
//!
//! The records ([`FolderRecord`], [`MessageRecord`]) are this crate's own: what Graph said,
//! cleaned. Nothing in them has been checked against the store; the sync engine maps them onto
//! my-mail-model's types. Text from a message is untrusted: it is cut to length and stripped of
//! control and bidirectional characters here, an address holding a control or invisible
//! character is dropped, and `Debug` never prints a subject, a name or an address.
//!
//! ```no_run
//! use my_mail_graph::{AccessTokens, GraphClient, GraphConfig, MessageDelta, MessageWindow, PageNext, WellKnownFolder};
//!
//! # async fn example(tokens: impl AccessTokens) -> Result<(), my_mail_graph::GraphError> {
//! let graph = GraphClient::new(GraphConfig::default(), tokens)?;
//! let folders = graph.folder_round(None).await?;
//! let known = graph.well_known_folders(&WellKnownFolder::FOLDER_PANE).await?;
//! if let Some(inbox) = known.get(WellKnownFolder::Inbox) {
//!     let mut page = graph
//!         .message_delta(MessageDelta::Start { folder: inbox, window: MessageWindow::All })
//!         .await?;
//!     loop {
//!         // Store page.changes here.
//!         match page.next {
//!             PageNext::More(next) => page = graph.message_delta(MessageDelta::Next(&next)).await?,
//!             PageNext::Done(delta_link) => {
//!                 // Keep delta_link.as_str() for the next round.
//!                 break;
//!             }
//!         }
//!     }
//! }
//! # let _ = folders;
//! # Ok(())
//! # }
//! ```

mod actions;
mod agenda;
mod attachments;
mod automatic_replies;
mod batch;
mod bodies;
mod calendar;
mod calendars;
mod challenge;
mod client;
mod contacts;
mod deletion;
mod delta;
mod drafts;
mod endpoint;
mod error;
mod folders;
mod in_hand;
mod limiter;
mod meetings;
mod messages;
mod organise;
mod pages;
mod profile;
mod recurrence;
mod retry;
mod rules;
mod search;
mod stored;
mod text;
mod tokens;
mod uploads;
mod wall_time;

#[cfg(feature = "fuzzing")]
#[doc(hidden)]
pub mod fuzzing;

pub use actions::{
    ActionOutcome, ActionReport, Destination, FlagChange, MarkedRead, MessageAction,
};
pub use agenda::{AgendaItem, Invited, MAX_INVITED};
pub use attachments::{
    AttachedItem, AttachedMessage, Attachment, AttachmentId, AttachmentKind, DownloadError,
    DownloadProgress,
};
pub use automatic_replies::{
    AutomaticReplies, AutomaticRepliesChange, OutsideAudience, ReplyPeriod,
};
pub use bodies::{BodyContent, MessageBody};
pub use calendar::{
    CalendarEvent, EventId, EventKind, MeetingTime, OrganizerAsks, ResponseState, ShowAs, TimeSpan,
    conflicts, next_meeting, upcoming_meeting,
};
pub use calendars::{
    Attendee, AttendeeKind, BusyTime, Calendar, CalendarAbilities, CalendarChanges, CalendarColor,
    CalendarGroup, CalendarGroupId, CalendarId, CalendarPlace, CalendarRights, ChangeOutcome,
    EventChange, EventChanges, EventDeletion, EventDelta, EventDraft, EventIdsPage, EventProblem,
    EventRecord, EventTime, EventsInSpan, EventsPage, FreeBusy, Invitee, MeetingWish, NoTime,
    OnlineMeetingProvider, Place, PlaceDetails, Reminder, Reminders, SHARED_CALENDARS_PERMISSION,
    SUGGESTIONS_PERMISSION, Sensitivity, SeriesCut, SeriesDates, SeriesExceptions, SeriesRule,
    SeriesSplit, Settled, SuggestedTime, Suggestions, TransactionId, UsedPlace, WorkingHours, Zone,
    places_used,
};
pub use client::{
    CHECK_HOLDS, FolderDelta, GraphClient, GraphConfig, MessageDelta, MessageWindow,
    WellKnownFolders,
};
pub use contacts::{
    CONTACTS_PERMISSION, ContactAbilities, ContactCard, ContactChange, ContactDelta, ContactField,
    ContactFolder, ContactFolderId, ContactId, ContactLimits, ContactOutcome, ContactPlace,
    ContactRecord, DIRECTORY_PERMISSION, DirectoryAnswer, DirectoryPerson, PostalAddress,
};
pub use deletion::Erased;
pub use delta::{DeltaLink, NextLink, Page, PageNext, RemovalReason, Round};
pub use drafts::{
    AnswerKind, Draft, DraftKey, LARGEST_WHOLE, SEND_PATIENCE, SavedDraft, SendState,
    USUAL_RECIPIENT_LIMIT,
};
pub use endpoint::GraphEndpoint;
pub use error::{ErrorKind, GraphError, ServiceError};
pub use folders::{
    FolderChange, FolderField, FolderFields, FolderId, FolderKind, FolderRecord, WellKnownFolder,
};
pub use meetings::{MeetingAnswer, MeetingMessage, MeetingMessageKind, MeetingReply, MeetingState};
pub use messages::{
    ConversationId, FlagStatus, Importance, Inference, ItemKind, Mailbox, MessageChange,
    MessageField, MessageFields, MessageId, MessageRecord,
};
pub use my_mail_model::{iana_zone, windows_zone};
pub use my_mail_web::RetryPolicy;
pub use organise::{Category, CategoryColor, CategoryId, SenderInference, SenderInferenceId};
pub use recurrence::{
    CalendarDate, Recurrence, RecurrenceEnd, RecurrencePattern, WeekOfMonth, Weekday,
};
pub use rules::{
    Forward, ForwardKind, MailKind, RuleAction, RuleDraft, RuleId, RuleLine, RuleLock,
    RuleObstacle, RuleOutcome, RuleRecord, RuleTest, RuleWish, ToMe, WishedAction,
};
pub use search::{MAX_SEARCH_RESULTS, ServerFound};
pub use stored::StoredError;
pub use tokens::{AccessTokens, TokenProblem, TokenUnavailable};
pub use uploads::{AttachmentUpload, MAX_ATTACHMENT_BYTES, NewAttachment};
pub use wall_time::WallTime;
