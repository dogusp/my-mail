//! Old mail from an import: `messages.insert` with the labels it is to have, and the look afterwards. What is common to all providers is
//! told in [`crate::putting`].
//!
//! - **A folder of an import is a label of the user's**, `Old mail/Plans` for one in another, and at the same time a category. A label
//!   that is to be on a message is made the same way before; one that is not there is left out, and the look says so.
//! - **The date is that of the `Date` line.** Gmail takes no other.
//! - **Gmail says only about how large a message is**, so one that is found by its name is always read whole.
//! - **The search can be behind.** That nothing is found proves nothing.
//! - **An id never means another message**, so one that was told is not doubted later.
//! - **An id that was told can be an older message's.** Google does not say what `insert` does with a message that is there already, so
//!   a message counts as new only when the history says that it was added after the moment before
//!   (<https://developers.google.com/workspace/gmail/api/reference/rest/v1/users.history/list>).
//! - **Gmail puts `SENT` itself on what the user wrote**
//!   (<https://developers.google.com/workspace/gmail/api/guides/labels>), so that is no doing of theirs.

use std::collections::HashSet;
use std::time::Duration;

use my_mail_gmail::{
    GmailError, HistoryEvent, HistoryId, Insertion, LabelEdit, LabelId, ListQuery,
    MAX_INSERT_BYTES, Marked, Message, MessageFile, MessageId, PageToken, SystemLabel, ThreadId,
};
use my_mail_model::{FolderName, InternetId, Place, ServerId};

use super::labels::{Labels, Target, label_of, target};
use super::{GmailMailbox, NAME, is_of_one_item, map, message_id};
use crate::error::{ErrorKind, ProviderError};
use crate::putting::{
    FolderMade, Found, Hashed, Known, KnownPage, Look, Nowhere, OldMessage, Permission, PutEnd,
    PutFacts, PutFolder, PutLoss, PutRefusal, Removed, answers_from, missing, same_second,
};
use crate::reading::DownloadError;

/// How many messages are read at a time.
const AT_ONCE: usize = 100;
/// The most messages of one name that are read whole to know which is ours.
const MOST_ALIKE: usize = 20;
/// How much more than ours a message can have and still be read to the end.
const ADDED: u64 = 64 * 1024;
/// How often the history is asked for a message that was just put in, and how long is waited in between.
const HISTORY_TRIES: u32 = 2;
const HISTORY_WAIT: Duration = Duration::from_secs(1);
/// The most pages of it: more means that so much else came at the same time that nobody waits for it.
const HISTORY_PAGES: usize = 5;
/// What stands between the levels of a label's name.
const SEPARATOR: char = '/';

/// Where an import puts its mail.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Aim {
    /// It gets this label.
    Label(LabelId),
    /// It gets none.
    AllMail,
}

impl Aim {
    /// `None` for what is no folder of Gmail's.
    fn of(folder: &PutFolder) -> Option<Self> {
        match target(&folder.server_id) {
            Some(Target::In(place)) => label_of(place).map(|label| Self::Label(label.id())),
            Some(Target::AllMail) => Some(Self::AllMail),
            None => LabelId::new(folder.server_id.as_str()).map(Self::Label),
        }
    }

    /// Whether a message with these labels is there. Mail in the bin or in spam is there alone.
    fn has(&self, message: &Message) -> bool {
        let set_aside = [SystemLabel::Trash, SystemLabel::Spam];
        match self {
            Self::Label(label) => {
                message.labels.contains(label)
                    && set_aside
                        .iter()
                        .all(|aside| aside.id() == *label || !message.has(*aside))
            }
            Self::AllMail => !Place::ALL
                .into_iter()
                .filter_map(label_of)
                .any(|label| message.has(label)),
        }
    }

    fn query(&self) -> ListQuery {
        match self {
            Self::Label(label) => ListQuery::labelled(label.clone()),
            Self::AllMail => ["-in:inbox", "-in:sent", "-in:drafts"]
                .into_iter()
                .fold(ListQuery::all(), ListQuery::matching),
        }
    }
}

fn gone() -> ProviderError {
    ProviderError::Gone(NAME)
}

fn aim(folder: &PutFolder) -> Result<Aim, ProviderError> {
    Aim::of(folder).ok_or_else(gone)
}

fn internet_id(message: &Message) -> Option<InternetId> {
    message.headers.get("Message-ID").and_then(InternetId::new)
}

/// The words that find a message by its name; `None` when the name has signs that mean something to the search, or letters that a
/// header has in more than one way.
fn name_words(id: &InternetId) -> Option<String> {
    let id = id.as_str();
    let is_plain = id.bytes().all(|byte| byte.is_ascii_graphic());
    (is_plain && !id.contains(['"', '{', '}', '(', ')', '\\'])).then(|| format!("rfc822msgid:{id}"))
}

fn losses(message: &Message, labels: &Labels, wanted: &OldMessage<'_>) -> Vec<PutLoss> {
    let marks = labels.marks(&message.labels);
    let mut losses = Vec::new();
    if !message
        .received_at
        .is_some_and(|date| same_second(date, wanted.date))
    {
        losses.push(PutLoss::Date(message.received_at));
    }
    if marks.unread == wanted.read {
        losses.push(PutLoss::Read);
    }
    if wanted.flagged && !marks.flagged {
        losses.push(PutLoss::Flag);
    }
    let labels = missing(wanted.labels, &marks.categories);
    if !labels.is_empty() {
        losses.push(PutLoss::Labels(labels));
    }
    losses
}

/// Whether the user did something with this message of an import since it came in. A label nobody knows is taken for theirs.
fn is_the_users(
    message: &Message,
    labels: &Labels,
    aim: &Aim,
    given: &OldMessage<'_>,
    answered: &HashSet<ThreadId>,
) -> bool {
    let names = given.labels.iter();
    let own: Vec<LabelId> = names.flat_map(|name| labels.named(name)).collect();
    let is_new = |label: &LabelId| {
        *aim != Aim::Label(label.clone())
            && match label.system() {
                Some(SystemLabel::Inbox) => true,
                Some(SystemLabel::Starred) => !given.flagged,
                Some(_) => false,
                None => !own.contains(label) && (labels.has(label) || !labels.knows(label)),
            }
    };
    message.labels.iter().any(is_new)
        || message
            .thread_id
            .as_ref()
            .is_some_and(|thread| answered.contains(thread))
}

impl GmailMailbox {
    pub(crate) async fn may_put(&self) -> Result<Permission, ProviderError> {
        let Err(error) = self.client.profile().await else {
            return Ok(Permission::Granted);
        };
        match error.kind() {
            my_mail_gmail::ErrorKind::PermissionMissing => Ok(Permission::Missing),
            my_mail_gmail::ErrorKind::BlockedByAdmin
            | my_mail_gmail::ErrorKind::ApiDisabled
            | my_mail_gmail::ErrorKind::AccessDenied => Ok(Permission::Refused(error.to_string())),
            _ => Err(error.into()),
        }
    }

    pub(crate) const fn put_facts(senders: usize) -> PutFacts {
        PutFacts {
            largest: Some(MAX_INSERT_BYTES),
            a_day: None,
            separator: Some(SEPARATOR),
            senders,
            search_lags: true,
            names_messages: true,
            can_delete: false,
            keeps_labels: true,
            date_from_header: true,
        }
    }

    /// The whole name of a label called `name` in `parent`; `None` when nothing can be in that one.
    async fn whole_name(
        &self,
        parent: Option<&PutFolder>,
        name: &FolderName,
    ) -> Result<Option<String>, ProviderError> {
        let Some(parent) = parent else {
            return Ok(Some(name.as_str().to_owned()));
        };
        let Aim::Label(above) = aim(parent)? else {
            return Ok(None);
        };
        // As it is now: the user may have given it another name.
        let labels = self.client.labels().await?;
        let above = labels
            .iter()
            .find(|label| label.id == above)
            .ok_or_else(gone)?;
        Ok((!above.is_system).then(|| format!("{}{SEPARATOR}{}", above.name, name.as_str())))
    }

    pub(crate) async fn make_put_folder(
        &self,
        parent: Option<&PutFolder>,
        name: &FolderName,
    ) -> Result<FolderMade, ProviderError> {
        let Some(name) = self.whole_name(parent, name).await? else {
            return Ok(FolderMade::Refused(None));
        };
        let made = self
            .client
            .create_label(&LabelEdit::new().name(&name))
            .await;
        // They are not as they were any more.
        self.known().labels = None;
        match made {
            Ok(label) => Ok(match put_folder(&label.id, &label.name) {
                Some(folder) => FolderMade::Made(folder),
                None => FolderMade::Refused(None),
            }),
            Err(error) => {
                let is_taken = error.kind() == my_mail_gmail::ErrorKind::AlreadyExists;
                if !is_taken && !matches!(error, GmailError::Rejected(_)) {
                    return Err(error.into());
                }
                // Gmail has two ways to say that there is one.
                Ok(match self.label_called(&name).await? {
                    Some(folder) => FolderMade::WasThere(folder),
                    None => FolderMade::Refused(Some(error.to_string())),
                })
            }
        }
    }

    /// The label of the user's with this whole name. Gmail does not have two that differ in their case alone.
    async fn label_called(&self, name: &str) -> Result<Option<PutFolder>, ProviderError> {
        let labels = self.client.labels().await?;
        let mut own = labels.iter().filter(|label| !label.is_system);
        let folded = name.to_lowercase();
        let found = own
            .clone()
            .find(|label| label.name == name)
            .or_else(|| own.find(|label| label.name.to_lowercase() == folded));
        Ok(found.and_then(|label| put_folder(&label.id, &label.name)))
    }

    pub(crate) async fn find_put_folder(
        &self,
        parent: Option<&PutFolder>,
        name: &FolderName,
    ) -> Result<Option<PutFolder>, ProviderError> {
        if parent.is_none() && name.as_str().eq_ignore_ascii_case("inbox") {
            return Ok(put_folder(&SystemLabel::Inbox.id(), "Inbox"));
        }
        match self.whole_name(parent, name).await? {
            Some(name) => self.label_called(&name).await,
            None => Ok(None),
        }
    }

    /// The labels a message gets.
    async fn labels_to_put(
        &self,
        aim: &Aim,
        message: &OldMessage<'_>,
    ) -> Result<Vec<LabelId>, ProviderError> {
        let mut labels = self.labels().await?;
        let is_known = |labels: &Labels| {
            let mut names = message.labels.iter();
            names.all(|name| !labels.named(name).is_empty())
        };
        if !is_known(&labels) {
            // One may have been made since they were last seen.
            labels = self.labels_now().await?;
        }
        let mut all: Vec<LabelId> = match aim {
            Aim::Label(label) => vec![label.clone()],
            Aim::AllMail => Vec::new(),
        };
        if !message.read {
            all.push(SystemLabel::Unread.id());
        }
        if message.flagged {
            all.push(SystemLabel::Starred.id());
        }
        for label in message.labels.iter().flat_map(|name| labels.named(name)) {
            if !all.contains(&label) {
                all.push(label);
            }
        }
        Ok(all)
    }

    pub(crate) async fn put_old(
        &self,
        folder: &PutFolder,
        message: OldMessage<'_>,
        file: &mut dyn MessageFile,
    ) -> Result<PutEnd, ProviderError> {
        let aim = aim(folder)?;
        if aim == Aim::Label(SystemLabel::Draft.id()) {
            // Everything in it is a draft.
            return Err(ProviderError::Unsupported(NAME));
        }
        let mut how = Insertion::default();
        how.labels = self.labels_to_put(&aim, &message).await?;
        let before = self.client.profile().await?.history_id;
        let done = self
            .client
            .insert_file(file, message.size, &how, &|_| {})
            .await;
        let error = match done {
            Ok(put) => {
                let is_new = self.came_after(before, &put.id).await;
                let id = put.id.as_str().parse().ok();
                return Ok(PutEnd::Put(id.filter(|_| is_new)));
            }
            Err(error) => error,
        };
        let why = match &error {
            GmailError::TooLarge(_) | GmailError::MessageTooLarge { .. } => PutRefusal::TooLarge,
            GmailError::Rejected(_) => {
                // It says no to a message with a label that is gone, too.
                let labels = self.labels_now().await?;
                if let Aim::Label(label) = &aim
                    && !labels.knows(label)
                {
                    return Err(gone());
                }
                if how.labels.iter().all(|label| labels.knows(label)) {
                    PutRefusal::NotTaken
                } else {
                    PutRefusal::Failing
                }
            }
            _ => return Err(error.into()),
        };
        Ok(PutEnd::Refused(why, Some(error.to_string())))
    }

    /// Whether the history says that this message was added to the mailbox after `before`. That the history is silent, or cannot be
    /// asked, is no.
    async fn came_after(&self, before: HistoryId, id: &MessageId) -> bool {
        for tries in 0..HISTORY_TRIES {
            if tries > 0 {
                tokio::time::sleep(HISTORY_WAIT).await;
            }
            match self.was_added(before, id).await {
                Ok(true) => return true,
                Ok(false) => {}
                Err(error) => {
                    tracing::debug!(%error, "whether a message is new is not known");
                    return false;
                }
            }
        }
        tracing::debug!("a message that was put in is not said to be new");
        false
    }

    async fn was_added(&self, before: HistoryId, id: &MessageId) -> Result<bool, GmailError> {
        let mut next: Option<PageToken> = None;
        for _ in 0..HISTORY_PAGES {
            let page = self.client.history_page(before, next.as_ref()).await?;
            let mut events = page.records.iter().flat_map(|record| &record.events);
            if events
                .any(|event| matches!(event, HistoryEvent::Added { id: added, .. } if added == id))
            {
                return Ok(true);
            }
            next = page.next;
            if next.is_none() {
                break;
            }
        }
        Ok(false)
    }

    /// The conversations the user sent something in since these messages came in.
    async fn answered(
        &self,
        messages: &[(ServerId, OldMessage<'_>)],
    ) -> Result<HashSet<ThreadId>, ProviderError> {
        let sent = ListQuery::labelled(SystemLabel::Sent.id());
        let sent = match answers_from(messages) {
            Some(from) => sent.received_after(from),
            None => sent,
        };
        let sent = self.client.all_messages(&sent).await?;
        Ok(sent.into_iter().filter_map(|one| one.thread_id).collect())
    }

    pub(crate) async fn find_old(
        &self,
        folder: &PutFolder,
        message: OldMessage<'_>,
        known: &[ServerId],
    ) -> Result<Found, ProviderError> {
        let aim = aim(folder)?;
        let query = if let Some(words) = name_words(message.internet_id) {
            aim.query().matching(&words)
        } else {
            let by = |seconds: i64| {
                let millis = message.date.unix_millis().saturating_add(seconds * 1000);
                my_mail_model::Timestamp::from_unix_millis(millis)
            };
            aim.query().received_after(by(-2)).received_before(by(2))
        };
        let ids: Vec<MessageId> = self
            .client
            .all_messages(&query)
            .await?
            .into_iter()
            .map(|listed| listed.id)
            .filter(|id| !known.iter().any(|known| known.as_str() == id.as_str()))
            .collect();
        let mut alike = Vec::new();
        for ids in ids.chunks(AT_ONCE) {
            let messages = self.client.message_summaries(ids).await?;
            alike.extend(messages.into_iter().flatten().filter(|one| {
                aim.has(one) && internet_id(one).as_ref() == Some(message.internet_id)
            }));
        }
        if alike.is_empty() {
            return Ok(Found::NotYet);
        }
        if alike.len() > MOST_ALIKE {
            return Ok(Found::Unsure);
        }
        let mut same = Vec::new();
        for one in &alike {
            let Ok(id) = one.id.as_str().parse() else {
                continue;
            };
            if self.has_bytes(&id, &message).await? {
                same.push(id);
            }
        }
        Ok(if same.is_empty() {
            Found::Unsure
        } else {
            Found::There(same)
        })
    }

    /// Whether the message with this id is the same in every byte.
    async fn has_bytes(
        &self,
        id: &ServerId,
        message: &OldMessage<'_>,
    ) -> Result<bool, ProviderError> {
        let mut nowhere = Nowhere;
        let mut sum = Hashed::new(&mut nowhere);
        let limit = message.size.saturating_add(ADDED);
        match self.download(id, None, &mut sum, limit, |_| {}).await {
            Ok(_) => Ok(sum.finish() == *message.sha256),
            Err(DownloadError::Provider(error)) if error.kind() != ErrorKind::NotFound => {
                Err(error)
            }
            // Larger, or gone since.
            Err(_) => Ok(false),
        }
    }

    /// These messages, in the order asked: `Ok(None)` for one that is gone, and an error for one Gmail does not describe.
    async fn summaries(
        &self,
        ids: &[MessageId],
    ) -> Result<Vec<Result<Option<Message>, GmailError>>, ProviderError> {
        let mut all = Vec::with_capacity(ids.len());
        for part in ids.chunks(AT_ONCE) {
            match self.client.message_summaries(part).await {
                Ok(messages) => all.extend(messages.into_iter().map(Ok)),
                // One of them, and nobody knows which.
                Err(error) if is_of_one_item(&error) => {
                    for id in part {
                        let one = std::slice::from_ref(id);
                        match self.client.message_summaries(one).await {
                            Ok(mut found) => all.push(Ok(found.pop().flatten())),
                            Err(error) if is_of_one_item(&error) => all.push(Err(error)),
                            Err(error) => return Err(error.into()),
                        }
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(all)
    }

    pub(crate) async fn look_at_old(
        &self,
        folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
    ) -> Result<Vec<Look>, ProviderError> {
        let aim = aim(folder)?;
        let ids: Option<Vec<MessageId>> = messages.iter().map(|(id, _)| message_id(id)).collect();
        // No id of Gmail's was ever told for one of them.
        let ids = ids.ok_or_else(gone)?;
        let found = self.summaries(&ids).await?;
        let labels = self.labels_of(found.iter().flatten().flatten()).await?;
        Ok(found
            .iter()
            .zip(messages)
            .map(|(found, (_, wanted))| match found {
                Ok(Some(message)) if aim.has(message) => {
                    Look::There(losses(message, &labels, wanted))
                }
                Ok(_) => Look::Gone,
                Err(_) => Look::CannotTell,
            })
            .collect())
    }

    pub(crate) async fn list_known(
        &self,
        folder: &PutFolder,
        after: Option<&str>,
    ) -> Result<KnownPage, ProviderError> {
        let aim = aim(folder)?;
        let after = after
            .map(|text| PageToken::new(text).ok_or(ProviderError::Unreadable(NAME)))
            .transpose()?;
        let page = self
            .client
            .message_page(&aim.query(), after.as_ref())
            .await?;
        let ids: Vec<MessageId> = page.items.into_iter().map(|listed| listed.id).collect();
        let found = self.summaries(&ids).await?;
        let labels = Labels::default();
        let messages = found
            .iter()
            .flatten()
            .flatten()
            .filter_map(|message| {
                let placed = map::placed(message, &labels)?.message;
                Some(Known {
                    server_id: placed.server_id,
                    internet_id: internet_id(message),
                    date: placed.received_at,
                    size: placed.size,
                })
            })
            .collect();
        Ok(KnownPage {
            messages,
            next: page.next.map(|next| next.as_str().to_owned()),
        })
    }

    /// Counted by the list: the numbers Gmail gives with a label do not say whether the bin is in them.
    pub(crate) async fn count_put(&self, folder: &PutFolder) -> Result<u64, ProviderError> {
        let aim = aim(folder)?;
        if let Aim::Label(label) = &aim
            && !self.labels_now().await?.knows(label)
        {
            return Err(gone());
        }
        Ok(self.client.all_messages(&aim.query()).await?.len() as u64)
    }

    pub(crate) async fn remove_old_mail(
        &self,
        folder: &PutFolder,
        messages: &[(ServerId, OldMessage<'_>)],
    ) -> Result<Vec<Removed>, ProviderError> {
        let aim = aim(folder)?;
        let mut said = Vec::with_capacity(messages.len());
        for part in messages.chunks(AT_ONCE) {
            let ids: Vec<Option<MessageId>> = part.iter().map(|(id, _)| message_id(id)).collect();
            let asked: Vec<MessageId> = ids.iter().flatten().cloned().collect();
            // Right before: the user may have put one somewhere else, or done something with it.
            let seen = async {
                let answered = self.answered(part).await?;
                let found = self.summaries(&asked).await?;
                let labels = self.labels_of(found.iter().flatten().flatten()).await?;
                Ok::<_, ProviderError>((found, labels, answered))
            };
            let (found, labels, answered) = match seen.await {
                Ok(seen) => seen,
                Err(error) if said.is_empty() => return Err(error),
                Err(error) => {
                    tracing::debug!(%error, "not all of an import could be removed");
                    said.resize(messages.len(), Removed::Failed);
                    return Ok(said);
                }
            };
            let mut found = found.into_iter();
            let first = said.len();
            let mut to_go = Vec::new();
            for (id, (_, given)) in ids.into_iter().zip(part) {
                let Some(id) = id else {
                    said.push(Removed::Left);
                    continue;
                };
                said.push(match found.next() {
                    Some(Ok(Some(message)))
                        if aim.has(&message)
                            && is_the_users(&message, &labels, &aim, given, &answered) =>
                    {
                        Removed::Changed
                    }
                    Some(Ok(Some(message))) if aim.has(&message) => {
                        to_go.push((said.len(), id));
                        Removed::Failed
                    }
                    Some(Ok(Some(message))) if message.has(SystemLabel::Trash) => Removed::Gone,
                    Some(Ok(Some(_))) => Removed::Moved,
                    Some(Ok(None)) => Removed::Gone,
                    Some(Err(_)) | None => Removed::Failed,
                });
            }
            let ids: Vec<MessageId> = to_go.iter().map(|(_, id)| id.clone()).collect();
            match self.client.trash(&ids).await {
                Ok(marked) => {
                    for ((at, _), marked) in to_go.iter().zip(marked) {
                        if matches!(marked, Marked::Done | Marked::Gone) {
                            said[*at] = Removed::Gone;
                        }
                    }
                }
                Err(error) if first == 0 => return Err(error.into()),
                Err(error) => {
                    tracing::debug!(%error, "not all of an import could be removed");
                    said.resize(messages.len(), Removed::Failed);
                    return Ok(said);
                }
            }
        }
        Ok(said)
    }

    /// Deleting a label deletes no message: whatever comes into it meanwhile only loses it.
    pub(crate) async fn remove_put_folder(
        &self,
        folder: &PutFolder,
    ) -> Result<bool, ProviderError> {
        let Aim::Label(id) = aim(folder)? else {
            return Ok(false);
        };
        if id.system().is_some() {
            return Ok(false);
        }
        let labels = self.client.labels().await?;
        let Some(label) = labels.iter().find(|label| label.id == id) else {
            return Ok(true);
        };
        let within = format!("{}{SEPARATOR}", label.name);
        let has_labels = labels.iter().any(|one| one.name.starts_with(&within));
        let query = ListQuery::labelled(id.clone());
        if has_labels
            || !self
                .client
                .message_page(&query, None)
                .await?
                .items
                .is_empty()
        {
            return Ok(false);
        }
        self.client.delete_label(&id).await?;
        Ok(!self.labels_now().await?.knows(&id))
    }
}

fn put_folder(id: &LabelId, name: &str) -> Option<PutFolder> {
    Some(PutFolder {
        server_id: id.as_str().parse().ok()?,
        path: Some(name.to_owned()),
    })
}
