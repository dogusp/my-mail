//! Writing mail in the core: everything between the writing window and Microsoft Graph
//! (`docs/ARCHITECTURE.md` §5 "Writing and sending in the core", §9.12, for the interface's contract in
//! §9.7).
//!
//! - **the hub** (`hub`), one task that holds the mails that are open and writes what the user
//!   types into the store;
//! - **the parcels** (`parcels`), its other half: what is stored on its way to the server, the
//!   outbox, Undo, and what waits for what;
//! - **the courier** (`courier`): the way a mail goes, by what its account's server can do, and one step on it
//!   for one draft, from the store and back into it. Either the server has the draft and sends it (`server_draft`),
//!   or the message is sealed here and its bytes are handed over;
//! - **sealing** (`seal`): a mail for an outgoing server is made here, whole, before it goes, and with every file
//!   it goes with here (`fetching`);
//! - **the carrier** (`carrier`): hands the sealed bytes to that server, and says what is known then; at Gmail they are laid into a
//!   draft, and that is sent (`laying`);
//! - **opening** (`open`): answers, drafts of the server's and of this computer;
//! - **an encrypted draft at its server** (`own_draft`): the message it is there, and how that is opened again;
//! - **mails about meetings** (`meeting`), which nobody writes: answers to invitations, and what an organiser tells the guests;
//! - **people** (`people`): whom to write to;
//! - **signatures** (`signatures`): the user's, with their pictures;
//! - **how it is written down** (`record`) and **the values** the interface sends and receives
//!   (`view`).
//!
//! Two promises hold whatever fails and whenever my-mail ends: **what was written is never lost** (it is
//! on this computer before anything else happens to it), and **a message is never sent twice by
//! itself** (an attempt is written down before it is made, and one without an answer is only looked for).

pub(crate) mod attached;
mod carrier;
mod closed_for;
mod closing;
mod copies;
mod courier;
mod fetching;
mod guard;
mod held_back;
mod hub;
mod laying;
mod listening;
mod mailing;
mod meeting;
mod open;
mod own_draft;
mod parcels;
mod people;
mod protecting;
mod record;
mod seal;
mod server_draft;
mod signatures;
mod versions;
mod view;
mod whom;

use std::sync::Arc;
use std::time::Duration;

use my_mail_compose::PictureSource;
use my_mail_model::AccountId;
use my_mail_store::{NotOnServer, Store, StoreError};
use my_mail_sync::Connectivity;
use tokio::sync::{mpsc, oneshot, watch};

pub(crate) use meeting::{MeetingLetter, MeetingTask, NotQueued, OrderNews, OrderState, order_of};
pub use my_mail_compose::{
    AnswerKind, FailureReason, Field, InvalidRecipient, MailLink, MailLinkError, Recipient,
    RecipientEntry, RecipientGroup, RecipientList, RecipientProblem, SignatureId, UndoWindow,
};
pub use my_mail_model::DraftId;
pub use my_mail_store::{HiddenFate, HiddenPeople};
pub use view::{
    AboutMeeting, AccountSignatures, Candidate, Closed, ComposeId, Content, DraftKind, DraftState,
    FileFault, FileProgress, FileRow, HiddenIn, MailProtection, MailTask, MeetingMailKind, Missing,
    NewKey, Notice, OutboxMessage, OutboxState, OutboxTask, OwnKeyTrouble, PictureFrom,
    ProtectionBar, Question, QuoteNotice, SaveState, SendBlocker, ShownSignature, SignatureChange,
    SignatureRow, Signatures, Start, SuggestedGroup, Suggestion, TypedPassphrase, Whom,
    WritingCommand, WritingEvent, WritingProtection,
};

use crate::Settings;
use crate::accounts::manager;
use crate::accounts::tokens::Mailboxes;
use crate::driver::Work;
use crate::event::EventSink;
use crate::keys::ForDrafts;
use crate::mail::clients::Clients;
use crate::mail::{self, Mailbox};
use crate::notify;
pub use crate::protection::key_name;
use crate::protection::{Opens, Protects};
use crate::reading::files::Copies;
use crate::reading::{self, FromFiles, Problem};

/// How the writing hub works.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct WritingConfig {
    /// How long after the last change a mail is saved.
    pub save_after: Duration,
    /// How long a mail that changes all the time stays unsaved at most.
    pub save_at_least: Duration,
    /// How long at least lies between two versions of an open mail at a server that gets all of it each time, its files too.
    pub save_there_every: Duration,
    /// How long Send, Close and Discard wait for the interface to give the newest text.
    pub text_patience: Duration,
    /// How long after a failure for want of a connection it is tried again, when the system does not say
    /// that the connection is back.
    pub retry_after: Duration,
    /// The pauses between attempts after other failures that pass, when the server does not say how
    /// long; the last one again and again.
    pub pauses: [Duration; 4],
    /// The same after an outgoing server that ended the conversation before it had the mail. It is tried for as long as it takes, so
    /// these grow further.
    pub reached_pauses: [Duration; 6],
    /// How long a draft that was thrown away can be brought back: longer than its toast is shown.
    pub undo_discard: Duration,
    /// How long somebody who wants to remove a key waits for what is under way with an encrypted draft.
    pub key_patience: Duration,
    /// How long is looked for a message whose sending got no answer before the user is asked.
    pub send_patience: Duration,
    /// How long a draft that was thrown away, and whose creation got no answer, is looked for: the server may
    /// make it after all.
    pub late_patience: Duration,
    /// How long a look at the server's copy is taken to hold: the message leaves within this time after it, or
    /// it is looked at again.
    pub look_holds: Duration,
    /// When it is looked for a message that left through a mail server and got no answer, besides at once: counted from the moment from which
    /// nobody knew whether it was sent. After the last of them the user is asked.
    pub look_pauses: [Duration; 3],
    /// How often that goes on, without a word, while the user has not answered.
    pub look_quietly: Duration,
    /// The longest such a look takes. One before the message goes once more holds it up that long at most.
    pub look_patience: Duration,
    /// When it is looked for the copy of a mail in Sent before my-mail puts one there, besides at once.
    pub copy_pauses: [Duration; 2],
    /// The same after that where the server is known to put them there.
    pub copy_pauses_kept: [Duration; 2],
    /// When it is looked, after my-mail put its own there, whether the server's came as well.
    pub copy_late: [Duration; 2],
    /// How long a message waits for the note where the folder for sent mail ends, from the beginning of the attempt.
    pub end_patience: Duration,
    /// How long each second of the time to undo a sending takes: a second, but in tests.
    pub undo_second: Duration,
    /// How long the user needs at least to see what has to be known before Send: a press within it was made without knowing.
    pub time_to_see: Duration,
    /// How long quitting waits for messages on their way.
    pub quit_patience: Duration,
    /// Where a test holds a mail that is about to be written in the outbox, as a slow disk does.
    #[cfg(test)]
    pub(crate) outbox_gate: std::sync::Arc<tests::WriteGate>,
    /// The same for a file that is about to be copied into a mail.
    #[cfg(test)]
    pub(crate) copy_gate: std::sync::Arc<tests::WriteGate>,
    /// The same for a mail that is about to be sealed.
    #[cfg(test)]
    pub(crate) seal_gate: std::sync::Arc<tests::WriteGate>,
    /// Where a test holds a save in the middle of a step, which ends only when it is let go.
    #[cfg(test)]
    pub(crate) save_gate: std::sync::Arc<tests::StepGate>,
    /// Where a test lets the task die that hands a mail over: before or after the mark.
    #[cfg(test)]
    pub(crate) handing_dies: std::sync::Arc<tests::Death>,
    /// The same for a draft of this computer that is about to be opened.
    #[cfg(test)]
    pub(crate) open_gate: std::sync::Arc<tests::WriteGate>,
}

impl Default for WritingConfig {
    fn default() -> Self {
        Self {
            save_after: Duration::from_secs(2),
            save_at_least: Duration::from_secs(10),
            save_there_every: Duration::from_mins(1),
            text_patience: Duration::from_secs(5),
            retry_after: Duration::from_secs(15),
            pauses: [
                Duration::from_secs(5),
                Duration::from_secs(15),
                Duration::from_mins(1),
                Duration::from_mins(5),
            ],
            reached_pauses: [
                Duration::from_secs(5),
                Duration::from_secs(15),
                Duration::from_mins(1),
                Duration::from_mins(5),
                Duration::from_mins(15),
                Duration::from_hours(1),
            ],
            undo_discard: Duration::from_secs(30),
            key_patience: Duration::from_secs(20),
            send_patience: my_mail_graph::SEND_PATIENCE,
            late_patience: Duration::from_mins(10),
            look_holds: my_mail_graph::CHECK_HOLDS,
            look_pauses: [
                Duration::from_secs(10),
                Duration::from_mins(1),
                Duration::from_mins(5),
            ],
            look_quietly: Duration::from_mins(15),
            look_patience: Duration::from_secs(45),
            end_patience: Duration::from_secs(5),
            copy_pauses: [Duration::from_secs(3), Duration::from_secs(15)],
            copy_pauses_kept: [Duration::from_mins(1), Duration::from_mins(5)],
            copy_late: [Duration::from_mins(1), Duration::from_mins(5)],
            undo_second: Duration::from_secs(1),
            time_to_see: Duration::from_secs(1),
            // The core's whole shutdown has five.
            quit_patience: Duration::from_millis(2_500),
            #[cfg(test)]
            outbox_gate: std::sync::Arc::default(),
            #[cfg(test)]
            copy_gate: std::sync::Arc::default(),
            #[cfg(test)]
            seal_gate: std::sync::Arc::default(),
            #[cfg(test)]
            open_gate: std::sync::Arc::default(),
            #[cfg(test)]
            save_gate: std::sync::Arc::default(),
            #[cfg(test)]
            handing_dies: std::sync::Arc::default(),
        }
    }
}

/// What the hub is told.
#[derive(Debug)]
pub(crate) enum Input {
    /// A command from the interface.
    Command(WritingCommand),
    /// Find out what of an account is on this computer only, the mails that are open included.
    NotOnServer {
        account: AccountId,
        reply: oneshot::Sender<Result<NotOnServer, StoreError>>,
    },
    /// A mail about a meeting, for another hub.
    Meeting(MeetingTask),
    /// Keep everything, send what can be sent at once, stop, then answer. The store may be closed after
    /// that.
    Shutdown(oneshot::Sender<()>),
}

/// The hub, before it runs.
pub(crate) struct Opened {
    /// Where the command loop sends writing commands (and the shutdown).
    pub(crate) inputs: mpsc::UnboundedSender<Input>,
    /// The hub, to be run.
    pub(crate) run: Work,
}

/// What the hub works with.
pub(crate) struct Parts<M> {
    pub(crate) config: WritingConfig,
    pub(crate) store: Store,
    pub(crate) clients: Clients<M>,
    pub(crate) mailboxes: watch::Receiver<Mailboxes<M>>,
    pub(crate) network: watch::Receiver<Connectivity>,
    pub(crate) settings: watch::Receiver<Settings>,
    /// The notifications, which hear how many messages need the user.
    pub(crate) notify: Option<mpsc::UnboundedSender<notify::Input>>,
    /// The mail hub, which looks for what was written.
    pub(crate) mail: mpsc::UnboundedSender<mail::Input>,
    /// The reading hub, which shows how an answer to an invitation goes.
    pub(crate) reading: Option<mpsc::UnboundedSender<reading::Input>>,
    /// The messages that are files and open, which can be answered and forwarded.
    pub(crate) from_files: FromFiles,
    /// Where my-mail puts what is dragged out of it and opened: a message from there goes without its Bcc, and nobody is asked.
    pub(crate) copies: Copies,
    /// The accounts, whose page shows who keeps copies in Sent. They end on their own.
    pub(crate) accounts: Option<mpsc::WeakUnboundedSender<manager::Input>>,
    pub(crate) events: EventSink,
    /// What encrypts and signs. `None` where the keys can't be opened: then no account has one.
    pub(crate) protects: Option<Arc<dyn Protects>>,
    /// Opens the encrypted message that is answered.
    pub(crate) opens: Option<Arc<dyn Opens>>,
    /// Another number whenever something about keys changed.
    pub(crate) key_news: Option<watch::Receiver<u64>>,
    /// What the keys say of one that is to be removed. `None` where nobody has keys.
    pub(crate) keys_say: Option<mpsc::UnboundedReceiver<ForDrafts>>,
}

/// Makes the hub.
pub(crate) fn open<M: Mailbox>(parts: Parts<M>) -> Opened {
    let (inputs, receiver) = mpsc::unbounded_channel();
    Opened {
        inputs,
        run: Box::pin(hub::Hub::new(parts).run(receiver)),
    }
}

/// Answers `command` in a core that has no mail: nothing can be written.
pub(crate) fn answer_without_mail(command: &WritingCommand, events: &EventSink) {
    let answer = match command {
        WritingCommand::Open { compose, .. } | WritingCommand::TakeBack { compose, .. } => {
            WritingEvent::NotOpened {
                compose: *compose,
                problem: Problem::no_account(),
            }
        }
        WritingCommand::QueryOutbox => WritingEvent::Outbox(Vec::new()),
        WritingCommand::QuerySignatures => WritingEvent::Signatures(Signatures::default()),
        _ => return,
    };
    events.emit(crate::Event::Writing(answer));
}

/// The name the editors know a picture by (`image://compose/…`). The interface gives the picture under
/// it; [`WritingEvent::Picture`] brings those that belong to the mail (`part/`), and one from the web
/// (`remote/`) is shown as a placeholder: nothing in an editor is fetched.
#[must_use]
pub fn picture_name(source: &PictureSource) -> String {
    record::picture_name(source)
}

/// Splits what was typed or pasted into a recipient field: the entries that are ended, for
/// [`WritingCommand::AddRecipients`], and what is still being typed. A separator ends an entry, and so
/// does the bracket after an address (`Weber, Mara <mara@example.com>` is one entry, and whole). A
/// separator inside quotes, a comment or brackets ends nothing.
#[must_use]
pub fn split_recipients(text: &str) -> (String, String) {
    if text.trim_end().ends_with('>') && my_mail_compose::is_complete(text) {
        return (text.to_owned(), String::new());
    }
    text.char_indices()
        .rev()
        .filter(|(_, c)| matches!(c, ',' | ';' | '\n' | '\r'))
        .find(|(at, _)| my_mail_compose::is_complete(&text[..*at]))
        .map(|(at, c)| text.split_at(at + c.len_utf8()))
        .map_or_else(
            || (String::new(), text.to_owned()),
            |(start, rest)| (start.to_owned(), rest.trim_start().to_owned()),
        )
}

#[cfg(test)]
mod tests;
