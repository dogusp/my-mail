//! The client of an account, whichever it is.

use my_mail_graph::{AccessTokens, GraphClient};
use my_mail_model::{Capabilities, DeltaCursor, DeltaLink, EmailAddress, Folder, ServerId};
use my_mail_store::{
    Answer, AttachmentRecord, CategoryWork, DeletionWork, FolderWork, MailFacts, MessageWork,
    RemoteCategory, SenderResult, SenderWork,
};
use tokio::io::AsyncWrite;

use crate::changes::{CategorySent, Deleted, FolderSent, MessagesSent, Told};
use crate::error::ProviderError;
use crate::gmail::{self, GmailMailbox};
use crate::graph;
use crate::imap::{self, ImapMailbox};
use crate::paths::FolderPaths;
use crate::putting::{Hashed, Putting, Source};
use crate::reading::{Body, DownloadError, DownloadProgress, Found, Search, SearchOn};
use crate::rules::ServerRules;
use crate::sync::{
    FolderChanges, FolderNews, FolderRound, Heard, NewsError, NewsPage, PageOf, Placed,
    RenumberedPart, Roles,
};

/// The mailbox of one account. Cheap to clone; every clone keeps the one limit on concurrent requests.
///
/// A closed list: whoever adds a provider is shown every question it has to answer. What only some have is asked for by an
/// accessor that gives `None` for the others ([`Self::calendar`]).
#[derive(Debug)]
pub enum Client<T> {
    /// Microsoft Graph.
    Graph(GraphClient<T>),
    /// The Gmail API.
    Gmail(GmailMailbox),
    /// Any IMAP server.
    Imap(ImapMailbox),
}

impl<T> Clone for Client<T> {
    fn clone(&self) -> Self {
        match self {
            Self::Graph(client) => Self::Graph(client.clone()),
            Self::Gmail(mailbox) => Self::Gmail(mailbox.clone()),
            Self::Imap(mailbox) => Self::Imap(mailbox.clone()),
        }
    }
}

impl<T> From<GraphClient<T>> for Client<T> {
    fn from(client: GraphClient<T>) -> Self {
        Self::Graph(client)
    }
}

impl<T> From<GmailMailbox> for Client<T> {
    fn from(mailbox: GmailMailbox) -> Self {
        Self::Gmail(mailbox)
    }
}

impl<T> From<ImapMailbox> for Client<T> {
    fn from(mailbox: ImapMailbox) -> Self {
        Self::Imap(mailbox)
    }
}

impl<T> Client<T> {
    /// What the mailbox can do, as far as its server said by now.
    #[must_use]
    pub fn capabilities(&self) -> Capabilities {
        match self {
            Self::Graph(_) => Capabilities::MICROSOFT,
            Self::Gmail(mailbox) => mailbox.capabilities(),
            Self::Imap(mailbox) => mailbox.capabilities(),
        }
    }

    /// How errors name the server.
    #[must_use]
    pub const fn server_name(&self) -> &'static str {
        match self {
            Self::Graph(_) => graph::sync::NAME,
            Self::Gmail(_) => gmail::NAME,
            Self::Imap(_) => imap::NAME,
        }
    }

    /// The paths of the folders, at a server that knows folders by them. They are empty until they are taken from the store
    /// ([`FolderPaths::renew`]), which has to be done before anything is asked, after every round of the folder list, and
    /// after a folder was made or renamed.
    #[must_use]
    pub const fn paths(&self) -> Option<&FolderPaths> {
        match self {
            Self::Graph(_) | Self::Gmail(_) => None,
            Self::Imap(mailbox) => Some(mailbox.paths()),
        }
    }

    /// Takes over what the store has noted of the folders, where some of them are my-mail's own making: Gmail's label for snoozed messages is known
    /// by this alone. `snoozed` is the folder for them that is ours by the store's note
    /// ([`Store::own_snoozed_folder`](my_mail_store::Store::own_snoozed_folder)). To be done whenever [`Self::paths`] are renewed.
    pub fn learn_folders(&self, stored: &[Folder], snoozed: Option<&ServerId>) {
        match self {
            Self::Graph(_) => {}
            Self::Gmail(mailbox) => mailbox.learn_folders(stored),
            Self::Imap(mailbox) => mailbox.learn_snoozed(snoozed),
        }
    }

    /// The computer is in another network, or back in one: connections made before are not used again.
    pub fn network_changed(&self) {
        match self {
            // Each request finds out by itself.
            Self::Graph(_) | Self::Gmail(_) => {}
            Self::Imap(mailbox) => mailbox.client().reset(),
        }
    }

    /// The account's calendar, when it is behind the same client.
    #[must_use]
    pub const fn calendar(&self) -> Option<&GraphClient<T>> {
        match self {
            Self::Graph(client) => Some(client),
            Self::Gmail(_) | Self::Imap(_) => None,
        }
    }

    /// The rules for new mail the server runs itself; `None` where it runs none that a mail program can reach.
    #[must_use]
    pub const fn rules(&self) -> Option<ServerRules<'_, T>> {
        match self {
            Self::Graph(client) => Some(ServerRules::graph(client)),
            Self::Gmail(mailbox) => Some(ServerRules::gmail(mailbox)),
            Self::Imap(_) => None,
        }
    }

    /// Where drafts and copies of sent mail are whole messages that my-mail puts there itself ([`ImapMailbox::save_draft`],
    /// [`ImapMailbox::find_own`], [`ImapMailbox::is_there`], [`ImapMailbox::remove_draft`], [`ImapMailbox::file_sent`]). `None` where the server keeps the draft and files what was
    /// sent.
    #[must_use]
    pub const fn own_copies(&self) -> Option<&ImapMailbox> {
        match self {
            Self::Graph(_) | Self::Gmail(_) => None,
            Self::Imap(mailbox) => Some(mailbox),
        }
    }
}

/// Old mail.
impl<T> Client<T> {
    /// The way old mail takes into the account. Keep it while an import runs: it has the pace.
    ///
    /// Microsoft's Graph has none that leaves a message whole and is open to everybody. `beside_graph` is the same mailbox by IMAP, under
    /// an agreement of its own; without it the answer to [`Putting::permission`] is that it is missing. Other accounts need none.
    #[must_use]
    pub fn putting(&self, beside_graph: Option<&ImapMailbox>) -> Putting {
        match self {
            Self::Graph(_) => beside_graph.map_or_else(Putting::closed, |mailbox| {
                Putting::beside_graph(mailbox.clone())
            }),
            Self::Gmail(mailbox) => Putting::gmail(mailbox),
            Self::Imap(mailbox) => Putting::imap(mailbox.clone()),
        }
    }
}

/// What is new.
impl<T: AccessTokens> Client<T> {
    /// What changed in the list of folders `since` the last round, or the whole list. Stored whole or not at all.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; [`ErrorKind::CursorExpired`](crate::ErrorKind::CursorExpired) when `since` is good no longer.
    pub async fn folder_round(
        &self,
        since: Option<&DeltaLink>,
    ) -> Result<FolderRound, ProviderError> {
        match self {
            Self::Graph(client) => graph::sync::folder_round(client, since).await,
            // The whole list is one short answer.
            Self::Gmail(mailbox) => {
                let (cursor, listed) = mailbox.folder_round().await?;
                Ok(FolderRound {
                    cursor,
                    news: FolderNews::Gmail(listed),
                })
            }
            Self::Imap(mailbox) => {
                let (cursor, listed) = mailbox.folder_round(since).await?;
                Ok(FolderRound {
                    cursor,
                    news: FolderNews::Imap(listed),
                })
            }
        }
    }

    /// What a round changes in the folders that are `stored`. A folder that has to be asked for and that the server fails
    /// to give is a [`NewsError::Item`]; with `leave_out` it is left out instead.
    ///
    /// # Errors
    ///
    /// Any [`NewsError`].
    pub async fn folder_changes(
        &self,
        round: FolderRound,
        stored: &[Folder],
        roles: &mut Roles,
        leave_out: bool,
    ) -> Result<FolderChanges, NewsError> {
        match (self, round.news) {
            (Self::Graph(client), FolderNews::Graph(news)) => {
                graph::sync::folder_changes(client, news, stored, roles, leave_out).await
            }
            (Self::Gmail(_), FolderNews::Gmail(listed)) => {
                Ok(gmail::folder_changes(&listed, stored, roles))
            }
            (Self::Imap(mailbox), FolderNews::Imap(listed)) => {
                Ok(mailbox.folder_changes(&listed, stored, roles)?)
            }
            // A round of another client.
            (client, _) => Err(ProviderError::Unsupported(client.server_name()).into()),
        }
    }

    /// The next page of what is new in a folder or in the mailbox, from `cursor` or from the start.
    ///
    /// # Errors
    ///
    /// As [`Self::folder_round`]; [`ErrorKind::Unsupported`](crate::ErrorKind::Unsupported) when the mailbox is not
    /// followed in this way.
    pub async fn message_page(
        &self,
        of: PageOf<'_>,
        cursor: Option<&DeltaCursor>,
    ) -> Result<NewsPage, ProviderError> {
        match (self, of) {
            (Self::Graph(client), PageOf::Folder(folder)) => {
                graph::sync::message_page(client, folder, cursor).await
            }
            (Self::Imap(mailbox), PageOf::Folder(folder)) => {
                mailbox.message_page(folder, cursor).await
            }
            (Self::Gmail(mailbox), PageOf::Mailbox) => mailbox.message_page(cursor).await,
            (Self::Imap(mailbox), PageOf::Mailbox) => mailbox.mailbox_page(cursor).await,
            (Self::Gmail(_), PageOf::Folder(_)) | (Self::Graph(_), PageOf::Mailbox) => {
                Err(ProviderError::WrongScope(self.server_name()))
            }
        }
    }

    /// Whether all messages of a folder can get other ids at once. When such a folder is read from the start though messages of it
    /// are stored, they are found again first ([`Self::renumbered`]).
    #[must_use]
    pub const fn numbers_folders_anew(&self) -> bool {
        match self {
            Self::Graph(_) | Self::Gmail(_) => false,
            Self::Imap(_) => true,
        }
    }

    /// A part of what is in a folder under its ids of now, below the part `before` is from.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; [`ErrorKind::Unsupported`](crate::ErrorKind::Unsupported) where ids do not change.
    pub async fn renumbered(
        &self,
        folder: &ServerId,
        before: Option<u32>,
    ) -> Result<RenumberedPart, ProviderError> {
        match self {
            Self::Graph(_) | Self::Gmail(_) => Err(ProviderError::Unsupported(self.server_name())),
            Self::Imap(mailbox) => mailbox.renumbered(folder, before).await,
        }
    }

    /// Waits until the server says by itself that something changed in `folder`, or elsewhere; `None` when `stop` was ready
    /// first. The folder is looked at before the first call and after an error: what changed while nobody waited is not told.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Unsupported`](crate::ErrorKind::Unsupported) when it never says anything, and any other [`ProviderError`].
    pub async fn watch(
        &self,
        folder: &ServerId,
        stop: impl Future<Output = ()> + Send,
    ) -> Result<Option<Heard>, ProviderError> {
        match self {
            Self::Graph(_) | Self::Gmail(_) => Err(ProviderError::Unsupported(self.server_name())),
            Self::Imap(mailbox) => mailbox.watch(folder, stop).await,
        }
    }

    /// One message as it is now; `None` when it is gone.
    ///
    /// # Errors
    ///
    /// Any [`NewsError`].
    pub async fn message(&self, id: &ServerId) -> Result<Option<Placed>, NewsError> {
        match self {
            Self::Graph(client) => graph::sync::message(client, id).await,
            Self::Gmail(mailbox) => mailbox.message(id).await,
            Self::Imap(mailbox) => mailbox.message(id).await,
        }
    }

    /// The user's own addresses in this mailbox.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`].
    pub async fn addresses(&self) -> Result<Vec<EmailAddress>, ProviderError> {
        match self {
            Self::Graph(client) => {
                let addresses = client.mailbox_addresses().await?;
                Ok(addresses
                    .iter()
                    .filter_map(|address| address.parse().ok())
                    .collect())
            }
            Self::Gmail(mailbox) => mailbox.addresses().await,
            // The server knows none: the account's own is all there is.
            Self::Imap(_) => Ok(Vec::new()),
        }
    }

    /// The mailbox's list of categories.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`].
    pub async fn categories(&self) -> Result<Vec<RemoteCategory>, ProviderError> {
        match self {
            Self::Graph(client) => Ok(graph::changes::categories(client).await?),
            Self::Gmail(mailbox) => mailbox.categories().await,
            Self::Imap(mailbox) => mailbox.categories().await,
        }
    }
}

/// What the user changed.
impl<T: AccessTokens> Client<T> {
    /// As [`Self::ask`], for messages nobody waits for: it leaves the part of a quota alone that is kept for what the user does.
    ///
    /// # Errors
    ///
    /// As [`Self::ask`].
    pub async fn check(
        &self,
        messages: Vec<(ServerId, Option<MailFacts>)>,
    ) -> Result<Vec<(ServerId, Told)>, ProviderError> {
        match self {
            Self::Gmail(mailbox) => {
                let ids = messages.into_iter().map(|(id, _)| id).collect();
                mailbox.in_background().ask(ids).await
            }
            Self::Graph(_) | Self::Imap(_) => self.ask(messages).await,
        }
    }

    /// How the server has these messages now. Also the only word on messages a round over a mailbox left in doubt
    /// ([`PageOf::Mailbox`]).
    ///
    /// Each comes with what else it is known by, if the store has it (`Store::mail_facts`): where a message gets another id when
    /// it moves, one that is not where it was is looked for by that, and is said to be gone without it.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] that is about more than one message.
    pub async fn ask(
        &self,
        messages: Vec<(ServerId, Option<MailFacts>)>,
    ) -> Result<Vec<(ServerId, Told)>, ProviderError> {
        match self {
            // Its ids never change.
            Self::Graph(client) => {
                let ids = messages.into_iter().map(|(id, _)| id).collect();
                let answers = graph::changes::ask(client, ids).await?;
                let told = |answer: Option<Answer>| answer.map_or(Told::Nothing, Told::Is);
                Ok(answers
                    .into_iter()
                    .map(|(id, answer)| (id, told(answer)))
                    .collect())
            }
            Self::Gmail(mailbox) => {
                let ids = messages.into_iter().map(|(id, _)| id).collect();
                mailbox.ask(ids).await
            }
            Self::Imap(mailbox) => {
                let messages = messages
                    .into_iter()
                    .map(|(id, facts)| (id, facts.map(imap::Identity::from)));
                mailbox.ask(messages.collect()).await
            }
        }
    }

    /// Sends changes of messages. What ended it early is in the answer, beside what was done.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] from before anything was sent.
    pub async fn act(&self, work: Vec<MessageWork>) -> Result<MessagesSent, ProviderError> {
        match self {
            Self::Graph(client) => graph::changes::send_messages(client, work).await,
            Self::Gmail(mailbox) => mailbox.act(work).await,
            Self::Imap(mailbox) => mailbox.act(work).await,
        }
    }

    /// Deletes messages for good, those that are still where the user saw them.
    pub async fn delete_forever(&self, work: Vec<DeletionWork>) -> Deleted {
        match self {
            Self::Graph(client) => graph::changes::delete(client, work).await,
            Self::Gmail(mailbox) => mailbox.delete_forever(work).await,
            Self::Imap(mailbox) => mailbox.delete_forever(work).await,
        }
    }

    /// Sends one change of a folder.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] that is no refusal of this change.
    pub async fn change_folder(
        &self,
        work: &FolderWork,
        roles: &Roles,
    ) -> Result<FolderSent, ProviderError> {
        match self {
            Self::Graph(client) => {
                graph::changes::send_folder(client, work, |id| roles.of(id)).await
            }
            Self::Gmail(mailbox) => mailbox.change_folder(work).await,
            Self::Imap(mailbox) => mailbox.change_folder(work).await,
        }
    }

    /// Sends one change of the list of categories.
    ///
    /// # Errors
    ///
    /// As [`Self::change_folder`].
    pub async fn change_category(
        &self,
        work: &CategoryWork,
    ) -> Result<CategorySent, ProviderError> {
        match self {
            Self::Graph(client) => graph::changes::send_category(client, work).await,
            Self::Gmail(mailbox) => mailbox.change_category(work).await,
            Self::Imap(mailbox) => mailbox.change_category(work).await,
        }
    }

    /// Says where a sender's mail goes from now on, or reads where it goes.
    ///
    /// # Errors
    ///
    /// As [`Self::change_folder`].
    pub async fn change_sender(&self, work: &SenderWork) -> Result<SenderResult, ProviderError> {
        match self {
            Self::Graph(client) => graph::changes::send_sender(client, work).await,
            Self::Gmail(_) => Ok(gmail::change_sender()),
            Self::Imap(mailbox) => Ok(mailbox.change_sender(work)),
        }
    }
}

/// Reading.
impl<T: AccessTokens> Client<T> {
    /// The text of a message; `None` when it is gone.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`] but "not found".
    pub async fn body(&self, message: &ServerId) -> Result<Option<Body>, ProviderError> {
        match self {
            Self::Graph(client) => Ok(graph::reading::body(client, message).await?),
            Self::Gmail(mailbox) => mailbox.body(message).await,
            Self::Imap(mailbox) => mailbox.body(message).await,
        }
    }

    /// Everything attached to a message, what stands inside its text included, without the content.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; "not found" when the message is gone.
    pub async fn attachments(
        &self,
        message: &ServerId,
    ) -> Result<Vec<AttachmentRecord>, ProviderError> {
        match self {
            Self::Graph(client) => Ok(graph::reading::attachments(client, message).await?),
            Self::Gmail(mailbox) => mailbox.attachments(message).await,
            Self::Imap(mailbox) => mailbox.attachments(message).await,
        }
    }

    /// Writes an attachment of a message, or the whole message as it is on the wire, to `to` as it arrives, and returns its
    /// length. More than `limit` bytes end it. Dropping the future stops it.
    ///
    /// # Errors
    ///
    /// [`DownloadError`]; "not found" when the message or the attachment is gone.
    pub async fn download<W: AsyncWrite + Unpin + Send>(
        &self,
        message: &ServerId,
        attachment: Option<&ServerId>,
        to: &mut W,
        limit: u64,
        progress: impl FnMut(DownloadProgress) + Send,
    ) -> Result<u64, DownloadError> {
        match self {
            Self::Graph(client) => {
                graph::reading::download(client, message, attachment, to, limit, progress).await
            }
            Self::Gmail(mailbox) => {
                mailbox
                    .download(message, attachment, to, limit, progress)
                    .await
            }
            Self::Imap(mailbox) => {
                mailbox
                    .download(message, attachment, to, limit, progress)
                    .await
            }
        }
    }

    /// Writes a whole message to `to` as it arrives, to be kept as a file. As [`Self::download`], for many messages nobody waits for: at
    /// Gmail it leaves the user's share alone.
    ///
    /// # Errors
    ///
    /// As [`Self::download`]. A part may be written then.
    pub async fn source<W: AsyncWrite + Unpin + Send>(
        &self,
        message: &ServerId,
        to: &mut W,
        limit: u64,
    ) -> Result<Source, DownloadError> {
        let mut to = Hashed::new(to);
        let size = match self {
            Self::Gmail(mailbox) => {
                let mailbox = mailbox.in_background();
                mailbox
                    .download(message, None, &mut to, limit, |_| {})
                    .await?
            }
            Self::Graph(_) | Self::Imap(_) => {
                self.download(message, None, &mut to, limit, |_| {}).await?
            }
        };
        Ok(Source {
            size,
            sha256: to.finish(),
            is_original: !matches!(self, Self::Graph(_)),
        })
    }

    /// Whether the server can be asked anything of a query. What it knows differs: Microsoft's search does not know which mail is
    /// unread, Gmail's and a mail server's do.
    #[must_use]
    pub fn can_search(&self, search: Search<'_>) -> bool {
        match self {
            Self::Graph(_) => graph::reading::can_search(search),
            Self::Gmail(_) => GmailMailbox::can_search(search),
            Self::Imap(_) => ImapMailbox::can_search(search),
        }
    }

    /// Searches the mailbox, or one of its folders. A server that cannot say all of the query finds more than was asked for:
    /// the caller looks at each message. With `after` ([`Found::next`]) it goes on where the search before ended; that has to be for
    /// the same query, places and calendar.
    ///
    /// Dropping the future ends the search, at the server too where it can be told.
    ///
    /// # Errors
    ///
    /// Any [`ProviderError`]; "not found" when the folder is gone.
    pub async fn search(
        &self,
        search: Search<'_>,
        folder: Option<&ServerId>,
        after: Option<&SearchOn>,
    ) -> Result<Found, ProviderError> {
        match self {
            // All of it comes at once.
            Self::Graph(client) => Ok(graph::reading::search(client, search, folder).await?),
            Self::Gmail(mailbox) => mailbox.search(search, folder, after).await,
            Self::Imap(mailbox) => mailbox.search(search, folder, after).await,
        }
    }
}
