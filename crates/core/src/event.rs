//! Events: what the core tells the interface.

use my_mail_model::AccountId;
use tokio::sync::mpsc;

use crate::accounts::{
    AccountPage, AccountPermissions, AccountSummary, AccountsProblem, AddingState, Beside,
    KeyringState, RemovalFacts, SignInAttempt, SignInState,
};
use crate::agenda::AgendaEvent;
use crate::app::AppEvent;
use crate::calendar::CalendarEvent;
use crate::chooser::Chosen;
use crate::contacts::ContactsEvent;
use crate::export::ExportEvent;
use crate::import::ImportEvent;
use crate::keys::KeysEvent;
use crate::mail::MailEvent;
use crate::notify::NotifyEvent;
use crate::reading::ReadingEvent;
use crate::replies::RepliesEvent;
use crate::rules::RulesEvent;
use crate::search::SearchEvent;
use crate::storage::StorageEvent;
use crate::writing::WritingEvent;
use crate::{Appearance, Settings, Status};

/// A notice from the core to the interface.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// The core's status. Sent once when the core starts, again for every
    /// [`Command::QueryStatus`](crate::Command::QueryStatus), whenever it changes, and a last
    /// time (phase [`Phase::Stopping`](crate::Phase::Stopping)) when the core shuts down.
    Status(Status),
    /// The application should close its windows and quit, for the given reason. The core keeps
    /// running until it is shut down; this is a request to the interface, not a shutdown.
    QuitRequested(QuitReason),
    /// How the interface should look changed: the desktop's light/dark, contrast or motion
    /// preference changed (and the user's theme choice did not override it). The value at start
    /// is [`Core::appearance`](crate::Core::appearance); this event reports only changes.
    Appearance(Appearance),
    /// The accounts, in order, as the sidebar and Settings list them. Sent once after the first
    /// status (when the core manages accounts), for every
    /// [`Command::QueryAccounts`](crate::Command::QueryAccounts), and after every change: added,
    /// signed in again, moved, removed, brought back, or marked as needing a new sign-in. A
    /// removed account is not in the list while its Undo is offered.
    Accounts(Vec<AccountSummary>),
    /// Where the sign-in in progress is (`docs/DESIGN.md` §3.3, the states of the sign-in
    /// card).
    SignIn {
        /// Which sign-in: the number it was started with.
        attempt: SignInAttempt,
        /// Where it is.
        state: SignInState,
    },
    /// Which card of adding an account by its address is shown
    /// ([`Command::Adding`](crate::Command::Adding)).
    Adding(AddingState),
    /// How it stands with the calendars and contacts beside an account's mail server
    /// ([`Command::Beside`](crate::Command::Beside)). It also comes by itself after such an account was added.
    Beside(Beside),
    /// What an account allows ([`Command::Permission`](crate::Command::Permission)). It also comes by itself when that changed.
    Permissions(AccountPermissions),
    /// What an account's own page shows ([`Command::ShowAccount`](crate::Command::ShowAccount)).
    AccountPage {
        /// The account.
        account: AccountId,
        /// What it shows; the technical detail when the mail database failed.
        page: Result<AccountPage, String>,
    },
    /// What removing an account would lose
    /// ([`Command::DescribeRemoval`](crate::Command::DescribeRemoval)), as it was when asked.
    Removal(RemovalFacts),
    /// An account was removed: show the Undo toast ("Removed {name}"). Its removal is finished
    /// by [`Command::FinishRemovingAccount`](crate::Command::FinishRemovingAccount) or at quit.
    AccountRemoved(AccountSummary),
    /// An account was moved: what a screen reader announces, "Moved Sam Lee to position 1 of 3"
    /// (`docs/DESIGN.md` §3.10): the account's name, `position + 1` and `count`.
    AccountMoved {
        /// The account.
        account: AccountSummary,
        /// Its new position among the visible accounts, from 0.
        position: usize,
        /// How many visible accounts there are.
        count: usize,
    },
    /// An action on an account failed; the list is as the database has it.
    AccountsProblem(AccountsProblem),
    /// Whether the accounts' sign-ins can be read. It is [`KeyringState::Open`] until this says otherwise, and every
    /// [`Command::UnlockKeyring`](crate::Command::UnlockKeyring) is answered with it, also when nothing changed. As long as they can't be,
    /// [`Command::QueryAccounts`](crate::Command::QueryAccounts) is too.
    Keyring(KeyringState),
    /// The settings changed, or were asked for
    /// ([`Command::QuerySettings`](crate::Command::QuerySettings)). Those at start are
    /// [`Core::settings`](crate::Core::settings), before the first event.
    Settings(Settings),
    /// What the user did in the system's file chooser
    /// ([`Command::ChooseFile`](crate::Command::ChooseFile)).
    FileChosen {
        /// The request's number.
        request: u64,
        /// The answer.
        chosen: Chosen,
    },
    /// Something about mail: folders, the open message list, how the sync stands.
    Mail(MailEvent),
    /// Something about the messages being read: bodies, attachments, invitations.
    Reading(ReadingEvent),
    /// Something about the agenda, the next-meeting card or a meeting's details.
    Agenda(AgendaEvent),
    /// What the calendar's open view shows.
    Calendar(CalendarEvent),
    /// Something about the contacts.
    Contacts(ContactsEvent),
    /// The application itself: how it starts, mail links, the first days.
    App(AppEvent),
    /// The room mail takes on this computer.
    Storage(StorageEvent),
    /// The accounts' automatic replies.
    Replies(RepliesEvent),
    /// The rules for new mail.
    Rules(RulesEvent),
    /// Something about old mail that is brought in from files.
    Import(ImportEvent),
    /// Something about saving mail as files.
    Export(ExportEvent),
    /// Something about the mails being written, the outbox or the signatures.
    Writing(WritingEvent),
    /// The user did something with a notification.
    Notify(NotifyEvent),
    /// Something about the search.
    Search(SearchEvent),
    /// What there is to say about keys.
    Keys(KeysEvent),
}

impl Event {
    /// The event's name without its contents, for logs. Logs never carry an event's data: later
    /// events carry mail.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Status(_) => "Status",
            Self::QuitRequested(_) => "QuitRequested",
            Self::Appearance(_) => "Appearance",
            Self::Accounts(_) => "Accounts",
            Self::SignIn { .. } => "SignIn",
            Self::Adding(_) => "Adding",
            Self::Beside(_) => "Beside",
            Self::Permissions(_) => "Permissions",
            Self::AccountPage { .. } => "AccountPage",
            Self::Removal(_) => "Removal",
            Self::AccountRemoved(_) => "AccountRemoved",
            Self::AccountMoved { .. } => "AccountMoved",
            Self::AccountsProblem(_) => "AccountsProblem",
            Self::Keyring(_) => "Keyring",
            Self::Settings(_) => "Settings",
            Self::FileChosen { .. } => "FileChosen",
            Self::Mail(event) => event.kind(),
            Self::Reading(event) => event.kind(),
            Self::Agenda(event) => event.kind(),
            Self::Calendar(event) => event.kind(),
            Self::Contacts(event) => event.kind(),
            Self::App(event) => event.kind(),
            Self::Storage(event) => event.kind(),
            Self::Replies(event) => event.kind(),
            Self::Rules(event) => event.kind(),
            Self::Import(event) => event.kind(),
            Self::Export(event) => event.kind(),
            Self::Writing(event) => event.kind(),
            Self::Notify(event) => event.kind(),
            Self::Search(event) => event.kind(),
            Self::Keys(event) => event.kind(),
        }
    }
}

/// Why the core asks the application to quit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum QuitReason {
    /// The process received `SIGTERM` (the session is ending, or `kill` was used).
    Terminate,
    /// The process received `SIGINT` (Ctrl+C in the terminal that started it).
    Interrupt,
}

/// The stream of [`Event`]s from a [`Core`](crate::Core), in the order the core produced them.
///
/// The stream ends (`None`) after the core has shut down and every event before that was read.
#[derive(Debug)]
pub struct Events {
    rx: mpsc::UnboundedReceiver<Event>,
}

impl Events {
    pub(crate) fn new(rx: mpsc::UnboundedReceiver<Event>) -> Self {
        Self { rx }
    }

    /// Waits for the next event.
    ///
    /// Returns `None` once the core has shut down and every event was delivered.
    pub async fn recv(&mut self) -> Option<Event> {
        self.rx.recv().await
    }

    /// Waits for the next event, blocking the calling thread.
    ///
    /// Meant for a plain thread that forwards events to the interface. Returns `None` once the
    /// core has shut down and every event was delivered.
    ///
    /// # Panics
    ///
    /// When called from inside an async runtime; use [`Events::recv`] there.
    pub fn blocking_recv(&mut self) -> Option<Event> {
        self.rx.blocking_recv()
    }

    /// Returns the next event if one is already waiting, without blocking.
    ///
    /// `None` means either "nothing yet" or "the stream has ended"; [`Events::is_finished`]
    /// tells them apart.
    pub fn try_recv(&mut self) -> Option<Event> {
        self.rx.try_recv().ok()
    }

    /// Whether the stream has ended: the core has shut down and no event is left to read.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.rx.is_closed() && self.rx.is_empty()
    }
}

/// The core's side of the event stream.
#[derive(Debug, Clone)]
pub(crate) struct EventSink {
    tx: mpsc::UnboundedSender<Event>,
}

impl EventSink {
    pub(crate) fn new(tx: mpsc::UnboundedSender<Event>) -> Self {
        Self { tx }
    }

    /// Emits `event`. An interface that stopped listening is not an error for the core: the event
    /// is dropped and the core carries on.
    pub(crate) fn emit(&self, event: Event) {
        if self.tx.send(event).is_err() {
            tracing::debug!("event dropped: nobody is listening any more");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Phase;

    fn ready() -> Event {
        Event::Status(Status {
            phase: Phase::Ready,
            accounts: 0,
        })
    }

    fn pair() -> (EventSink, Events) {
        let (tx, rx) = mpsc::unbounded_channel();
        (EventSink::new(tx), Events::new(rx))
    }

    #[test]
    fn every_event_names_its_kind_without_its_contents() {
        assert_eq!(ready().kind(), "Status");
        assert_eq!(
            Event::QuitRequested(QuitReason::Terminate).kind(),
            "QuitRequested"
        );
        assert_eq!(
            Event::Appearance(Appearance::default()).kind(),
            "Appearance"
        );
        assert_eq!(Event::Accounts(Vec::new()).kind(), "Accounts");
        let sign_in = Event::SignIn {
            attempt: SignInAttempt::default(),
            state: SignInState::Idle,
        };
        assert_eq!(sign_in.kind(), "SignIn");
    }

    #[test]
    fn events_arrive_in_the_order_they_were_emitted() {
        let (sink, mut events) = pair();
        sink.emit(ready());
        sink.emit(Event::QuitRequested(QuitReason::Interrupt));
        sink.emit(Event::QuitRequested(QuitReason::Terminate));
        assert_eq!(events.try_recv(), Some(ready()));
        assert_eq!(
            events.try_recv(),
            Some(Event::QuitRequested(QuitReason::Interrupt))
        );
        assert_eq!(
            events.try_recv(),
            Some(Event::QuitRequested(QuitReason::Terminate))
        );
    }

    #[test]
    fn an_open_empty_stream_is_not_finished() {
        let (_sink, mut events) = pair();
        assert_eq!(events.try_recv(), None);
        assert!(!events.is_finished());
    }

    #[test]
    fn a_closed_stream_is_finished_only_after_its_last_event_was_read() {
        let (sink, mut events) = pair();
        sink.emit(ready());
        drop(sink);
        assert!(!events.is_finished(), "one event is still waiting");
        assert_eq!(events.try_recv(), Some(ready()));
        assert!(events.is_finished());
        assert_eq!(events.try_recv(), None);
        assert_eq!(events.blocking_recv(), None);
    }

    #[test]
    fn every_clone_of_the_sink_feeds_the_same_stream() {
        let (sink, mut events) = pair();
        let clone = sink.clone();
        sink.emit(ready());
        clone.emit(Event::QuitRequested(QuitReason::Terminate));
        drop(sink);
        assert!(!events.is_finished(), "the clone keeps the stream open");
        drop(clone);
        assert_eq!(events.try_recv(), Some(ready()));
        assert_eq!(
            events.try_recv(),
            Some(Event::QuitRequested(QuitReason::Terminate))
        );
        assert!(events.is_finished());
    }

    #[test]
    fn emitting_after_the_reader_is_gone_is_not_an_error() {
        let (sink, events) = pair();
        drop(events);
        // Must not panic; the event is dropped.
        sink.emit(ready());
        sink.emit(Event::QuitRequested(QuitReason::Interrupt));
    }

    #[test]
    fn recv_returns_none_at_the_end_of_the_stream() {
        let (sink, mut events) = pair();
        sink.emit(ready());
        drop(sink);
        let received = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(async {
                let first = events.recv().await;
                let second = events.recv().await;
                (first, second)
            });
        assert_eq!(received, (Some(ready()), None));
    }
}
