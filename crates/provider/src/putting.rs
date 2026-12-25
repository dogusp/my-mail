//! Old mail brought into an account: its folders, the messages with their own dates, and the look afterwards.
//!
//! What an import does and when is the core's ([`Putting`] keeps nothing between two calls). Here is how each provider does it:
//!
//! | | Way |
//! |---|---|
//! | an IMAP server | `APPEND`, whose flags and date are part of the command |
//! | Gmail | `messages.insert`: "bypassing most scanning and classification", never `messages.import`, which treats a message like one that arrives |
//! | Microsoft | `APPEND` too, in a second mailbox behind an agreement of its own. Graph makes a draft of every message, or takes it apart |
//!
//! - **An OK is no proof.** [`Putting::look`] reads back what was put and says what is missing in it. The losses are what is seen, not
//!   what a provider is known for.
//! - **Never twice, and nothing of anybody else's.** After a lost answer the message is looked for ([`Putting::find`]). A `Message-ID`, a
//!   date and a size are a stranger's word: a message is there when every byte is the same.
//! - **What is found is not ours.** The user can have the same message there, and every byte says nothing about who put it. Only what
//!   the server's own answer named ([`PutEnd::Put`]) is ever removed, by that id, and by IMAP only while the folder is numbered as it was
//!   then and the bytes are the same. At Gmail's API an id never means another message.
//! - **Nothing is ever a draft**, starts a rule of the server's as far as it says, or tells anybody.
//! - **The user comes first**: after each message there is a rest, in which the connection is free, and Gmail's units are those of the
//!   background.

use std::fmt;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll};
use std::time::Duration;

pub use my_mail_gmail::MessageFile;
use my_mail_model::{CategoryName, FolderName, InternetId, ServerId, Timestamp};
use sha2::{Digest as _, Sha256};
use tokio::io::AsyncWrite;
use tokio::sync::Semaphore;
use tokio::time::Instant;

use crate::error::ProviderError;
use crate::gmail::GmailMailbox;
use crate::imap::ImapMailbox;

/// The rest after a message is this part of the time it took.
const REST: u32 = 4;
const SHORTEST_REST: Duration = Duration::from_millis(20);
const LONGEST_REST: Duration = Duration::from_secs(2);

/// The SHA-256 of a message's bytes.
pub type Sha = [u8; 32];

/// Whether old mail can be put into the account now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Permission {
    /// Yes.
    Granted,
    /// The user has to agree to it first, at the provider: at Microsoft the first import asks for it.
    Missing,
    /// The user agreed, and the server does not let my-mail in: IMAP is switched off, by the user (Outlook.com has it off at first) or by
    /// the company. The server's words name no one.
    Refused(String),
}

/// What a mailbox takes and keeps, as far as it is known beforehand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // Five things that have nothing to do with each other.
pub struct PutFacts {
    /// The largest message in bytes, when the server says it.
    pub largest: Option<u64>,
    /// How many bytes may be put in within 24 hours, by all programs together, when the provider names a limit.
    pub a_day: Option<u64>,
    /// What stands between the levels of a folder's path. No name can have it.
    pub separator: Option<char>,
    /// How many messages may be on their way at once. More wait.
    pub senders: usize,
    /// What was just put in may not be found yet: [`Found::NotYet`].
    pub search_lags: bool,
    /// The server's answer names each message it takes. By IMAP that needs `UIDPLUS`. Without it nothing that was put in can be taken out
    /// again: a message that is only found can be the user's.
    pub names_messages: bool,
    /// [`Putting::remove`] deletes for good; otherwise mail goes into the bin, which has to be given but for Gmail.
    pub can_delete: bool,
    /// A message keeps the labels it is given.
    pub keeps_labels: bool,
    /// The date is that of the message's own `Date` line. Into one that has none a line has to be written, or it would be from today.
    pub date_from_header: bool,
}

/// A folder old mail goes into. Both parts are kept with the import. For one the store has, the path is left out.
#[derive(Clone, PartialEq, Eq)]
pub struct PutFolder {
    /// The server's id of it. At Microsoft it is one of the second mailbox and none of Graph's.
    pub server_id: ServerId,
    /// Its path as the mailbox writes it for itself, where the server knows folders by it ([`FolderPaths`](crate::FolderPaths)). After
    /// a restart the mailbox has it from here. It is nothing to show.
    pub path: Option<String>,
}

impl fmt::Debug for PutFolder {
    /// Without the path, which has the name.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("PutFolder")
            .field("server_id", &self.server_id)
            .finish_non_exhaustive()
    }
}

/// What came of making a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FolderMade {
    /// It is new.
    Made(PutFolder),
    /// One of that name is there. After a cut it can be ours.
    WasThere(PutFolder),
    /// The server takes no folder of that name.
    Refused(Option<String>),
}

/// An old message, as it is to be in the account. The same for putting it in, for finding it and for the look afterwards.
#[derive(Debug, Clone, Copy)]
pub struct OldMessage<'a> {
    /// The `Message-ID` in it. The core writes one into a message that has none.
    pub internet_id: &'a InternetId,
    /// The date it is to have.
    pub date: Timestamp,
    /// Its exact size in bytes.
    pub size: u64,
    /// Of all its bytes.
    pub sha256: &'a Sha,
    /// It was read.
    pub read: bool,
    /// It has a flag or a star.
    pub flagged: bool,
    /// It was answered. Only IMAP has it, and nobody is told where it is lost.
    pub answered: bool,
    /// What else it is to have: Gmail's labels, categories. At Gmail each is made before, by its whole name, like a folder at the top
    /// ([`Putting::make_folder`]): then the import knows which labels are its own.
    pub labels: &'a [CategoryName],
    /// Once it is in: the moment nothing of its import had come in before. A mail sent since then in its conversation is the user's
    /// answer. Without it every mail that was ever sent there counts as one. Only [`Putting::remove`] asks for it.
    pub came_in: Option<Timestamp>,
}

/// What the server said to a message. Nothing of it is a proof ([`Putting::look`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PutEnd {
    /// It took it; here, if it said where and the message was certainly not in the account before. Without that it is looked for
    /// ([`Putting::find`]), and never removed. Nothing Google writes keeps Gmail from having one message for two that are the same,
    /// and then its answer would name the user's own: there it is new only when Gmail says so itself.
    Put(Option<ServerId>),
    /// It will not have this one. Others may go well.
    Refused(PutRefusal, Option<String>),
}

/// Why a message was not taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PutRefusal {
    /// It is too large.
    TooLarge,
    /// The server does not want it, or cannot carry it.
    NotTaken,
    /// The server failed at it, by a fault of its own. Once more may help.
    Failing,
}

/// What a look for a message showed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// It is there. More than one are the same in every byte; which of them is ours nobody knows.
    There(Vec<ServerId>),
    /// It is not there: the server was asked, or everything in the folder looked at.
    Nothing,
    /// It is not to be seen, and may be there all the same ([`PutFacts::search_lags`]).
    NotYet,
    /// There is one of its name that is another: a stranger's, or ours, changed by the server. Nobody can say, so it is not sent again,
    /// and nothing is removed.
    Unsure,
}

/// What of a message is not as it was to be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PutLoss {
    /// It has another date: this one, if any.
    Date(Option<Timestamp>),
    /// It is unread and was read, or the other way.
    Read,
    /// It has no flag.
    Flag,
    /// It does not have these labels.
    Labels(Vec<CategoryName>),
}

/// How a message is after it was put in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Look {
    /// It is there, with these losses.
    There(Vec<PutLoss>),
    /// It is not there, or not in that folder, whatever the server said before.
    Gone,
    /// The server does not describe it, or numbered the folder anew: look for it ([`Putting::find`]).
    CannotTell,
}

/// A message that is in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    /// The server's id of it.
    pub server_id: ServerId,
    /// Its `Message-ID`.
    pub internet_id: Option<InternetId>,
    /// Its date.
    pub date: Timestamp,
    /// Its size; Gmail's is an estimate.
    pub size: Option<u64>,
}

/// A part of what is in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KnownPage {
    /// The messages.
    pub messages: Vec<Known>,
    /// What to ask for next; `None` when this was the last.
    pub next: Option<String>,
}

/// What became of a message that was to be removed again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removed {
    /// It is gone, or in the bin; also when that was so before it was asked for.
    Gone,
    /// It is in another folder by now, and stays there.
    Moved,
    /// The user has done something with it since: a flag, an answer, a category or another folder beside this one that it was not
    /// given. It is theirs now, and stays.
    Changed,
    /// Nobody can say that it is the one that was put there: the folder was numbered anew, or other bytes are under its number. It stays.
    Left,
    /// The server would not, or did not say. It can be tried again.
    Failed,
}

/// Who does it.
#[derive(Clone)]
enum Door {
    /// The second is whether it is Microsoft's, beside Graph.
    Imap(ImapMailbox, bool),
    Gmail(GmailMailbox),
    /// Microsoft, without the second agreement.
    Closed,
}

/// The way old mail takes into one account. One for each account that is being filled; clones share the pace.
#[derive(Clone)]
pub struct Putting {
    door: Door,
    pace: Pace,
}

impl fmt::Debug for Putting {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let way = match &self.door {
            Door::Imap(..) => "IMAP",
            Door::Gmail(_) => "Gmail",
            Door::Closed => "closed",
        };
        formatter.debug_tuple("Putting").field(&way).finish()
    }
}

/// How many messages go at once, and the rests between them.
#[derive(Clone)]
struct Pace {
    senders: usize,
    places: Arc<Semaphore>,
    /// Nothing is put in before.
    rests_until: Arc<Mutex<Option<Instant>>>,
}

impl Pace {
    fn new(senders: usize) -> Self {
        Self {
            senders,
            places: Arc::new(Semaphore::new(senders)),
            rests_until: Arc::default(),
        }
    }

    /// Does this when it is its turn, and rests afterwards, whatever came of it.
    async fn turn<T>(&self, work: impl Future<Output = T>) -> T {
        // Never closed; and if it were, the work would only be done at once.
        let _place = self.places.acquire().await.ok();
        let until = *self
            .rests_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(until) = until {
            tokio::time::sleep_until(until).await;
        }
        let began = Instant::now();
        let done = work.await;
        let rest = (began.elapsed() / REST).clamp(SHORTEST_REST, LONGEST_REST);
        *self
            .rests_until
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(Instant::now() + rest);
        done
    }
}

impl Putting {
    /// The account's own connections: one stays for the user, and one waits for news.
    pub(crate) fn imap(mailbox: ImapMailbox) -> Self {
        Self {
            door: Door::Imap(mailbox, false),
            pace: Pace::new(1),
        }
    }

    /// Microsoft's. Nobody else uses its connections.
    pub(crate) fn beside_graph(mailbox: ImapMailbox) -> Self {
        Self {
            door: Door::Imap(mailbox, true),
            pace: Pace::new(2),
        }
    }

    pub(crate) fn gmail(mailbox: &GmailMailbox) -> Self {
        Self {
            door: Door::Gmail(mailbox.in_background()),
            pace: Pace::new(2),
        }
    }

    pub(crate) fn closed() -> Self {
        Self {
            door: Door::Closed,
            pace: Pace::new(1),
        }
    }

    /// Whether old mail can be put in now. It signs in to find out.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] that says nothing about it: offline, a password that is needed.
    pub async fn permission(&self) -> Result<Permission, ProviderError> {
        match &self.door {
            Door::Closed => Ok(Permission::Missing),
            Door::Imap(mailbox, is_second) => mailbox.may_put(*is_second).await,
            Door::Gmail(mailbox) => mailbox.may_put().await,
        }
    }

    /// What the mailbox takes and keeps. `folder` is one the mail goes into, or any other of the account; without one the server
    /// does not say whether it keeps labels.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`].
    pub async fn facts(&self, folder: Option<&PutFolder>) -> Result<PutFacts, ProviderError> {
        match &self.door {
            Door::Closed => Err(closed()),
            Door::Imap(mailbox, _) => mailbox.put_facts(folder, self.pace.senders).await,
            Door::Gmail(_) => Ok(GmailMailbox::put_facts(self.pace.senders)),
        }
    }

    /// Makes a folder in `parent`, or at the top. The name of a folder must not have the [`PutFacts::separator`]; a label of Gmail's that
    /// is wanted with its whole name (`Work/Plans`) has it.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; "not found" when the parent is gone. After [`ErrorKind::OutcomeUnknown`](crate::ErrorKind::OutcomeUnknown) it is called again, and says
    /// [`FolderMade::WasThere`] if it was made.
    pub async fn make_folder(
        &self,
        parent: Option<&PutFolder>,
        name: &FolderName,
    ) -> Result<FolderMade, ProviderError> {
        match &self.door {
            Door::Closed => Err(closed()),
            Door::Imap(mailbox, _) => mailbox.make_put_folder(parent, name).await,
            Door::Gmail(mailbox) => mailbox.make_put_folder(parent, name).await,
        }
    }

    /// The folder of this name in `parent`, or at the top, where `Inbox` is the inbox whatever the server calls it. `None` when there is
    /// none.
    ///
    /// By it a folder of a Microsoft account, which Graph knows by an id, is found by its names from the top.
    ///
    /// # Errors
    ///
    /// As [`Self::make_folder`].
    pub async fn find_folder(
        &self,
        parent: Option<&PutFolder>,
        name: &FolderName,
    ) -> Result<Option<PutFolder>, ProviderError> {
        match &self.door {
            Door::Closed => Err(closed()),
            Door::Imap(mailbox, _) => mailbox.find_put_folder(parent, name).await,
            Door::Gmail(mailbox) => mailbox.find_put_folder(parent, name).await,
        }
    }

    /// Puts a message into a folder. It waits for its turn first, and a rest follows. The file is read from its start.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] is about all messages, not this one: the mailbox is full, the folder gone, the way broken.
    /// [`ErrorKind::OutcomeUnknown`](crate::ErrorKind::OutcomeUnknown): this one may be there, and is looked for before it is put in again ([`Self::find`]). With any
    /// other it is not there.
    pub async fn put(
        &self,
        folder: &PutFolder,
        message: OldMessage<'_>,
        file: &mut dyn MessageFile,
    ) -> Result<PutEnd, ProviderError> {
        match &self.door {
            Door::Closed => Err(closed()),
            Door::Imap(mailbox, _) => self.pace.turn(mailbox.put_old(folder, message, file)).await,
            Door::Gmail(mailbox) => self.pace.turn(mailbox.put_old(folder, message, file)).await,
        }
    }

    /// Looks for a message in the folder it was put into, and puts nothing. `known` are messages that are certainly others: those of
    /// the same `Message-ID` whose place was told before.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; then nothing is known.
    pub async fn find(
        &self,
        folder: &PutFolder,
        message: OldMessage<'_>,
        known: &[ServerId],
    ) -> Result<Found, ProviderError> {
        match &self.door {
            Door::Closed => Err(closed()),
            Door::Imap(mailbox, _) => mailbox.find_old(folder, message, known).await,
            Door::Gmail(mailbox) => mailbox.find_old(folder, message, known).await,
        }
    }

    /// How messages are that were put into this folder, in the order asked. Ask for a few hundred at a time.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`].
    pub async fn look(
        &self,
        folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
    ) -> Result<Vec<Look>, ProviderError> {
        match &self.door {
            Door::Closed => Err(closed()),
            Door::Imap(mailbox, _) => mailbox.look_at_old(folder, messages).await,
            Door::Gmail(mailbox) => mailbox.look_at_old(folder, messages).await,
        }
    }

    /// What is in a folder, a part at a time: `after` is [`KnownPage::next`].
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; [`ErrorKind::CursorExpired`](crate::ErrorKind::CursorExpired) when the server numbered the folder anew in between: begin again.
    pub async fn list(
        &self,
        folder: &PutFolder,
        after: Option<&str>,
    ) -> Result<KnownPage, ProviderError> {
        match &self.door {
            Door::Closed => Err(closed()),
            Door::Imap(mailbox, _) => mailbox.list_known(folder, after).await,
            Door::Gmail(mailbox) => mailbox.list_known(folder, after).await,
        }
    }

    /// How many messages a folder has.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; "not found" when the folder is gone.
    pub async fn count(&self, folder: &PutFolder) -> Result<u64, ProviderError> {
        match &self.door {
            Door::Closed => Err(closed()),
            Door::Imap(mailbox, _) => mailbox.count_put(folder).await,
            Door::Gmail(mailbox) => mailbox.count_put(folder).await,
        }
    }

    /// Takes messages out again that were put into this folder, those that are still in it. **Give it only ids that [`Self::put`] gave**:
    /// one that was found ([`Self::find`]) can be the user's, though every byte is the same. An id counts only in the numbering of the
    /// folder it was given in; after another one the message is [`Removed::Left`]. For good where the server can delete exactly
    /// those; otherwise into `bin`, without which they stay. At Gmail always into its own bin, by IMAP too, where it can't be found when
    /// the user hides it from IMAP: then they stay, as deleting would leave them in All Mail.
    ///
    /// What the user did something with since stays too ([`Removed::Changed`]). An answer is known by the message's own mark, and at Gmail,
    /// which has none, by a mail in Sent of the same conversation.
    ///
    /// By IMAP each is read whole before, and one that is not the same in every byte is [`Removed::Left`]. Ask for some at a time.
    ///
    /// The answers are in the order asked. What ended it early is [`Removed::Failed`] for the rest.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] from before anything was removed.
    pub async fn remove(
        &self,
        folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
        bin: Option<&ServerId>,
    ) -> Result<Vec<Removed>, ProviderError> {
        match &self.door {
            Door::Closed => Err(closed()),
            Door::Imap(mailbox, _) => mailbox.remove_old_mail(folder, messages, bin).await,
            Door::Gmail(mailbox) => mailbox.remove_old_mail(folder, messages).await,
        }
    }

    /// Removes a folder if it has neither messages nor folders in it, and says whether it is gone.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`].
    pub async fn remove_folder_if_empty(&self, folder: &PutFolder) -> Result<bool, ProviderError> {
        match &self.door {
            Door::Closed => Err(closed()),
            Door::Imap(mailbox, _) => mailbox.remove_put_folder(folder).await,
            Door::Gmail(mailbox) => mailbox.remove_put_folder(folder).await,
        }
    }
}

fn closed() -> ProviderError {
    ProviderError::Unsupported("Microsoft Graph")
}

/// Which of the labels are missing among those a message has.
pub(crate) fn missing(wanted: &[CategoryName], has: &[CategoryName]) -> Vec<CategoryName> {
    let has = |name: &&CategoryName| !has.iter().any(|one| one.key() == name.key());
    wanted.iter().filter(has).cloned().collect()
}

/// How long before an import a mail is still taken for one sent after it: two clocks can differ, and a mail server knows days only.
pub(crate) const SKEW_MILLIS: i64 = 24 * 60 * 60 * 1000;

/// From when on an answer to one of these messages can be; `None` when that is not known, and then it can be from any time.
pub(crate) fn answers_from(messages: &[(ServerId, OldMessage<'_>)]) -> Option<Timestamp> {
    let moments = messages.iter().map(|(_, message)| message.came_in);
    let first = moments.collect::<Option<Vec<_>>>()?.into_iter().min()?;
    let from = first.unix_millis().saturating_sub(SKEW_MILLIS);
    Some(Timestamp::from_unix_millis(from))
}

/// Whether both are the same second, as far as mail knows time.
pub(crate) const fn same_second(one: Timestamp, other: Timestamp) -> bool {
    one.unix_millis().div_euclid(1000) == other.unix_millis().div_euclid(1000)
}

/// A whole message that was written to a file ([`Client::source`](crate::Client::source)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source {
    /// How many bytes it has.
    pub size: u64,
    /// Their SHA-256.
    pub sha256: Sha,
    /// They are those that travelled. Exchange keeps the parts of a message and builds it anew.
    pub is_original: bool,
}

/// Passes on what is written, and adds it up.
pub(crate) struct Hashed<'w, W> {
    to: &'w mut W,
    digest: Sha256,
}

impl<'w, W: AsyncWrite + Unpin> Hashed<'w, W> {
    pub(crate) fn new(to: &'w mut W) -> Self {
        Self {
            to,
            digest: Sha256::new(),
        }
    }

    pub(crate) fn finish(self) -> Sha {
        self.digest.finalize().into()
    }
}

impl<W: AsyncWrite + Unpin> AsyncWrite for Hashed<'_, W> {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let this = self.get_mut();
        let written = std::task::ready!(Pin::new(&mut *this.to).poll_write(context, bytes))?;
        this.digest.update(&bytes[..written.min(bytes.len())]);
        Poll::Ready(Ok(written))
    }

    fn poll_flush(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut *self.get_mut().to).poll_flush(context)
    }

    fn poll_shutdown(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Pin::new(&mut *self.get_mut().to).poll_shutdown(context)
    }
}

/// Nothing is kept of what is written: only its sum is wanted.
pub(crate) struct Nowhere;

impl AsyncWrite for Nowhere {
    fn poll_write(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Poll::Ready(Ok(bytes.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use my_mail_auth::AccessToken;
    use my_mail_graph::{AccessTokens, TokenUnavailable};

    use super::*;
    use crate::ErrorKind;

    /// For a client that never asks Graph.
    pub(crate) struct NoTokens;

    impl AccessTokens for NoTokens {
        async fn access_token(&self) -> Result<AccessToken, TokenUnavailable> {
            panic!("Graph was asked");
        }

        async fn reject(&self, _refused: &AccessToken) {}
    }

    #[tokio::test(start_paused = true)]
    async fn after_each_message_there_is_a_rest() {
        let pace = Pace::new(1);
        let took = async |millis: u64| tokio::time::sleep(Duration::from_millis(millis)).await;
        let start = Instant::now();
        pace.turn(took(400)).await;
        assert_eq!(start.elapsed().as_millis(), 400, "nobody waits at the end");
        pace.turn(took(0)).await;
        assert_eq!(start.elapsed().as_millis(), 500, "a quarter of 400");
        pace.turn(took(60_000)).await;
        assert_eq!(start.elapsed().as_millis(), 60_520, "at least 20");
        pace.turn(took(0)).await;
        assert_eq!(start.elapsed().as_millis(), 62_520, "at most 2,000");
    }

    #[tokio::test(start_paused = true)]
    async fn no_more_go_at_once_than_may() {
        for (senders, millis) in [(1, 1_820), (2, 1_000)] {
            let pace = Pace::new(senders);
            let start = Instant::now();
            let took = async |millis: u64| tokio::time::sleep(Duration::from_millis(millis)).await;
            tokio::join!(pace.turn(took(1_000)), async {
                tokio::time::sleep(Duration::from_millis(1)).await;
                pace.turn(took(570)).await;
            });
            assert_eq!(start.elapsed().as_millis(), millis);
        }
    }

    #[test]
    fn a_label_is_there_whatever_its_case() {
        let names = |all: &[&str]| -> Vec<CategoryName> {
            all.iter()
                .map(|name| CategoryName::new(name).unwrap())
                .collect()
        };
        assert_eq!(
            missing(&names(&["Work", "Trip"]), &names(&["work"])),
            names(&["Trip"])
        );
    }

    #[tokio::test]
    async fn without_the_agreement_nothing_is_tried() {
        let putting = Putting::closed();
        assert_eq!(putting.permission().await.unwrap(), Permission::Missing);
        let folder = PutFolder {
            server_id: "a".parse().unwrap(),
            path: None,
        };
        for error in [
            putting.count(&folder).await.unwrap_err(),
            putting.facts(None).await.unwrap_err(),
            putting.list(&folder, None).await.unwrap_err(),
            putting.look(&folder, &[]).await.unwrap_err(),
            putting.remove(&folder, &[], None).await.unwrap_err(),
            putting.remove_folder_if_empty(&folder).await.unwrap_err(),
        ] {
            assert_eq!(error.kind(), ErrorKind::Unsupported);
        }
    }
}
