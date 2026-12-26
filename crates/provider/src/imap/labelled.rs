//! A Gmail account with an app password, followed as Gmail means it: one message is one message, and its folders are labels on it.
//!
//! - **Every message is in exactly one of three folders** ([`Holder`]): All Mail, Spam or the bin. There it is read, and what it is called there
//!   is its id. All other folders only show it once more; they are read by its labels (`X-GM-LABELS`) and never opened to read mail.
//! - **Six folders are places** ([`Place`]), found by what the server says they are (`SPECIAL-USE`), never by their names. The user's own labels
//!   are categories. The star is the flag, and what Gmail finds important is not shown.
//! - **It needs all of that**: `MOVE`, `UIDPLUS`, and the six folders. The user can hide any of them from IMAP. Then nobody could say where a
//!   message is, and the account is followed folder by folder, as at any other server. Each round of the folder list decides anew
//!   ([`SyncScope`]).
//! - **Our label for snoozed messages is ours only by its token**, which the store has noted since my-mail made it: one of that name that was there
//!   already is the user's own, and stays a category, whatever it is called.
//! - **A name that begins with `\` is no label of the user's**: to Gmail it is one of its own (`\Inbox`), whatever was meant.
//! - **Nothing is said where Gmail does not say the labels**: a message without them is asked for again, never taken for one that has none.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use my_mail_imap::{
    Condition, Connection, Feature, FolderRef, GmailData, GmailLabel, ImapError, MailboxName,
    Query, Role, ServerFolder, Term, Uid, UidSet,
};
use my_mail_model::{
    Capabilities, CategoryColour, CategoryName, FailureReason, FolderName, FolderRole, Place,
    Places, RemoteFolder, SNOOZED, ServerId, SyncScope, Tags,
};
use my_mail_store::{
    CategoryResult, CategoryTask, CategoryWork, FolderAtGmail, FolderResult, FolderTask,
    FolderWork, RemoteCategory,
};

use super::act::{Verdict, verdict};
use super::gmail_ids::{own_level, what_is};
use super::ids::MessageAt;
use super::{ImapMailbox, NAME, folders, ids, validity_of};
use crate::changes::{CategorySent, FolderSent};
use crate::error::ProviderError;
use crate::gmail::snoozed_names;

/// The folders my-mail shows, and which place each is; All Mail is none.
const PLACES: [(Role, Option<Place>); 6] = [
    (Role::All, None),
    (Role::Junk, Some(Place::Spam)),
    (Role::Trash, Some(Place::Bin)),
    (Role::Inbox, Some(Place::Inbox)),
    (Role::Sent, Some(Place::Sent)),
    (Role::Drafts, Some(Place::Drafts)),
];
/// How often a message is looked for by its number at Gmail, and how long is waited in between: All Mail can be a moment behind.
const TRIES: u32 = 2;
const WAIT: Duration = Duration::from_secs(1);
/// How many messages one search names.
const AT_ONCE: usize = 50;
/// How the id of a label begins.
const LABEL: &str = "l-";
/// How many folders hold every message once: [`Holder`].
pub(super) const HOLDERS: usize = 3;

/// One of the three folders that hold every message once.
#[derive(Debug, Clone)]
pub(super) struct Holder {
    pub(super) token: ServerId,
    pub(super) name: MailboxName,
    /// `None` for All Mail.
    pub(super) place: Option<Place>,
}

/// What a folder shows: a place, or, as All Mail, what is in none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Target(pub(super) Option<Place>);

/// What a message's labels say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Marking {
    pub(super) places: Places,
    /// The user's own labels, each once.
    pub(super) categories: Vec<CategoryName>,
}

/// The folders and labels of an account, as the last list had them.
#[derive(Debug)]
pub(super) struct Labelled {
    /// All Mail, Spam and the bin, in this order.
    holders: Vec<Holder>,
    /// What each folder shows that my-mail keeps.
    places: HashMap<ServerId, Option<Place>>,
    /// The label of snoozed messages, when there is one.
    snoozed: Option<MailboxName>,
    /// The user's own labels.
    own: Vec<MailboxName>,
    /// The level Gmail keeps its own folders in.
    level: Option<MailboxName>,
    delimiter: Option<char>,
}

fn with_role(folders: &[ServerFolder], role: Role) -> Option<&ServerFolder> {
    folders
        .iter()
        .find(|folder| folder.selectable && folder.role == Some(role))
}

/// Whether an account with these folders can be followed by its labels.
fn is_possible(folders: &[ServerFolder]) -> bool {
    PLACES
        .iter()
        .all(|(role, _)| with_role(folders, *role).is_some())
}

/// Whether Gmail takes a label of this name for one of its own.
fn is_a_system_name(name: &CategoryName) -> bool {
    name.as_str().starts_with('\\')
}

/// The id of a label: its name, as an id can be written; `None` for one that is too long.
fn label_id(name: &MailboxName) -> Option<ServerId> {
    let id = URL_SAFE_NO_PAD.encode(name.address());
    format!("{LABEL}{id}").parse().ok()
}

impl Labelled {
    /// `None` when a folder is missing, or its token is not known yet.
    pub(super) fn new(
        folders: &[ServerFolder],
        token: impl Fn(&ServerFolder) -> Option<ServerId>,
        snoozed: Option<&ServerId>,
    ) -> Option<Self> {
        let mut places = HashMap::new();
        let mut holders = Vec::new();
        for (role, place) in PLACES {
            let folder = with_role(folders, role)?;
            let token = token(folder)?;
            if matches!(place, None | Some(Place::Spam | Place::Bin)) {
                holders.push(Holder {
                    token: token.clone(),
                    name: folder.name.clone(),
                    place,
                });
            }
            places.insert(token, place);
        }
        let ours = snoozed.and_then(|snoozed| {
            let mut all = folders.iter().filter(|folder| folder.selectable);
            all.find(|folder| token(folder).as_ref() == Some(snoozed))
        });
        if let Some(snoozed) = snoozed.filter(|_| ours.is_some()) {
            places.insert(snoozed.clone(), Some(Place::Snoozed));
        }
        let level = own_level(folders);
        let own = folders
            .iter()
            .filter(|folder| ours.is_none_or(|ours| ours.name != folder.name))
            .filter(|folder| matches!(what_is(folder, level.as_ref()), FolderAtGmail::Label(_)))
            .map(|folder| folder.name.clone())
            .collect();
        Some(Self {
            holders,
            places,
            snoozed: ours.map(|folder| folder.name.clone()),
            own,
            level,
            delimiter: folders::delimiter(folders),
        })
    }

    /// The folders every message is in once.
    pub(super) fn holders(&self) -> &[Holder] {
        &self.holders
    }

    /// The one of them with this token.
    pub(super) fn holder(&self, token: &ServerId) -> Option<&Holder> {
        self.holders.iter().find(|holder| holder.token == *token)
    }

    /// The one a message in this place is in.
    pub(super) fn holder_of(&self, place: Option<Place>) -> Option<&Holder> {
        let place = place.filter(|place| matches!(place, Place::Spam | Place::Bin));
        self.holders.iter().find(|holder| holder.place == place)
    }

    /// What this folder shows; `None` for one that is not there.
    pub(super) fn target(&self, folder: &ServerId) -> Option<Target> {
        self.places.get(folder).copied().map(Target)
    }

    /// The folder the lists show a message with these places in.
    pub(super) fn showing(&self, places: Places) -> Option<&ServerId> {
        let shown = places.shown_in();
        let mut all = self.places.iter();
        all.find(|(_, place)| **place == shown)
            .map(|(token, _)| token)
    }

    /// The label that puts a message into this place; `None` where a folder does that, or there is no such label.
    pub(super) fn label_of(&self, place: Place) -> Option<GmailLabel> {
        label_of(place, self.snoozed.as_ref())
    }

    fn is_snoozed(&self, label: &GmailLabel) -> bool {
        let ours = self.label_of(Place::Snoozed);
        ours.is_some_and(|ours| ours.is_same(label))
    }

    /// What the labels of a message in this holder say; `None` when Gmail did not say them, or this is no holder.
    pub(super) fn read(&self, holder: &ServerId, gmail: Option<&GmailData>) -> Option<Marking> {
        let holder = self.holder(holder)?;
        let labels = gmail?.read_labels()?;
        let mut places: Places = holder.place.into_iter().collect();
        let mut categories: Vec<CategoryName> = Vec::new();
        for label in &labels {
            let place = match label {
                GmailLabel::Inbox => Place::Inbox,
                GmailLabel::Sent => Place::Sent,
                GmailLabel::Draft => Place::Drafts,
                GmailLabel::Own(_) if self.is_snoozed(label) => Place::Snoozed,
                GmailLabel::Own(name) => {
                    if let Some(name) = self.category(name)
                        && !categories.iter().any(|known| known.key() == name.key())
                    {
                        categories.push(name);
                    }
                    continue;
                }
                GmailLabel::Starred | GmailLabel::Important | GmailLabel::Other => continue,
            };
            places = places.with(place.into());
        }
        Some(Marking { places, categories })
    }

    /// The category a label is; `None` for one of Gmail's own that has no word, as "Chats", and for one no command could name.
    fn category(&self, name: &MailboxName) -> Option<CategoryName> {
        let is_gmails = self
            .level
            .as_ref()
            .is_some_and(|level| folders::is_in(name, level, self.delimiter));
        CategoryName::new(&name.to_text()).filter(|name| !is_gmails && !is_a_system_name(name))
    }

    /// The labels that are this category: one, unless two names differ only in what my-mail does not tell apart.
    pub(super) fn labels_named(&self, name: &CategoryName) -> Vec<GmailLabel> {
        let is_it = |own: &&MailboxName| {
            let category = self.category(own);
            category.is_some_and(|category| category.key() == name.key())
        };
        let own = self.own.iter().filter(is_it).cloned();
        let mut labels: Vec<GmailLabel> = own.map(GmailLabel::Own).collect();
        if labels.is_empty() && !is_a_system_name(name) {
            // One the user does not show to IMAP: a message has it all the same.
            labels.extend(MailboxName::new(name.as_str()).ok().map(GmailLabel::Own));
        }
        labels.retain(|label| !self.is_snoozed(label));
        labels
    }

    /// The label to give for this category; `None` when no label can have the name.
    pub(super) fn label_for(&self, name: &CategoryName) -> Option<GmailLabel> {
        self.labels_named(name).into_iter().next()
    }

    /// The labels as my-mail's list of categories. Gmail tells their colours to its own pages and its API alone.
    fn categories(&self) -> Vec<RemoteCategory> {
        let mut list: Vec<RemoteCategory> = Vec::with_capacity(self.own.len());
        for own in &self.own {
            let Some((name, server_id)) = self.category(own).zip(label_id(own)) else {
                continue;
            };
            if !list.iter().any(|known| known.name.key() == name.key()) {
                list.push(RemoteCategory {
                    server_id,
                    name,
                    colour: CategoryColour::NONE,
                });
            }
        }
        list
    }

    /// The label with this id of ours.
    fn with_id(&self, id: &ServerId) -> Option<&MailboxName> {
        self.own
            .iter()
            .find(|name| label_id(name).as_ref() == Some(id))
    }
}

/// What a round of the folder list found out about the labels.
#[derive(Debug, Default)]
pub(super) struct Followed {
    /// Whether the account is followed by its labels.
    pub(super) labelled: bool,
    /// The label of snoozed messages.
    pub(super) snoozed: Option<MailboxName>,
    /// The user's own labels, and the category each is.
    labels: Vec<(MailboxName, CategoryName)>,
}

/// The label that puts a message into this place, where ours for snoozed messages has this name.
pub(super) fn label_of(place: Place, snoozed: Option<&MailboxName>) -> Option<GmailLabel> {
    match place {
        Place::Inbox => Some(GmailLabel::Inbox),
        Place::Sent => Some(GmailLabel::Sent),
        Place::Drafts => Some(GmailLabel::Draft),
        Place::Snoozed => snoozed.cloned().map(GmailLabel::Own),
        Place::Spam | Place::Bin => None,
    }
}

impl ImapMailbox {
    /// Whether the account is followed by its labels.
    pub(super) fn is_labelled(&self) -> bool {
        self.known().can.sync_scope == SyncScope::Mailbox
    }

    /// Decides by a new list whether the account is followed by its labels. Then only the folders that are places stay in the list.
    pub(super) fn follow(
        &self,
        connection: &Connection,
        folders: &mut Vec<ServerFolder>,
    ) -> Followed {
        // A list without an inbox is not the whole of it, and is refused later.
        if !folders.iter().any(|folder| folder.name.is_inbox()) {
            return Followed::default();
        }
        let labelled = [Feature::Gmail, Feature::Move, Feature::UidPlus]
            .into_iter()
            .all(|feature| connection.can(feature))
            && is_possible(folders);
        let snoozed = {
            let mut known = self.known();
            known.labelled = None;
            let scope = if labelled {
                SyncScope::Mailbox
            } else {
                SyncScope::Folder
            };
            if known.can.sync_scope != scope {
                known.can.sync_scope = scope;
                known.can.tags = Capabilities::IMAP.tags;
                // It is about other ids.
                known.folders.clear();
                known.moving.clear();
                known.asked.clear();
            }
            if !labelled {
                return Followed::default();
            }
            known.can.tags = Tags::Labels;
            known.snoozed.clone()
        };
        let snoozed = snoozed.and_then(|token| self.place(&token).ok());
        let snoozed = snoozed.map(|place| place.name);
        let level = own_level(folders);
        let labels = folders
            .iter()
            .filter_map(|folder| match what_is(folder, level.as_ref()) {
                FolderAtGmail::Label(category) if !is_a_system_name(&category) => {
                    Some((folder.name.clone(), category))
                }
                _ => None,
            })
            .collect();
        folders.retain(|folder| {
            let is_place = |role: Role| PLACES.iter().any(|(one, _)| *one == role);
            folder.selectable
                && (folder.role.is_some_and(is_place) || Some(&folder.name) == snoozed.as_ref())
        });
        Followed {
            labelled,
            snoozed,
            labels,
        }
    }

    /// Takes over which folder is ours for snoozed messages, as the store has noted it. Its name says nothing: the user can have one like it.
    pub(crate) fn learn_snoozed(&self, noted: Option<&ServerId>) {
        let noted = noted.cloned();
        let mut known = self.known();
        if known.snoozed != noted {
            known.snoozed = noted;
            known.labelled = None;
        }
    }

    /// The label a folder is that is in the list no more, as the account is followed by its labels now: its name goes on as a category. `None` where
    /// it is not, or there is no such label.
    pub(super) fn became(&self, followed: &Followed, folder: &ServerId) -> Option<CategoryName> {
        let name = self.place(folder).ok()?.name;
        let mut labels = followed.labels.iter();
        labels
            .find(|(label, _)| *label == name)
            .map(|(_, category)| category.clone())
    }

    /// The labels, where the account is followed by them.
    ///
    /// # Errors
    ///
    /// [`ImapError::NotReady`] when the folders are others than at the last round of their list: the next one says how to go on.
    pub(super) async fn labelled(
        &self,
        connection: &mut Connection,
    ) -> Result<Option<Arc<Labelled>>, ProviderError> {
        let snoozed = {
            let known = self.known();
            if known.can.sync_scope == SyncScope::Folder {
                return Ok(None);
            }
            if let Some(labelled) = &known.labelled {
                return Ok(Some(Arc::clone(labelled)));
            }
            known.snoozed.clone()
        };
        let listed = connection.folders().await?;
        let token = |folder: &ServerFolder| self.paths.token(&ids::path_of(folder)?);
        let found = Labelled::new(&listed, token, snoozed.as_ref()).ok_or(ImapError::NotReady)?;
        let found = Arc::new(found);
        self.known().labelled = Some(Arc::clone(&found));
        Ok(Some(found))
    }

    /// The same for whoever has no connection yet.
    pub(super) async fn labelled_now(&self) -> Result<Option<Arc<Labelled>>, ProviderError> {
        if !self.is_labelled() {
            return Ok(None);
        }
        let known = self.known().labelled.clone();
        if known.is_some() {
            return Ok(known);
        }
        let mut connection = self.connection().await?;
        self.labelled(&mut connection).await
    }

    /// What messages that were seen in `folder`, a folder that shows a label, are called: by where they are held. `None` for one that is there and
    /// was not found where every message is held, which can be a moment behind; one that is not there is left out.
    pub(super) async fn called(
        &self,
        connection: &mut Connection,
        labelled: &Labelled,
        folder: FolderRef<'_>,
        uids: &UidSet,
    ) -> Result<HashMap<Uid, Option<ServerId>>, ImapError> {
        let numbers = numbers(connection, folder, uids).await?;
        let wanted: BTreeSet<u64> = numbers.values().copied().collect();
        let names = held_by_number(connection, labelled.holders(), &wanted).await?;
        Ok(numbers
            .into_iter()
            .map(|(uid, number)| (uid, names.get(&number).cloned()))
            .collect())
    }

    /// What a message of ours that was just seen under `id` is called: by where it is held, where labels are followed, and as it is otherwise.
    /// `None` when it is not to be seen there yet.
    pub(super) async fn held(
        &self,
        connection: &mut Connection,
        id: ServerId,
    ) -> Result<Option<ServerId>, ProviderError> {
        let Some(labelled) = self.labelled(connection).await? else {
            return Ok(Some(id));
        };
        let Some(at) = MessageAt::read(&id) else {
            return Ok(None);
        };
        if labelled.holder(&at.folder).is_some() {
            return Ok(Some(id));
        }
        let place = self.place(&at.folder)?;
        let folder = FolderRef {
            name: &place.name,
            validity: at.validity,
        };
        let called = self
            .called(connection, &labelled, folder, &UidSet::from(at.uid))
            .await?;
        Ok(called.get(&at.uid).cloned().flatten())
    }

    /// The user's labels, as the list of categories.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Unsupported`](crate::ErrorKind::Unsupported) where the account is not followed by labels, and any other [`ProviderError`].
    pub async fn categories(&self) -> Result<Vec<RemoteCategory>, ProviderError> {
        if !self.is_labelled() {
            return Err(ProviderError::Unsupported(NAME));
        }
        let mut connection = self.connection().await?;
        // As they are now.
        self.known().labelled = None;
        let labelled = self.labelled(&mut connection).await?;
        let labelled = labelled.ok_or(ProviderError::Unsupported(NAME))?;
        Ok(labelled.categories())
    }

    /// Does one change of the list of labels. A label that is deleted is off its messages, and they stay.
    pub(super) async fn change_label(
        &self,
        work: &CategoryWork,
    ) -> Result<CategorySent, ProviderError> {
        let id = match &work.task {
            CategoryTask::ReadList => {
                return Ok(CategorySent::List(self.categories().await?, None));
            }
            CategoryTask::Create(colour) => return self.create_label(work, *colour).await,
            CategoryTask::Recolour(id, _) | CategoryTask::Delete(id) => id,
        };
        let mut connection = self.connection().await?;
        self.known().labelled = None;
        let labelled = self.labelled(&mut connection).await?;
        let Some(name) = labelled.as_ref().and_then(|all| all.with_id(id)) else {
            return Ok(CategorySent::Result(CategoryResult::Gone));
        };
        if let CategoryTask::Recolour(_, colour) = &work.task {
            // A colour is my-mail's own here.
            return Ok(CategorySent::Result(CategoryResult::Now(RemoteCategory {
                server_id: id.clone(),
                name: work.name.clone(),
                colour: *colour,
            })));
        }
        let deleted = connection.delete_folder(name).await;
        self.known().labelled = None;
        match deleted {
            Ok(()) | Err(ImapError::NotFound(_)) => Ok(CategorySent::Result(CategoryResult::Gone)),
            Err(error) => label_trouble(error).map(CategorySent::Result),
        }
    }

    async fn create_label(
        &self,
        work: &CategoryWork,
        colour: CategoryColour,
    ) -> Result<CategorySent, ProviderError> {
        let refused = CategoryResult::Refused(FailureReason::Refused, None);
        if is_a_system_name(&work.name) {
            return Ok(CategorySent::Result(refused));
        }
        let Some((name, server_id)) = MailboxName::new(work.name.as_str())
            .ok()
            .and_then(|name| label_id(&name).map(|id| (name, id)))
        else {
            return Ok(CategorySent::Result(refused));
        };
        let mut connection = self.connection().await?;
        let created = connection.create_folder(&name, None).await;
        self.known().labelled = None;
        let Err(error) = created else {
            return Ok(CategorySent::Result(CategoryResult::Now(RemoteCategory {
                server_id,
                name: work.name.clone(),
                colour,
            })));
        };
        drop(connection);
        match label_trouble(error)? {
            // There may be one of that name already, from somewhere else.
            refused @ CategoryResult::Refused(..) => {
                Ok(CategorySent::List(self.categories().await?, Some(refused)))
            }
            other => Ok(CategorySent::Result(other)),
        }
    }

    /// Sends one change of a folder. They are Gmail's own, all but the one for snoozed messages.
    pub(super) async fn change_place(
        &self,
        work: &FolderWork,
    ) -> Result<FolderSent, ProviderError> {
        match &work.task {
            FolderTask::Create { parent: None, name } if *name == FolderName::new(SNOOZED) => {
                self.make_snoozed().await
            }
            _ => Ok(FolderSent::Result(FolderResult::Refused(
                FailureReason::NotAllowed,
                None,
            ))),
        }
    }

    /// Makes the label for snoozed messages, under a name nobody has. When the answer is lost, the label of a name of ours that was not there
    /// before is ours.
    async fn make_snoozed(&self) -> Result<FolderSent, ProviderError> {
        let mut connection = self.connection().await?;
        let listed = connection.folders().await?;
        let delimiter = folders::delimiter(&listed);
        let before = self.known().before_snoozed.take();
        if let Some(before) = before {
            let mut new = listed
                .iter()
                .filter(|folder| folder.selectable && !before.contains(&folder.name));
            let ours = new.find(|folder| snoozed_names().any(|name| folder.name.to_text() == name));
            if let Some(ours) = ours {
                return self.is_ours(&ours.name, delimiter);
            }
        }
        let mut refused = None;
        for text in snoozed_names() {
            let is_taken =
                |folder: &ServerFolder| folder.name.to_text().to_lowercase() == text.to_lowercase();
            if listed.iter().any(is_taken) {
                continue;
            }
            let name = MailboxName::new(&text).map_err(ImapError::from)?;
            let Err(error) = connection.create_folder(&name, None).await else {
                return self.is_ours(&name, delimiter);
            };
            // Made elsewhere this moment, or a name that Gmail keeps for itself.
            if matches!(error, ImapError::AlreadyExists(_) | ImapError::Refused(_)) {
                refused = Some(error.to_string());
                continue;
            }
            // It may be there all the same.
            let names: HashSet<MailboxName> =
                listed.iter().map(|folder| folder.name.clone()).collect();
            self.known().before_snoozed = Some(names);
            return Ok(FolderSent::Result(match verdict(error) {
                Verdict::Refused(reason, details) => FolderResult::Refused(reason, details),
                Verdict::Failing | Verdict::Look => FolderResult::Failing,
                Verdict::Trouble(error) => return Err(error.into()),
            }));
        }
        Ok(FolderSent::Result(FolderResult::Refused(
            FailureReason::NameTaken,
            refused,
        )))
    }

    /// From here on it is ours; the store notes it with the answer.
    fn is_ours(
        &self,
        name: &MailboxName,
        delimiter: Option<char>,
    ) -> Result<FolderSent, ProviderError> {
        let path = ids::write_path(name, delimiter, true).ok_or(ImapError::NotReady)?;
        let token = self.paths.token(&path).or_else(ids::new_token);
        let token = token.ok_or(ImapError::NotReady)?;
        self.paths.learn(&token, &path);
        {
            let mut known = self.known();
            known.snoozed = Some(token.clone());
            known.labelled = None;
        }
        let folder = RemoteFolder {
            server_id: token.clone(),
            parent: None,
            // Whatever the label is called at Gmail, it has our name here: the user knows it as that.
            name: FolderName::new(SNOOZED),
            role: FolderRole::Regular,
            unread: 0,
            total: 0,
            hidden: false,
        };
        Ok(FolderSent::At(
            FolderResult::Made(folder),
            vec![(token, path)],
        ))
    }
}

/// What a failure means for a change of the list of labels.
fn label_trouble(error: ImapError) -> Result<CategoryResult, ProviderError> {
    Ok(match verdict(error) {
        Verdict::Refused(reason, details) => CategoryResult::Refused(reason, details),
        Verdict::Failing | Verdict::Look => CategoryResult::Failing,
        Verdict::Trouble(error) => return Err(error.into()),
    })
}

/// The numbers Gmail has for these messages.
async fn numbers(
    connection: &mut Connection,
    folder: FolderRef<'_>,
    uids: &UidSet,
) -> Result<HashMap<Uid, u64>, ImapError> {
    let mut found = HashMap::new();
    let mut left = uids.clone();
    while !left.is_empty() {
        let batch = connection.gmail_ids(folder, &left).await?;
        found.extend(batch.found.iter().map(|ids| (ids.uid, ids.message)));
        if let Some(reply) = batch.busy {
            return Err(ImapError::Unavailable(reply));
        }
        if batch.left.len() >= left.len() {
            break;
        }
        left = batch.left;
    }
    Ok(found)
}

/// What the messages with these numbers at Gmail are called in `holders`. One that is in none of them is left out, after a second look: a folder
/// can be a moment behind.
pub(super) async fn held_by_number(
    connection: &mut Connection,
    holders: &[Holder],
    wanted: &BTreeSet<u64>,
) -> Result<HashMap<u64, ServerId>, ImapError> {
    let mut names: HashMap<u64, ServerId> = HashMap::new();
    for tries in 0..TRIES {
        if names.len() == wanted.len() {
            break;
        }
        if tries > 0 {
            tokio::time::sleep(WAIT).await;
        }
        for holder in holders {
            let missing: Vec<u64> = wanted
                .iter()
                .filter(|number| !names.contains_key(number))
                .copied()
                .collect();
            for some in missing.chunks(AT_ONCE) {
                names.extend(numbered_in(connection, holder, some).await?);
            }
        }
    }
    Ok(names)
}

/// Those of the messages with these numbers that `holder` has, by their numbers, with their ids.
async fn numbered_in(
    connection: &mut Connection,
    holder: &Holder,
    wanted: &[u64],
) -> Result<HashMap<u64, ServerId>, ImapError> {
    let validity = validity_of(connection, &holder.name).await?;
    let at = FolderRef {
        name: &holder.name,
        validity,
    };
    let condition = match wanted {
        [] => return Ok(HashMap::new()),
        [one] => Condition::Is(Term::GmailMessage(*one)),
        all => Condition::AnyOf(all.iter().copied().map(Term::GmailMessage).collect()),
    };
    let query = Query {
        conditions: vec![condition],
        newest: None,
    };
    let uids = connection.search(at, &query).await?;
    let found = numbers(connection, at, &uids).await?;
    Ok(found
        .into_iter()
        .filter(|(_, number)| wanted.contains(number))
        .map(|(uid, number)| (number, ids::message_id(&holder.token, validity, uid)))
        .collect())
}
