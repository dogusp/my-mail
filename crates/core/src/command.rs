//! Commands: what the interface asks the core to do.

use tokio::sync::mpsc;

use crate::CoreError;
use crate::accounts::{
    AccountChange, AddingCommand, BesideCommand, ParentWindow, PermissionCommand, SignInAttempt,
    SignInTarget,
};
use crate::agenda::AgendaCommand;
use crate::app::AppCommand;
use crate::calendar::CalendarCommand;
use crate::chooser::FileChoice;
use crate::contacts::ContactsCommand;
use crate::export::ExportCommand;
use crate::import::ImportCommand;
use crate::keys::{KeysCommand, KeysTask};
use crate::mail::MailCommand;
use crate::notify::NotifyCommand;
use crate::reading::ReadingCommand;
use crate::replies::RepliesCommand;
use crate::rules::RulesCommand;
use crate::search::SearchCommand;
use crate::settings::SettingChange;
use crate::storage::StorageCommand;
use crate::writing::WritingCommand;
use my_mail_model::AccountId;

/// A request from the interface to the core.
///
/// Commands are fire-and-forget: sending one never blocks and never waits for the work. The core
/// answers, when there is something to say, with [`Event`](crate::Event)s.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Command {
    /// Report the current [`Status`](crate::Status); answered with
    /// [`Event::Status`](crate::Event::Status).
    QueryStatus,

    /// Report the accounts; answered with [`Event::Accounts`](crate::Event::Accounts), and with
    /// [`Event::Keyring`](crate::Event::Keyring) while their sign-ins can't be read.
    QueryAccounts,

    /// Add an account: start a sign-in in the browser (`docs/DESIGN.md` §3.3). Replaces a
    /// sign-in in progress. Answered with [`Event::SignIn`](crate::Event::SignIn) states, from
    /// [`WaitingForBrowser`](crate::SignInState::WaitingForBrowser) on; an organisation's
    /// registration that does not parse is answered at once with
    /// [`SignInFailure::InvalidRegistration`](crate::SignInFailure::InvalidRegistration).
    StartSignIn {
        /// Its number, a new one.
        attempt: SignInAttempt,
        /// Whose app registration signs in.
        target: SignInTarget,
        /// The window the browser is opened for.
        window: ParentWindow,
    },

    /// Sign an account in again ("Sign in again"): the same registration, with its address
    /// filled in. The person who signs in must be the same; another one ends in
    /// [`SignInFailure::WrongAccount`](crate::SignInFailure::WrongAccount) and changes nothing.
    SignInAgain {
        /// Its number, a new one.
        attempt: SignInAttempt,
        /// The account.
        account: AccountId,
        /// The window the browser is opened for.
        window: ParentWindow,
    },

    /// Open the sign-in page in the browser again ("Open it again", "Try again" in state 2).
    /// Ignored when no sign-in waits for the browser.
    OpenSignInPage {
        /// The window the browser is opened for.
        window: ParentWindow,
    },

    /// Stop the sign-in in progress ("Cancel"; also closing the sign-in screen). Answered with
    /// [`SignInState::Idle`](crate::SignInState::Idle). A sign-in whose answer is already being
    /// saved still finishes: the account appears in the list. Ignored when another one was started since.
    CancelSignIn {
        /// The one to stop.
        attempt: SignInAttempt,
    },

    /// Save the sign-in held while the keyring was locked ("Continue" in state 9). Ignored
    /// unless a sign-in is held.
    ContinueSignIn,

    /// Add an account by its address, whoever has its mail (`docs/DESIGN.md` §3.32). Answered with
    /// [`Event::Adding`](crate::Event::Adding). It and the sign-in above are one: starting either ends the other.
    Adding(AddingCommand),

    /// Find or change the calendars and contacts beside an account's mail server. Answered with
    /// [`Event::Beside`](crate::Event::Beside); nothing is answered for an account that is not in the list.
    Beside(BesideCommand),

    /// Say what an account allows beyond its mail, or ask for more in the browser. Answered with
    /// [`Event::Permissions`](crate::Event::Permissions) and the events of a sign-in.
    Permission(PermissionCommand),

    /// Say what an account's own page shows. Answered with [`Event::AccountPage`](crate::Event::AccountPage); nothing is
    /// answered for an account that is not in the list.
    ShowAccount {
        /// The account.
        account: AccountId,
    },

    /// Change something on an account's own page. Answered as [`Command::ShowAccount`], and with
    /// [`Event::Accounts`](crate::Event::Accounts) when its name is another now.
    ChangeAccount {
        /// The account.
        account: AccountId,
        /// What.
        change: AccountChange,
    },

    /// Move an account to `position` among the visible accounts (0 is the top; a position past
    /// the end is the end). Answered with [`Event::Accounts`](crate::Event::Accounts) and
    /// [`Event::AccountMoved`](crate::Event::AccountMoved).
    MoveAccount {
        /// The account.
        account: AccountId,
        /// Where it goes.
        position: usize,
    },

    /// Find out what removing an account would lose, to ask the user before it
    /// ([`Command::RemoveAccount`] asks nothing). Nothing is changed. Answered with
    /// [`Event::Removal`](crate::Event::Removal), or with
    /// [`Event::AccountsProblem`](crate::Event::AccountsProblem) when the database cannot say; for an
    /// account that is not in the list, with [`Event::Accounts`](crate::Event::Accounts).
    DescribeRemoval {
        /// The account.
        account: AccountId,
    },

    /// Remove an account. It disappears from the list at once and
    /// [`Event::AccountRemoved`](crate::Event::AccountRemoved) asks for the Undo toast; it is
    /// deleted (its keyring entry and its data) when the interface sends
    /// [`Command::FinishRemovingAccount`] or the core stops, never before.
    RemoveAccount {
        /// The account.
        account: AccountId,
    },

    /// Bring back a removed account (Undo). Too late once its removal was finished.
    UndoRemoveAccount {
        /// The account.
        account: AccountId,
    },

    /// The Undo toast of a removed account went away without Undo (its time ran out, it was
    /// dismissed, or another toast replaced it): finish the removal now.
    FinishRemovingAccount {
        /// The account.
        account: AccountId,
    },

    /// Open the system's keyring: "Unlock…" and "Try again" in the bar over the list
    /// (`docs/DESIGN.md` §3.48). The system may ask in a window of its own; nothing else brings that window up while my-mail
    /// starts. Answered with [`Event::Keyring`](crate::Event::Keyring); ignored while the answer to an earlier one is to come.
    UnlockKeyring,

    /// "Not now" on the card before macOS asks for the password (`docs/DESIGN.md` §3.46): the keyring counts as locked from here on.
    /// Answered with [`Event::Keyring`](crate::Event::Keyring); ignored when nothing of the kind is to be asked.
    LeaveKeyring,

    /// Report the settings; answered with [`Event::Settings`](crate::Event::Settings).
    QuerySettings,

    /// Change a setting. It holds at once, is kept between runs, and is answered with
    /// [`Event::Settings`](crate::Event::Settings) unless it was so already.
    ChangeSetting(SettingChange),

    /// Let the user choose where files go, in the system's file chooser. Answered with
    /// [`Event::FileChosen`](crate::Event::FileChosen).
    ChooseFile {
        /// Comes back with the answer.
        request: u64,
        /// What is to be chosen.
        choice: FileChoice,
        /// The window the chooser belongs to.
        window: ParentWindow,
    },

    /// Something about mail: the folder pane, the message list, the sync. Answered with
    /// [`Event::Mail`](crate::Event::Mail).
    Mail(MailCommand),

    /// Something about the messages being read: the reading pane, attachments, invitations. Answered
    /// with [`Event::Reading`](crate::Event::Reading).
    Reading(ReadingCommand),

    /// Something about the mails being written, the outbox or the signatures. Answered with
    /// [`Event::Writing`](crate::Event::Writing).
    Writing(WritingCommand),

    /// Something about the agenda and the next-meeting card. Answered with
    /// [`Event::Agenda`](crate::Event::Agenda).
    Agenda(AgendaCommand),

    /// Something about the calendar's views. Answered with
    /// [`Event::Calendar`](crate::Event::Calendar).
    Calendar(CalendarCommand),

    /// Something about the contacts. Answered with
    /// [`Event::Contacts`](crate::Event::Contacts).
    Contacts(ContactsCommand),

    /// About the application itself: how it starts, mail links, the first days; answered with
    /// [`Event::App`](crate::Event::App).
    App(AppCommand),

    /// The room mail takes on this computer; answered with
    /// [`Event::Storage`](crate::Event::Storage).
    Storage(StorageCommand),

    /// About the accounts' automatic replies; answered with
    /// [`Event::Replies`](crate::Event::Replies).
    Replies(RepliesCommand),

    /// About the rules for new mail; answered with [`Event::Rules`](crate::Event::Rules).
    Rules(RulesCommand),
    /// Old mail that is brought in from files; answered with
    /// [`Event::Import`](crate::Event::Import).
    Import(ImportCommand),
    /// Something about saving mail as files. Answered with
    /// [`Event::Export`](crate::Event::Export).
    Export(ExportCommand),

    /// What the notifications have to know of the interface. What the user does with one comes as
    /// [`Event::Notify`](crate::Event::Notify).
    Notify(NotifyCommand),

    /// Something about the search. Answered with [`Event::Search`](crate::Event::Search).
    Search(SearchCommand),

    /// Something about keys for signed and encrypted mail; answered with [`Event::Keys`](crate::Event::Keys). The number comes
    /// back with every answer to it.
    Keys(KeysTask, KeysCommand),
}

/// What travels on the command channel: the interface's commands, and the core's own request to
/// stop, which is queued behind them so that every command sent before it is still handled.
#[derive(Debug)]
pub(crate) enum Message {
    Command(Command),
    Shutdown,
}

/// Sends [`Command`]s to a running [`Core`](crate::Core).
///
/// Cheap to clone; every clone talks to the same core. Sending never blocks, so it is safe on the
/// interface's thread.
#[derive(Debug, Clone)]
pub struct CommandSender {
    tx: mpsc::UnboundedSender<Message>,
}

impl CommandSender {
    pub(crate) fn new(tx: mpsc::UnboundedSender<Message>) -> Self {
        Self { tx }
    }

    /// Queues `command` for the core.
    ///
    /// A command that was accepted (this returned `Ok`) is always handled, even when the core is
    /// asked to shut down right after.
    ///
    /// # Errors
    ///
    /// [`CoreError::Stopped`] when the core has shut down and accepts no more commands.
    pub fn send(&self, command: Command) -> Result<(), CoreError> {
        self.tx
            .send(Message::Command(command))
            .map_err(|_| CoreError::Stopped)
    }

    /// Whether the core still accepts commands.
    #[must_use]
    pub fn is_open(&self) -> bool {
        !self.tx.is_closed()
    }

    pub(crate) fn request_shutdown(&self) -> bool {
        self.tx.send(Message::Shutdown).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn send_queues_the_command() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sender = CommandSender::new(tx);
        sender.send(Command::QueryStatus).unwrap();
        assert!(matches!(
            rx.try_recv(),
            Ok(Message::Command(Command::QueryStatus))
        ));
    }

    #[test]
    fn a_shutdown_request_is_queued_behind_earlier_commands() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sender = CommandSender::new(tx);
        sender.send(Command::QueryStatus).unwrap();
        assert!(sender.request_shutdown());
        assert!(matches!(rx.try_recv(), Ok(Message::Command(_))));
        assert!(matches!(rx.try_recv(), Ok(Message::Shutdown)));
    }

    #[test]
    fn a_closed_channel_refuses_commands_and_shutdown_requests() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let sender = CommandSender::new(tx);
        assert!(sender.is_open());
        rx.close();
        assert!(!sender.is_open());
        assert!(matches!(
            sender.send(Command::QueryStatus),
            Err(CoreError::Stopped)
        ));
        assert!(!sender.request_shutdown());
    }

    #[test]
    fn a_dropped_receiver_closes_every_clone() {
        let (tx, rx) = mpsc::unbounded_channel();
        let sender = CommandSender::new(tx);
        let clone = sender.clone();
        drop(rx);
        for sender in [sender, clone] {
            assert!(!sender.is_open());
            assert!(matches!(
                sender.send(Command::QueryStatus),
                Err(CoreError::Stopped)
            ));
        }
    }

    #[test]
    fn account_commands_name_no_one_in_debug() {
        let command = Command::StartSignIn {
            attempt: SignInAttempt::next(),
            target: SignInTarget::Organisation {
                client_id: "a client".into(),
                tenant: "contoso.example".into(),
            },
            window: ParentWindow::none(),
        };
        let text = format!("{command:?}");
        assert!(!text.contains("contoso"), "{text}");
        assert_eq!(command.clone(), command);
    }

    #[test]
    fn commands_compare_and_clone() {
        let command = Command::QueryStatus;
        assert_eq!(command.clone(), Command::QueryStatus);
        assert_eq!(format!("{command:?}"), "QueryStatus");
    }
}
