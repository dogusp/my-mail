//! What the interface asks about keys, and what it is told. The words are the interface's.

use std::collections::BTreeSet;
use std::fmt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use my_mail_model::{AccountId, DisplayName, DraftId, Timestamp};
pub use my_mail_store::{
    AskPassphrase, CompanyId, DamagedFile, KeyKind, KeyRef, KeyWord, OwnKeyId,
};

use super::entries::NoStore;
use super::locksmith::NoPassphrase;
use super::own::NotDone;
use super::workshop::{Easy, Fault, KeyFacts, KeyOver, KeyPlace, LeftOut, PlaceTrouble};
use crate::accounts::{ParentWindow, TypedPassword};

/// The number of one thing that was asked for. **Every answer carries that of what it answers**, so that it can't be taken for the
/// answer to anything else: to a dialog that was closed meanwhile, or for another key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct KeysTask(u64);

impl KeysTask {
    /// A number nothing else has while my-mail runs.
    #[must_use]
    pub fn next() -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        Self(LAST.fetch_add(1, Ordering::Relaxed))
    }
}

/// What the user does with keys (`docs/DESIGN.md` §3.41).
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeysCommand {
    /// The page Encryption was opened, or "Try again" pressed on it: answered with [`KeysEvent::Page`], and again after every
    /// change until [`KeysCommand::Close`].
    Open,
    /// It was closed.
    Close,
    /// Tells [`KeysEvent::Reminder`] as it is now: whoever shows it wasn't there yet when it was told.
    AskReminder,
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
    /// How many messages need a key, for the question before it is removed. Answered with [`KeysEvent::Counted`], or **not at all** when
    /// nobody can say: the question doesn't wait for it.
    CountMessages {
        /// Which key. Each is counted for itself, older ones too.
        key: OwnKeyId,
    },
    /// Removes a key for good. The user was asked.
    Remove {
        /// Which key.
        key: OwnKeyId,
        /// The drafts and messages the user agreed to lose with it, after [`KeyTrouble::NeededByDrafts`]; none at first. With any other
        /// one the key stays, and the answer has them all.
        with_drafts: BTreeSet<DraftId>,
    },
    /// "Send it along with my messages".
    SendAlong {
        /// Which key.
        key: OwnKeyId,
        /// Whether.
        goes_along: bool,
    },
    /// "In a month", on the reminder that there is no backup. The first one comes a week after the key was made.
    RemindLater {
        /// Which key it is about.
        key: OwnKeyId,
    },
    /// "Put it on the public list", once.
    Publish {
        /// Which key.
        key: OwnKeyId,
        /// For the address of this account.
        account: AccountId,
    },
    /// "Look": asks this person's mail domain and the public list. **The only command that asks anybody for a key.** Answered with
    /// [`KeysEvent::Looked`].
    Look {
        /// Whose key.
        address: String,
    },
    /// "A file they gave you". What is in it for this person is kept.
    AddFromFile {
        /// Whose key.
        address: String,
        /// The file that was chosen.
        file: PathBuf,
    },
    /// "Use it": keeps the key that was [offered](Looked::offer) last for this person. Nobody has compared it then.
    UseFound {
        /// Whose key.
        address: String,
    },
    /// The page "People's keys" was opened, or "Try again" pressed on it: answered with [`KeysEvent::People`], and again after every
    /// change until [`KeysCommand::ClosePeople`]. It asks nobody.
    OpenPeople,
    /// It was closed.
    ClosePeople,
    /// "Add from a file…" on that page: whoever the file has a key for. Answered with [`KeysDone::PeopleAdded`] or
    /// [`KeysDone::CompanyFound`].
    AddPeople {
        /// The file that was chosen.
        file: PathBuf,
    },
    /// "They match", or "They don't".
    SayOfKey {
        /// Whose key it is said to be.
        address: String,
        /// The key whose groups were on the screen.
        key: KeyRef,
        /// What the user found.
        word: KeyWord,
    },
    /// "Always encrypt to …".
    AlwaysEncrypt {
        /// To whom.
        address: String,
        /// Whether.
        is_on: bool,
    },
    /// "Save as a file…" on somebody's page.
    SavePublic {
        /// Which key.
        key: KeyRef,
        /// Where it goes. The user agreed that what is there is replaced.
        to: PathBuf,
    },
    /// "Remove" on somebody's page: every key of theirs. That one was not theirs is still known after it.
    RemovePerson {
        /// Whose keys.
        address: String,
    },
    /// "Trust it", to a question of [`KeysDone::CompanyFound`].
    TrustCompany {
        /// The number of that answer.
        asked: KeysTask,
        /// Which of its certificates.
        company: CompanyId,
    },
    /// "Remove" on a company's row.
    RemoveCompany {
        /// Which.
        company: CompanyId,
    },
    /// "Delete it", of the damaged files that are kept ([`KeysPage::damaged_files`]). The user was asked: what is only there is gone.
    DeleteDamaged {
        /// Those he was asked about, as they were then. When anything of it is no longer so, nothing is deleted.
        files: Vec<DamagedFile>,
    },
    /// "Show the folder" they are in.
    ShowDamaged {
        /// The window it is asked from.
        window: ParentWindow,
    },
    /// "Undo" after [`KeysDone::PersonRemoved`] or [`KeysDone::CompanyRemoved`].
    UndoRemoval {
        /// The number of that answer.
        removal: KeysTask,
    },
}

impl fmt::Debug for KeysCommand {
    /// What is asked for, without passphrases, files and accounts.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Open => "Open",
            Self::Close => "Close",
            Self::AskReminder => "AskReminder",
            Self::Make { .. } => "Make",
            Self::BringIn { .. } => "BringIn",
            Self::BackUp { .. } => "BackUp",
            Self::Unlock { .. } => "Unlock",
            Self::AskWhen { .. } => "AskWhen",
            Self::Renew { .. } => "Renew",
            Self::CountMessages { .. } => "CountMessages",
            Self::Remove { .. } => "Remove",
            Self::SendAlong { .. } => "SendAlong",
            Self::RemindLater { .. } => "RemindLater",
            Self::Publish { .. } => "Publish",
            Self::Look { .. } => "Look",
            Self::AddFromFile { .. } => "AddFromFile",
            Self::UseFound { .. } => "UseFound",
            Self::OpenPeople => "OpenPeople",
            Self::ClosePeople => "ClosePeople",
            Self::AddPeople { .. } => "AddPeople",
            Self::SayOfKey { .. } => "SayOfKey",
            Self::AlwaysEncrypt { .. } => "AlwaysEncrypt",
            Self::SavePublic { .. } => "SavePublic",
            Self::RemovePerson { .. } => "RemovePerson",
            Self::TrustCompany { .. } => "TrustCompany",
            Self::RemoveCompany { .. } => "RemoveCompany",
            Self::DeleteDamaged { .. } => "DeleteDamaged",
            Self::ShowDamaged { .. } => "ShowDamaged",
            Self::UndoRemoval { .. } => "UndoRemoval",
        })
    }
}

/// What there is to say about keys.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeysEvent {
    /// The page as it is now.
    Page(KeysPage),
    /// The page "People's keys" as it is now.
    People(PeoplePage),
    /// What was asked for is done.
    Done {
        /// What it answers.
        task: KeysTask,
        /// What was done.
        done: KeysDone,
    },
    /// It is not, and everything is as it was.
    NotDone {
        /// What it answers. Nobody asked for [`KeysWork::Upkeep`], so that has a number nobody knows.
        task: KeysTask,
        /// What was asked for.
        what: KeysWork,
        /// Why not.
        why: KeyTrouble,
    },
    /// What came of [`KeysCommand::Look`].
    Looked {
        /// What it answers.
        task: KeysTask,
        /// What was found.
        looked: Looked,
    },
    /// What came of [`KeysCommand::CountMessages`].
    Counted {
        /// What it answers.
        task: KeysTask,
        /// So many encrypted messages were opened with the key **on this computer**. One that was never opened here doesn't say which key
        /// it needs, so there may be more.
        messages: u32,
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
            Self::People(_) => "Keys::People",
            Self::Done { .. } => "Keys::Done",
            Self::NotDone { .. } => "Keys::NotDone",
            Self::Looked { .. } => "Keys::Looked",
            Self::Counted { .. } => "Keys::Counted",
            Self::Reminder(_) => "Keys::Reminder",
        }
    }
}

/// Something with a key that takes a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeysWork {
    /// [`KeysCommand::Make`], for this account.
    Make(AccountId),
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
    /// [`KeysCommand::Publish`].
    Publish(OwnKeyId),
    /// [`KeysCommand::Look`].
    Look,
    /// [`KeysCommand::AddFromFile`].
    AddFromFile,
    /// [`KeysCommand::UseFound`].
    UseFound,
    /// [`KeysCommand::AddPeople`].
    AddPeople,
    /// [`KeysCommand::SayOfKey`].
    SayOfKey,
    /// [`KeysCommand::AlwaysEncrypt`].
    AlwaysEncrypt,
    /// [`KeysCommand::SavePublic`].
    SavePublic,
    /// [`KeysCommand::RemovePerson`].
    RemovePerson,
    /// [`KeysCommand::TrustCompany`].
    TrustCompany(CompanyId),
    /// [`KeysCommand::RemoveCompany`].
    RemoveCompany(CompanyId),
    /// [`KeysCommand::DeleteDamaged`].
    DeleteDamaged,
    /// [`KeysCommand::ShowDamaged`].
    ShowDamaged,
    /// [`KeysCommand::UndoRemoval`].
    UndoRemoval,
    /// [`KeysCommand::SendAlong`] and [`KeysCommand::RemindLater`].
    Choose(OwnKeyId),
    /// What my-mail does by itself for the keys after a start. It is tried again, and told once until it works.
    Upkeep,
}

/// What was done.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeysDone {
    /// "Your key is ready."
    Made {
        /// Whose it is.
        account: AccountId,
        /// Which it is.
        key: OwnKeyId,
    },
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
    /// It is on the public list.
    Published {
        /// Which.
        key: OwnKeyId,
        /// The list asks by mail first, and shows the address after that.
        is_asked: bool,
    },
    /// Somebody's key is here now, never compared.
    Kept {
        /// Whose.
        address: String,
    },
    /// What came of a file with keys of others.
    PeopleAdded {
        /// Whose keys are here now, never compared: their addresses.
        kept: Vec<String>,
        /// Whose could not be used, each with why: an address, or the name of a company.
        not_kept: Vec<(String, KeyTrouble)>,
    },
    /// The file has nobody's key, but certificates that can vouch for others. **Nothing was done**: the user is asked about each, and
    /// [`KeysCommand::TrustCompany`] is his yes.
    CompanyFound(Vec<OfferedCompany>),
    /// It is noted what the user found.
    Said {
        /// Of whom.
        address: String,
        /// Of which key.
        key: KeyRef,
        /// What.
        word: KeyWord,
    },
    /// The switch is so now.
    Always {
        /// To whom.
        address: String,
        /// Whether.
        is_on: bool,
    },
    /// The key is in the file.
    PublicSaved(KeyRef),
    /// Somebody's keys are gone. It can be [undone](KeysCommand::UndoRemoval).
    PersonRemoved {
        /// Whose.
        address: String,
    },
    /// This one may vouch for others from now on, or could already.
    CompanyTrusted(CompanyId),
    /// It no longer may. It can be [undone](KeysCommand::UndoRemoval).
    CompanyRemoved(CompanyId),
    /// No damaged file is kept any more.
    DamagedDeleted,
    /// The folder is on the screen, or the user thought better of it.
    DamagedShown,
    /// What was removed is back.
    Restored,
}

impl fmt::Debug for KeysDone {
    /// What was done, without whose key it was.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::Made { key, .. } => return write!(formatter, "Made({key:?})"),
            Self::BroughtIn {
                keys,
                before,
                not_taken,
                left_out,
            } => {
                return formatter
                    .debug_struct("BroughtIn")
                    .field("keys", keys)
                    .field("before", before)
                    .field("not_taken", not_taken)
                    .field("left_out", left_out)
                    .finish();
            }
            Self::BackedUp(key) => return write!(formatter, "BackedUp({key:?})"),
            Self::Unlocked(key) => return write!(formatter, "Unlocked({key:?})"),
            Self::Asks { asks, left } => return write!(formatter, "Asks({asks:?}, {left:?})"),
            Self::Renewed(key) => return write!(formatter, "Renewed({key:?})"),
            Self::Removed(key) => return write!(formatter, "Removed({key:?})"),
            Self::Published { key, is_asked } => {
                return write!(formatter, "Published({key:?}, {is_asked})");
            }
            Self::Kept { .. } => "Kept",
            Self::PeopleAdded { kept, not_kept } => {
                return write!(formatter, "PeopleAdded({}, {})", kept.len(), not_kept.len());
            }
            Self::CompanyFound(all) => return write!(formatter, "CompanyFound({})", all.len()),
            Self::Said { word, .. } => return write!(formatter, "Said({word:?})"),
            Self::Always { is_on, .. } => return write!(formatter, "Always({is_on})"),
            Self::PublicSaved(_) => "PublicSaved",
            Self::PersonRemoved { .. } => "PersonRemoved",
            Self::CompanyTrusted(_) => "CompanyTrusted",
            Self::CompanyRemoved(_) => "CompanyRemoved",
            Self::DamagedDeleted => "DamagedDeleted",
            Self::DamagedShown => "DamagedShown",
            Self::Restored => "Restored",
        };
        formatter.write_str(name)
    }
}

/// A certificate that can vouch for others, about which the user is asked.
#[derive(Clone, PartialEq, Eq)]
pub struct OfferedCompany {
    /// Which it is.
    pub id: CompanyId,
    /// Whom it names. **Anybody can write any name there**: only the groups say whose it is.
    pub name: DisplayName,
    /// What the user compares with what his company tells him: the digits of its SHA-256.
    pub groups: String,
}

impl fmt::Debug for OfferedCompany {
    /// Without whose it is.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("OfferedCompany(..)")
    }
}

/// What came of looking for somebody's key.
#[derive(Clone, PartialEq, Eq)]
pub struct Looked {
    /// Whose.
    pub address: String,
    /// The one that can be used. **Nobody has checked that it is theirs.**
    pub offer: Option<OfferedKey>,
    /// Copies of keys that are over, each with where it is.
    pub over: Vec<(KeyPlace, KeyOver)>,
    /// A key of which it can't be told whether it is over: where the copy is that hasn't ended.
    pub unclear: Option<KeyPlace>,
    /// Places that told nothing, which is not that they have no key.
    pub silent: Vec<(KeyPlace, PlaceTrouble)>,
}

impl fmt::Debug for Looked {
    /// Without whose it is.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Looked")
            .field("offer", &self.offer)
            .field("over", &self.over)
            .field("silent", &self.silent)
            .finish_non_exhaustive()
    }
}

/// A key that may be somebody's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfferedKey {
    /// Where it is.
    pub place: KeyPlace,
    /// When it ends, in seconds since 1970.
    pub until: Option<i64>,
    /// Another copy of the same key that ended, where and when: this one was renewed.
    pub older: Option<(KeyPlace, i64)>,
    /// Another key of theirs was compared before. That one stays as it is.
    pub is_another: bool,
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
    /// These drafts and messages that wait to be sent are encrypted for this key alone, and would be lost with it.
    NeededByDrafts(BTreeSet<DraftId>),
    /// The disk is full.
    DiskFull,
    /// The file has no key for this person.
    NobodysKey,
    /// The key for this person is over.
    Over(KeyOver),
    /// The user compared the key, and it isn't this person's.
    NotTheirs,
    /// "This certificate can't vouch for others."
    NoAuthority,
    /// The public list couldn't take it.
    List(PlaceTrouble),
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
            NotDone::List(why) => Self::List(why),
            NotDone::NobodysKey => Self::NobodysKey,
            NotDone::Over(why) => Self::Over(why),
            NotDone::NotTheirs => Self::NotTheirs,
            NotDone::NoAuthority => Self::NoAuthority,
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
    /// How many others have a key here.
    pub people: usize,
    /// Files of keys that were damaged and are kept, as they are now.
    pub damaged_files: Vec<DamagedFile>,
    /// Why nothing works, if so.
    pub problem: Option<KeyTrouble>,
}

/// The page "People's keys".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PeoplePage {
    /// Everybody whose key is here, by name.
    pub people: Vec<PersonRow>,
    /// Whom the user lets vouch for others, the first trusted first.
    pub companies: Vec<CompanyRow>,
    /// Why not all of it could be found out, if so. What is here is shown all the same.
    pub problem: Option<KeyTrouble>,
}

/// Somebody whose key is here: one address.
#[derive(Clone, PartialEq, Eq)]
pub struct PersonRow {
    /// The address, as keys are compared by.
    pub address: String,
    /// The name his key says, or none. **Anybody can write any name into a key**: it is never shown without the address.
    pub name: DisplayName,
    /// What stands at the person: that of the first key, or why there is none to use.
    pub state: PersonState,
    /// "Always encrypt to …".
    pub is_always: bool,
    /// His keys: the one that is used first, then the newest first. At least one.
    pub keys: Vec<PersonKey>,
}

impl fmt::Debug for PersonRow {
    /// Without who it is.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PersonRow")
            .field("state", &self.state)
            .field("is_always", &self.is_always)
            .field("keys", &self.keys)
            .finish_non_exhaustive()
    }
}

/// How far the key of somebody is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersonState {
    /// It is being found out.
    NotYet,
    /// "Compared on …".
    Compared(Timestamp),
    /// "Vouched for by …".
    VouchedFor(DisplayName),
    /// "Not compared".
    NotCompared,
    /// "New key, not compared": another one was compared before, and my-mail asks before it uses this one.
    New,
    /// There is no key that can be used, and this is why the last can't.
    Over(KeyOver),
    /// The user compared it, and it isn't theirs.
    NotTheirs,
}

/// One key or certificate of somebody.
#[derive(Clone, PartialEq, Eq)]
pub struct PersonKey {
    /// Which it is, for commands.
    pub key: KeyRef,
    /// What people compare: the fingerprint, or for a certificate the digits of its SHA-256.
    pub groups: String,
    /// When it was first seen with this address.
    pub first_seen: Timestamp,
    /// When last.
    pub last_seen: Timestamp,
    /// Whether the user went for it himself, at a server or in a file. Others came with a mail.
    pub was_asked_for: bool,
    /// How far it is known.
    pub standing: KeyStanding,
    /// Why no mail can be encrypted for it, if so.
    pub over: Option<KeyOver>,
    /// Whether it could be read.
    pub is_read: bool,
}

impl fmt::Debug for PersonKey {
    /// Without its name, by which everybody can find out whose it is.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PersonKey")
            .field("standing", &self.standing)
            .field("over", &self.over)
            .finish_non_exhaustive()
    }
}

/// How far one key is known to be somebody's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyStanding {
    /// It is being found out whether somebody vouches for it.
    NotYet,
    /// The user compared it, and it is not theirs.
    NotTheirs,
    /// Nobody knows more than that it came.
    Seen,
    /// This one, who is trusted for mail, vouches for it.
    Vouched(DisplayName),
    /// The user compared it then.
    Compared(Timestamp),
}

/// Somebody the user lets vouch for others.
#[derive(Clone, PartialEq, Eq)]
pub struct CompanyRow {
    /// Which it is.
    pub id: CompanyId,
    /// The name in the certificate. The user compared its groups before he trusted it.
    pub name: DisplayName,
    /// Since when it is trusted.
    pub since: Timestamp,
    /// When the certificate ended, in seconds since 1970, if it has. It vouches for nobody then.
    pub ended: Option<i64>,
}

impl fmt::Debug for CompanyRow {
    /// Without who it is.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CompanyRow")
            .field("since", &self.since)
            .field("ended", &self.ended)
            .finish_non_exhaustive()
    }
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
        /// A certificate or a key.
        kind: KeyKind,
        /// It can be renewed here, which failed or needs the passphrase.
        can_be_renewed: bool,
    },
}

/// What is wrong with a passphrase the user chooses, for the field where he types it. `names` are his: his address, or the name of
/// his account. Whoever locks a key or a backup with it looks at it again.
#[must_use]
pub fn passphrase_trouble(passphrase: &str, names: &[String]) -> Option<KeyTrouble> {
    super::locksmith::look_at_words(passphrase, names)
        .err()
        .map(Into::into)
}

/// What a kind of key is called: `RSA`, `ElGamal`. The numbers are those of OpenPGP. `None` for one that has no name here.
#[must_use]
pub fn key_kind_name(kind: u8) -> Option<&'static str> {
    super::locksmith::kind_name(kind)
}
