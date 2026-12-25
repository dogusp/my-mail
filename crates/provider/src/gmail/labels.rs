//! Gmail's labels as my-mail's folders, categories and marks.
//!
//! - **Folders** are six, and always the same. Their names are my-mail's: the API calls them `INBOX` and `TRASH` in every
//!   language. All Mail has no label; it holds what is in none of the others.
//! - **A category is a label of the user's**, by its whole name (`Travel/Norway`). On a message the store has names, so an id nobody
//!   knows yet has the labels read again.
//! - **Snoozed messages have a label of my-mail's**, which is made with the first snooze (`snoozed`). It is a folder and no category, and it is ours by
//!   its id alone, which the store has noted: a label of that name that somebody else made is the user's, and a category.
//! - Gmail's tabs, Important and whatever else it adds are no marks of my-mail's and are passed over.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use my_mail_gmail::{Label, LabelId, SystemLabel};
use my_mail_model::{
    CategoryName, DeltaCursor, DeltaLink, Folder, FolderName, FolderRole, Marks, Place, Places,
    RemoteFolder, SNOOZED, ServerId,
};
use my_mail_store::{FolderChange, RemoteCategory};

use super::{GmailMailbox, NAME, colours};
use crate::error::ProviderError;
use crate::sync::{FolderChanges, Roles};

/// The id of All Mail, which has none at Gmail. No label has it: Gmail's own are in capitals, and the user's begin with `Label_`.
pub(super) const ALL_MAIL: &str = "all-mail";
/// The folder list is read whole each time.
const LIST: &str = "labels";

/// A folder: its place, `None` for All Mail, with its label, role and name.
type Fixed = (Option<Place>, Option<SystemLabel>, FolderRole, &'static str);

const FOLDERS: [Fixed; 6] = [
    (
        Some(Place::Inbox),
        Some(SystemLabel::Inbox),
        FolderRole::Inbox,
        "Inbox",
    ),
    (
        Some(Place::Drafts),
        Some(SystemLabel::Draft),
        FolderRole::Drafts,
        "Drafts",
    ),
    (
        Some(Place::Sent),
        Some(SystemLabel::Sent),
        FolderRole::SentItems,
        "Sent",
    ),
    (None, None, FolderRole::Archive, "All Mail"),
    (
        Some(Place::Spam),
        Some(SystemLabel::Spam),
        FolderRole::JunkEmail,
        "Spam",
    ),
    (
        Some(Place::Bin),
        Some(SystemLabel::Trash),
        FolderRole::DeletedItems,
        "Trash",
    ),
];

/// What a folder of the store is at Gmail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    /// In this place.
    In(Place),
    /// In none: All Mail.
    AllMail,
}

/// The folder with this id; `None` for one that is not Gmail's own. That of snoozed messages is [`Labels::target`]'s to say.
pub(super) fn target(id: &ServerId) -> Option<Target> {
    if id.as_str() == ALL_MAIL {
        return Some(Target::AllMail);
    }
    FOLDERS.iter().find_map(|(place, label, ..)| {
        let is_it = label.is_some_and(|label| label.as_str() == id.as_str());
        place.filter(|_| is_it).map(Target::In)
    })
}

/// The label of Gmail's that says a message is in this place. It has none for snoozed messages: theirs is one of the user's.
pub(super) const fn label_of(place: Place) -> Option<SystemLabel> {
    Some(match place {
        Place::Inbox => SystemLabel::Inbox,
        Place::Sent => SystemLabel::Sent,
        Place::Drafts => SystemLabel::Draft,
        Place::Spam => SystemLabel::Spam,
        Place::Bin => SystemLabel::Trash,
        Place::Snoozed => return None,
    })
}

/// The labels of a mailbox.
#[derive(Debug, Default)]
pub(super) struct Labels {
    /// The user's own, each with its category, when its name makes one.
    own: BTreeMap<LabelId, Option<CategoryName>>,
    /// Those my-mail has nothing for: Gmail's.
    others: BTreeSet<LabelId>,
    /// That of snoozed messages, when there is one.
    snoozed: Option<LabelId>,
    list: Vec<RemoteCategory>,
}

impl Labels {
    /// `snoozed` is the one that is noted as ours.
    pub(super) fn new(labels: Vec<Label>, snoozed: Option<&LabelId>) -> Self {
        let mut all = Self::default();
        for label in labels {
            if label.is_system {
                all.others.insert(label.id);
                continue;
            }
            if Some(&label.id) == snoozed {
                all.snoozed = Some(label.id);
                continue;
            }
            let name = CategoryName::new(&label.name);
            if let (Some(name), Ok(server_id)) = (&name, label.id.as_str().parse()) {
                all.list.push(RemoteCategory {
                    server_id,
                    name: name.clone(),
                    colour: colours::from_gmail(label.color),
                });
            }
            all.own.insert(label.id, name);
        }
        all
    }

    /// Whether the label is one of these, or one of those that every mailbox has.
    pub(super) fn knows(&self, label: &LabelId) -> bool {
        label.system().is_some()
            || self.own.contains_key(label)
            || self.others.contains(label)
            || self.snoozed.as_ref() == Some(label)
    }

    /// The folder with this id; `None` for one that is not there.
    pub(super) fn target(&self, id: &ServerId) -> Option<Target> {
        let is_snoozed = self
            .snoozed
            .as_ref()
            .is_some_and(|label| label.as_str() == id.as_str());
        if is_snoozed {
            Some(Target::In(Place::Snoozed))
        } else {
            target(id)
        }
    }

    /// The label that says a message is in this place.
    pub(super) fn of_place(&self, place: Place) -> Option<LabelId> {
        match label_of(place) {
            Some(label) => Some(label.id()),
            None => self.snoozed.clone(),
        }
    }

    /// Whether it is one of the user's own.
    pub(super) fn has(&self, label: &LabelId) -> bool {
        self.own.contains_key(label)
    }

    /// The list of categories.
    pub(super) fn categories(&self) -> &[RemoteCategory] {
        &self.list
    }

    /// The labels that are this category: one, unless two names differ only in what my-mail does not tell apart.
    pub(super) fn named(&self, name: &CategoryName) -> Vec<LabelId> {
        let key = name.key();
        self.own
            .iter()
            .filter(|(_, own)| own.as_ref().is_some_and(|own| own.key() == key))
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// The category a label of the user's is.
    pub(super) fn category(&self, label: &LabelId) -> Option<&CategoryName> {
        self.own.get(label)?.as_ref()
    }

    /// What these labels say of a message.
    pub(super) fn marks<'a>(&self, labels: impl IntoIterator<Item = &'a LabelId>) -> Marks {
        let mut marks = Marks::default();
        let mut places = Vec::new();
        for label in labels {
            match label.system() {
                Some(SystemLabel::Unread) => marks.unread = true,
                Some(SystemLabel::Starred) => marks.flagged = true,
                Some(system) => places.extend(
                    Place::ALL
                        .into_iter()
                        .find(|place| label_of(*place) == Some(system)),
                ),
                None if self.snoozed.as_ref() == Some(label) => places.push(Place::Snoozed),
                None => {
                    if let Some(name) = self.category(label)
                        && !marks.categories.iter().any(|one| one.key() == name.key())
                    {
                        marks.categories.push(name.clone());
                    }
                }
            }
        }
        marks.places = places.into_iter().collect::<Places>();
        marks
    }

    /// The labels that are marks of my-mail's.
    pub(super) fn that_count(&self) -> Vec<LabelId> {
        let places = Place::ALL
            .into_iter()
            .filter_map(|place| self.of_place(place));
        places
            .chain([SystemLabel::Unread, SystemLabel::Starred].map(SystemLabel::id))
            .chain(
                self.own
                    .iter()
                    .filter(|(_, name)| name.is_some())
                    .map(|(id, _)| id.clone()),
            )
            .collect()
    }
}

/// A round of the folder list as Gmail gave it.
#[derive(Debug)]
pub struct ListedLabels(Vec<RemoteFolder>);

impl ListedLabels {
    pub(super) fn into_folders(self) -> Vec<RemoteFolder> {
        self.0
    }
}

/// The folder of snoozed messages. Whatever the label is called at Gmail, it has our name here: the user knows it as that.
pub(super) fn snoozed_folder(label: &LabelId) -> Option<RemoteFolder> {
    Some(RemoteFolder {
        server_id: label.as_str().parse().ok()?,
        parent: None,
        name: FolderName::new(SNOOZED),
        role: FolderRole::Regular,
        unread: 0,
        total: 0,
        hidden: false,
    })
}

fn count(count: u64) -> u32 {
    u32::try_from(count).unwrap_or(u32::MAX)
}

impl GmailMailbox {
    /// The folders with their counts.
    pub(crate) async fn folder_round(&self) -> Result<(DeltaCursor, ListedLabels), ProviderError> {
        let snoozed = self.known().snoozed.clone();
        let labels: Vec<LabelId> = FOLDERS
            .iter()
            .filter_map(|(_, label, ..)| label.map(SystemLabel::id))
            .chain([SystemLabel::Unread.id()])
            .chain(snoozed.clone())
            .collect();
        let counted: HashMap<LabelId, (u64, u64)> = self
            .client
            .label_counts(&labels)
            .await?
            .into_iter()
            .flatten()
            .filter_map(|label| {
                let counts = label.counts?;
                Some((label.id, (counts.messages, counts.unread)))
            })
            .collect();
        let of = |label: SystemLabel| counted.get(&label.id()).copied().unwrap_or_default();
        // Not counted, it is gone from the mailbox.
        let snoozed = snoozed.and_then(|label| Some((*counted.get(&label)?, label)));
        // Nobody counts what is in no other place, so it is what the others leave. One that is in two of them makes it less.
        let (placed, placed_unread) = FOLDERS
            .iter()
            .filter_map(|(_, label, ..)| label.map(of))
            .chain(snoozed.iter().map(|(counts, _)| *counts))
            .fold((0, 0), |sum, one| (sum.0 + one.0, sum.1 + one.1));
        let all = self.client.profile().await?.messages.unwrap_or(0);
        let left = (
            all.saturating_sub(placed),
            of(SystemLabel::Unread).0.saturating_sub(placed_unread),
        );
        let mut folders = Vec::with_capacity(FOLDERS.len() + 1);
        for (_, label, role, name) in FOLDERS {
            let (total, unread) = label.map_or(left, of);
            let id = label.map_or(ALL_MAIL, SystemLabel::as_str);
            folders.push(RemoteFolder {
                server_id: id.parse().map_err(|_| ProviderError::Unsupported(NAME))?,
                parent: None,
                name: FolderName::new(name),
                role,
                unread: count(unread),
                total: count(total),
                hidden: false,
            });
        }
        if let Some(((total, unread), label)) = snoozed {
            let folder = snoozed_folder(&label).ok_or(ProviderError::Unsupported(NAME))?;
            folders.push(RemoteFolder {
                unread: count(unread),
                total: count(total),
                ..folder
            });
        }
        let link: DeltaLink = LIST
            .parse()
            .map_err(|_| ProviderError::UnusableCursor(NAME))?;
        Ok((DeltaCursor::Done(link), ListedLabels(folders)))
    }

    /// The user's labels.
    pub(crate) async fn categories(&self) -> Result<Vec<RemoteCategory>, ProviderError> {
        Ok(self.labels_now().await?.categories().to_vec())
    }
}

/// What a round changes in the folders that are `stored`.
pub(crate) fn folder_changes(
    listed: &ListedLabels,
    stored: &[Folder],
    roles: &mut Roles,
) -> FolderChanges {
    roles.ids = listed
        .0
        .iter()
        .map(|folder| (folder.server_id.clone(), folder.role))
        .collect();
    roles.asked = true;
    let gone = stored
        .iter()
        .filter(|folder| {
            !folder.server_id.is_provisional() && !roles.ids.contains_key(&folder.server_id)
        })
        .map(|folder| FolderChange::Remove(folder.server_id.clone()));
    FolderChanges {
        changes: gone
            .chain(listed.0.iter().cloned().map(FolderChange::Upsert))
            .collect(),
        left_out: false,
    }
}

#[cfg(test)]
mod unit {
    use super::*;

    #[test]
    fn a_folder_is_known_by_its_id() {
        for (place, label, role, _) in FOLDERS {
            let id: ServerId = label.map_or(ALL_MAIL, SystemLabel::as_str).parse().unwrap();
            assert_eq!(target(&id), Some(place.map_or(Target::AllMail, Target::In)));
            assert_eq!(label, place.and_then(label_of));
            // What is only there is shown there.
            assert_eq!(role, place.into_iter().collect::<Places>().folder());
        }
        for other in ["Label_1", "UNREAD", "STARRED", "CATEGORY_SOCIAL", "inbox"] {
            assert_eq!(target(&other.parse().unwrap()), None, "{other}");
        }
    }
}
