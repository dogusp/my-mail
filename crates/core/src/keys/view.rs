//! What the interface asks about keys, and what it is told. The words are the interface's.

use std::fmt;
use std::path::PathBuf;

use my_mail_model::{AccountId, Timestamp};
pub use my_mail_store::{AskPassphrase, OwnKeyId};

use super::entries::NoStore;
use super::locksmith::NoPassphrase;
use super::own::NotDone;
use super::workshop::{Easy, Fault, KeyFacts, LeftOut};
use crate::accounts::TypedPassword;

/// What the user does with keys (`docs/DESIGN.md` §3.41).
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeysCommand {
    /// The page Encryption was opened, or "Try again" pressed on it: answered with [`KeysEvent::Page`], and again after every
    /// change until [`KeysCommand::Close`].
    Open,
    /// It was closed.
    Close,
    /// "Make a new key" for this account.
    Make {
        /// Whose key it is to be.
        account: AccountId,
        /// The passphrase the user chose, if he is to be asked for it ([`KeysPage::asks`]).
        passphrase: Option<TypedPassword>,
    },
    /// "I have a key or certificate".
    BringIn {
        /// The file that was chosen.
        file: PathBuf,
        /// The password of the file; empty at first.
        password: TypedPassword,
        /// The passphrase for it here, as in [`KeysCommand::Make`].
        passphrase: Option<TypedPassword>,
    },
    /// "Save the backup…".
    BackUp {
        /// Of this key.
        key: OwnKeyId,
        /// The passphrase of the backup.
        password: TypedPassword,
        /// Where it goes. The user agreed that what is there is replaced.
        to: PathBuf,
    },
    /// The passphrase of a key, after [`KeyTrouble::Ask`]. What had to wait for it is asked for again after [`KeysDone::Unlocked`].
    Unlock {
        /// Which key.
        key: OwnKeyId,
        /// What was typed.
        passphrase: TypedPassword,
        /// "Keep it unlocked until my-mail closes".
        until_closed: bool,
    },
    /// "Ask for the passphrase".
    AskWhen {
        /// When.
        asks: AskPassphrase,
        /// The passphrase of the keys that follow, unless it is [`AskPassphrase::Never`].
        passphrase: Option<TypedPassword>,
    },
    /// A key gets its usual life anew.
    Renew {
        /// Which key.
        key: OwnKeyId,
    },
    /// Removes a key for good. The user was asked.
    Remove {
        /// Which key.
        key: OwnKeyId,
    },
    /// "Send it along with my messages".
    SendAlong {
        /// Which key.
        key: OwnKeyId,
        /// Whether.
        goes_along: bool,
    },
    /// "In a week", on the reminder that is shown.
    RemindLater {
        /// Which key it is about.
        key: OwnKeyId,
    },
}

impl fmt::Debug for KeysCommand {
    /// What is asked for, without passphrases, files and accounts.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Open => "Open",
            Self::Close => "Close",
            Self::Make { .. } => "Make",
            Self::BringIn { .. } => "BringIn",
            Self::BackUp { .. } => "BackUp",
            Self::Unlock { .. } => "Unlock",
            Self::AskWhen { .. } => "AskWhen",
            Self::Renew { .. } => "Renew",
            Self::Remove { .. } => "Remove",
            Self::SendAlong { .. } => "SendAlong",
            Self::RemindLater { .. } => "RemindLater",
        })
    }
}

/// What there is to say about keys.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeysEvent {
    /// The page as it is now.
    Page(KeysPage),
    /// What was asked for is done.
    Done(KeysDone),
    /// It is not, and everything is as it was.
    NotDone {
        /// What was asked for.
        what: KeysWork,
        /// Why not.
        why: KeyTrouble,
    },
    /// The bar over the list, or none.
    Reminder(Option<KeyReminder>),
}

impl KeysEvent {
    /// Its name, without what is in it.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Page(_) => "Keys::Page",
            Self::Done(_) => "Keys::Done",
            Self::NotDone { .. } => "Keys::NotDone",
            Self::Reminder(_) => "Keys::Reminder",
        }
    }
}

/// Something with a key that takes a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeysWork {
    /// [`KeysCommand::Make`].
    Make,
    /// [`KeysCommand::BringIn`].
    BringIn,
    /// [`KeysCommand::BackUp`].
    BackUp(OwnKeyId),
    /// [`KeysCommand::Unlock`].
    Unlock(OwnKeyId),
    /// [`KeysCommand::AskWhen`].
    AskWhen,
    /// [`KeysCommand::Renew`].
    Renew(OwnKeyId),
    /// [`KeysCommand::Remove`].
    Remove(OwnKeyId),
    /// [`KeysCommand::SendAlong`] and [`KeysCommand::RemindLater`].
    Choose(OwnKeyId),
    /// What my-mail does by itself for the keys after a start. It is tried again, and told once until it works.
    Upkeep,
}

/// What was done.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeysDone {
    /// "Your key is ready."
    Made(OwnKeyId),
    /// What came of a file.
    BroughtIn {
        /// The keys that are here now, or have more than they had.
        keys: Vec<OwnKeyId>,
        /// Keys that were here already, with all of what is in the file.
        before: Vec<OwnKeyId>,
        /// Keys that couldn't be taken, each with why.
        not_taken: Vec<KeyTrouble>,
        /// What else was in the file. "Keep the old file."
        left_out: Vec<LeftOut>,
    },
    /// "Backup saved", at this key.
    BackedUp(OwnKeyId),
    /// It can be used now.
    Unlocked(OwnKeyId),
    /// The setting is changed. These keys could not follow and are kept as before.
    Asks {
        /// When it is asked now.
        asks: AskPassphrase,
        /// Each with why.
        left: Vec<(OwnKeyId, KeyTrouble)>,
    },
    /// It has a new end.
    Renewed(OwnKeyId),
    /// It is gone.
    Removed(OwnKeyId),
}

/// Why something with a key was not done.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyTrouble {
    /// "That isn't the password of this file", or not the passphrase of the key.
    WrongPassphrase,
    /// The new passphrase is easy to guess.
    Easy(Easy),
    /// "At least 12 characters."
    TooShort,
    /// The user has to give the passphrase of this key first ([`KeysCommand::Unlock`]).
    Ask,
    /// A passphrase for the new key is needed, as the user is to be asked for it.
    NoPassphrase,
    /// The keyring is locked.
    KeyringLocked,
    /// There is no keyring.
    KeyringMissing,
    /// The keyring is open, and the passphrase isn't in it any more.
    PassphraseGone,
    /// The file is damaged, or was changed.
    BadFile,
    /// It has no private key in it.
    OnlyPublic,
    /// The private key, or the part this needs, is kept elsewhere.
    KeptElsewhere,
    /// It asks for far more than a key needs.
    TooLarge,
    /// It is of these kinds, which my-mail can't use ([`key_kind_name`]). None when it can't be told.
    Unusable(Vec<u8>),
    /// The file can't be read, or the backup not be written there: this is what the system said.
    File(FileTrouble),
    /// Another my-mail changed it meanwhile.
    Changed,
    /// It was taken back for good, and only opens old mail.
    Withdrawn,
    /// The key can't be read any more.
    Damaged,
    /// A damaged file of keys is kept, and may have this key too. It has to go first.
    InDamagedFile,
    /// The disk is full.
    DiskFull,
    /// Encryption doesn't work on this computer; technical words for "Details".
    NotHere(String),
    /// Something else went wrong; the log says what.
    Failed,
}

/// What is wrong with a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileTrouble {
    /// It isn't there, or its folder isn't.
    NotFound,
    /// That isn't allowed.
    NotAllowed,
    /// Anything else.
    Other,
}

impl From<NoStore> for KeyTrouble {
    fn from(why: NoStore) -> Self {
        match why {
            NoStore::Locked => Self::KeyringLocked,
            NoStore::Missing => Self::KeyringMissing,
            NoStore::Unreadable => Self::PassphraseGone,
        }
    }
}

impl From<Fault> for KeyTrouble {
    fn from(fault: Fault) -> Self {
        match fault {
            Fault::WrongPassphrase => Self::WrongPassphrase,
            Fault::Easy(easy) => Self::Easy(easy),
            Fault::TooShort => Self::TooShort,
            Fault::BadFile => Self::BadFile,
            Fault::OnlyPublic => Self::OnlyPublic,
            Fault::KeptElsewhere => Self::KeptElsewhere,
            Fault::TooLarge => Self::TooLarge,
            Fault::Unusable(kinds) => Self::Unusable(kinds),
            Fault::NotHere(why) => Self::NotHere(why),
            Fault::Broken => Self::Failed,
        }
    }
}

impl From<NotDone> for KeyTrouble {
    fn from(why: NotDone) -> Self {
        use my_mail_store::StoreError;

        use super::backup::NotWritten;
        match why {
            NotDone::Fault(fault) => fault.into(),
            NotDone::Passphrase(NoPassphrase::Ask) => Self::Ask,
            NotDone::Passphrase(NoPassphrase::Gone) => Self::PassphraseGone,
            // One that says "saved" and has something else is one that failed.
            NotDone::NotSaved(NoStore::Unreadable) => Self::Failed,
            NotDone::Passphrase(NoPassphrase::Store(why)) | NotDone::NotSaved(why) => why.into(),
            NotDone::NoWords => Self::NoPassphrase,
            NotDone::Changed => Self::Changed,
            NotDone::Withdrawn => Self::Withdrawn,
            NotDone::NotWritten(NotWritten::DiskFull)
            | NotDone::Store(StoreError::DiskFull { .. }) => Self::DiskFull,
            NotDone::NotWritten(NotWritten::NotAllowed) => Self::File(FileTrouble::NotAllowed),
            NotDone::NotWritten(NotWritten::NoFolder) => Self::File(FileTrouble::NotFound),
            NotDone::NotWritten(NotWritten::Other(_)) => Self::File(FileTrouble::Other),
            NotDone::Store(StoreError::KeyDamaged(_)) => Self::Damaged,
            NotDone::Store(StoreError::KeyInDamagedFile) => Self::InDamagedFile,
            NotDone::Store(error) => {
                tracing::warn!(%error, "something could not be done with a key");
                Self::Failed
            }
        }
    }
}

/// The page Encryption.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeysPage {
    /// Our own keys, the oldest first.
    pub keys: Vec<KeyRow>,
    /// "Ask for the passphrase".
    pub asks: AskPassphrase,
    /// Files of keys that were damaged and are kept.
    pub damaged_files: usize,
    /// Why nothing works, if so.
    pub problem: Option<KeyTrouble>,
}

/// One of our own keys on the page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyRow {
    /// Its number, for commands.
    pub key: OwnKeyId,
    /// The accounts whose mail is written with it. None for one that only opens old mail.
    pub accounts: Vec<AccountId>,
    /// What it is. `None` when that can't be found out.
    pub facts: Option<KeyFacts>,
    /// How it is.
    pub state: KeyState,
    /// Whether it was made here.
    pub is_made_here: bool,
    /// "Send it along with my messages".
    pub goes_along: bool,
    /// Whether it was put on the public list.
    pub is_published: bool,
    /// When it came.
    pub added_at: Timestamp,
    /// When a backup was last saved.
    pub backed_up_at: Option<Timestamp>,
}

/// How a key of our own is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyState {
    /// It can be used.
    Good,
    /// "Your key can't be unlocked": the keyring is open, and its passphrase isn't in it any more.
    PassphraseGone,
    /// It can't be read any more, and waits for its backup.
    Damaged,
    /// It was taken back, and only opens old mail.
    Withdrawn,
}

/// A bar over the list. Only the most urgent is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyReminder {
    /// "There is no backup of your key".
    NoBackup {
        /// Which key.
        key: OwnKeyId,
        /// The account it writes for.
        account: Option<AccountId>,
    },
    /// "Your certificate ends", or a key that can't be renewed here.
    Ends {
        /// Which key.
        key: OwnKeyId,
        /// The account it writes for.
        account: Option<AccountId>,
        /// When, in seconds since 1970. It may be over.
        until: i64,
    },
}

/// What a kind of key is called: `RSA`, `ElGamal`. The numbers are those of OpenPGP. `None` for one that has no name here.
#[must_use]
pub fn key_kind_name(kind: u8) -> Option<&'static str> {
    super::locksmith::kind_name(kind)
}
