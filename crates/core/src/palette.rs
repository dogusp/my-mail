//! The command palette: what can be run, gone to or moved to, found and ranked as the user types, with
//! what cannot run now and why (`docs/ARCHITECTURE.md` §9.6, `docs/DESIGN.md` §3.4). The folder picker
//! finds its folders with the same rules.
//!
//! Plain Rust without a task: a search over a few hundred names takes well under a millisecond.

use std::cmp::Reverse;
use std::ops::Range;

use my_mail_model::{AccountId, CategoryName, FolderId, FolderRole, LabelId, ListScope};

use crate::commands::{self, COMMANDS, CommandId, On, Situation, Unavailable, availability, label};
use crate::label_tree::nest;
use crate::mail::{AccountFolders, Category};
use crate::settings::ThemePreference;

/// A setting, or a page of them, that can be gone to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingPlace {
    /// The interface's id for it.
    pub id: String,
    /// Its name as listed ("Settings: Accounts").
    pub name: String,
    /// Where it is ("Settings", "Appearance").
    pub place: String,
    /// Other words that find it.
    pub words: Vec<String>,
}

/// A folder that can be gone to or moved to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderPlace {
    /// The folder.
    pub id: FolderId,
    /// Its account.
    pub account: AccountId,
    /// Its name.
    pub name: String,
    /// Its role.
    pub role: FolderRole,
    /// The folder it is in, or its account.
    pub inside: String,
    /// How many folders it is under.
    pub depth: usize,
    /// Whether it is Deleted Items or inside it.
    pub in_trash: bool,
    /// All its messages.
    pub total: u32,
    /// Whether it is where snoozed messages wait: nothing is moved there by hand.
    pub snoozed: bool,
}

/// A label that can be gone to or put on messages in place of the Inbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelPlace {
    /// The label.
    pub id: LabelId,
    /// Its account.
    pub account: AccountId,
    /// Its whole name.
    pub name: CategoryName,
    /// Its name under the label it is nested in.
    pub nested: String,
    /// How many labels it is under.
    pub depth: usize,
}

/// Where one can go.
#[derive(Debug, Clone, Default)]
pub struct Places {
    accounts: Vec<(AccountId, String)>,
    folders: Vec<FolderPlace>,
    labels: Vec<LabelPlace>,
    /// The folders last moved to, the latest first.
    recent: Vec<FolderId>,
    settings: Vec<SettingPlace>,
}

impl Places {
    /// The places in `trees` (the folders told last), whose accounts are called as in `accounts`,
    /// and `settings`.
    #[must_use]
    pub fn new<'a>(
        accounts: Vec<(AccountId, String)>,
        trees: impl IntoIterator<Item = &'a AccountFolders>,
        settings: Vec<SettingPlace>,
    ) -> Self {
        let mut places = Self {
            accounts,
            settings,
            ..Self::default()
        };
        for tree in trees {
            let Some((_, account)) = places.accounts.iter().find(|(id, _)| *id == tree.account)
            else {
                continue;
            };
            // The folders the row is under, outermost first.
            let mut above: Vec<(&str, bool)> = Vec::new();
            for row in &tree.rows {
                above.truncate(row.depth);
                let in_trash = row.role == FolderRole::DeletedItems
                    || above.last().is_some_and(|(_, in_trash)| *in_trash);
                places.folders.push(FolderPlace {
                    id: row.id,
                    account: tree.account,
                    name: row.name.as_str().to_owned(),
                    role: row.role,
                    inside: above
                        .last()
                        .map_or(account.as_str(), |(name, _)| *name)
                        .to_owned(),
                    depth: row.depth,
                    in_trash,
                    total: row.total,
                    snoozed: tree.snoozed == Some(row.id),
                });
                above.push((row.name.as_str(), in_trash));
            }
            places.recent.extend(&tree.recent);
        }
        places
    }

    /// The same with the labels of `account`.
    #[must_use]
    pub fn with_labels(mut self, account: AccountId, labels: &[Category]) -> Self {
        let names: Vec<&str> = labels.iter().map(|label| label.name.as_str()).collect();
        self.labels.extend(nest(&names).into_iter().map(|row| {
            let label = &labels[row.index];
            LabelPlace {
                id: label.id,
                account,
                name: label.name.clone(),
                nested: row.name,
                depth: row.depth,
            }
        }));
        self
    }

    /// The label.
    #[must_use]
    pub fn label(&self, id: LabelId) -> Option<&LabelPlace> {
        self.labels.iter().find(|label| label.id == id)
    }

    /// The labels of the picker, after the folders of [`Self::pick`]: with nothing typed as a tree, otherwise the matches, the best first.
    #[must_use]
    pub fn pick_labels(
        &self,
        account: Option<AccountId>,
        without: Option<LabelId>,
        query: &str,
        limit: usize,
    ) -> Vec<LabelHit> {
        let query = Query::new(query);
        let mut found: Vec<(u32, LabelHit)> = self
            .labels
            .iter()
            .filter(|label| account.is_none_or(|account| label.account == account))
            .filter(|label| Some(label.id) != without)
            .filter_map(|label| {
                let (score, marks) = if query.is_empty() {
                    (0, Vec::new())
                } else {
                    let (score, marks, _) = query.find(label.name.as_str(), &[], "")?;
                    (score, marks)
                };
                let label = label.clone();
                Some((score, LabelHit { label, marks }))
            })
            .collect();
        found.sort_by_key(|(score, _)| Reverse(*score));
        found.into_iter().take(limit).map(|(_, hit)| hit).collect()
    }

    /// The folder.
    #[must_use]
    pub fn folder(&self, id: FolderId) -> Option<&FolderPlace> {
        self.folders.iter().find(|folder| folder.id == id)
    }

    /// The folders of the picker: of `account` (`None`: of all), without `without`. With nothing
    /// typed, the ones last moved to come first and then the tree; otherwise the matches, the
    /// best first. `to_open`: also the Snoozed folders, which can be looked at and nothing else.
    #[must_use]
    pub fn pick(
        &self,
        account: Option<AccountId>,
        without: Option<FolderId>,
        to_open: bool,
        query: &str,
        limit: usize,
    ) -> Vec<FolderHit> {
        let offered = |folder: &&FolderPlace| {
            account.is_none_or(|account| folder.account == account)
                && Some(folder.id) != without
                && (to_open || !folder.snoozed)
        };
        let query = Query::new(query);
        if query.is_empty() {
            let recent = self
                .recent
                .iter()
                .filter_map(|id| self.folder(*id))
                .filter(offered)
                .map(|folder| FolderHit::of(folder, Vec::new(), true));
            let tree = self
                .folders
                .iter()
                .filter(offered)
                .map(|folder| FolderHit::of(folder, Vec::new(), false));
            return recent.chain(tree).take(limit).collect();
        }
        let mut found: Vec<(u32, FolderHit)> = self
            .folders
            .iter()
            .filter(offered)
            .filter_map(|folder| {
                let (score, marks, _) = query.find(&folder.name, folder_words(folder.role), "")?;
                Some((score, FolderHit::of(folder, marks, false)))
            })
            .collect();
        found.sort_by_key(|(score, _)| Reverse(*score));
        found.into_iter().take(limit).map(|(_, hit)| hit).collect()
    }
}

/// A label in the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelHit {
    /// The label.
    pub label: LabelPlace,
    /// The byte ranges of its whole name that matched.
    pub marks: Vec<Range<usize>>,
}

/// A folder in the picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderHit {
    /// The folder.
    pub folder: FolderId,
    /// Its account.
    pub account: AccountId,
    /// Its name.
    pub name: String,
    /// The byte ranges of the name that matched.
    pub marks: Vec<Range<usize>>,
    /// Its role.
    pub role: FolderRole,
    /// The folder it is in, or its account.
    pub inside: String,
    /// How many folders it is under.
    pub depth: usize,
    /// Whether it is listed for having been used last.
    pub recent: bool,
}

impl FolderHit {
    fn of(folder: &FolderPlace, marks: Vec<Range<usize>>, recent: bool) -> Self {
        Self {
            folder: folder.id,
            account: folder.account,
            name: folder.name.clone(),
            marks,
            role: folder.role,
            inside: folder.inside.clone(),
            depth: folder.depth,
            recent,
        }
    }
}

/// Other words for the mailbox's own folders.
fn folder_words(role: FolderRole) -> &'static [&'static str] {
    match role {
        FolderRole::DeletedItems => &["trash", "bin"],
        FolderRole::JunkEmail => &["spam"],
        FolderRole::SentItems => &["outgoing"],
        FolderRole::Archive => &["done"],
        _ => &[],
    }
}

/// What a line of the palette does.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Target {
    /// Runs a command.
    Command(CommandId),
    /// Opens a folder.
    GoToFolder(FolderId),
    /// Moves the selection there.
    MoveToFolder(FolderId),
    /// Opens a label's list.
    GoToLabel(LabelId),
    /// Gives the selection this label in place of the Inbox.
    MoveToLabel(LabelId),
    /// Empties a folder that is not open: Deleted Items or Junk Email.
    EmptyFolder(FolderId),
    /// Opens an account's Inbox.
    GoToAccount(AccountId),
    /// Opens the settings there.
    Setting(String),
    /// Searches the mail for what was typed: offered when nothing matches.
    SearchMail,
}

/// What is so now, beside the commands that change it: "now: System" for the three themes.
#[must_use]
pub fn now(target: &Target, theme: ThemePreference) -> Option<&'static str> {
    let Target::Command(CommandId::SystemTheme | CommandId::LightTheme | CommandId::DarkTheme) =
        target
    else {
        return None;
    };
    Some(match theme {
        ThemePreference::System => "now: System",
        ThemePreference::Light => "now: Light",
        ThemePreference::Dark => "now: Dark",
    })
}

/// A line of the palette.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// What it does.
    pub target: Target,
    /// The heading over it, when it is the first of a group.
    pub heading: Option<String>,
    /// Its name.
    pub name: String,
    /// The byte ranges of the name that matched.
    pub marks: Vec<Range<usize>>,
    /// The other word that matched ("also: trash"), when the name did not.
    pub also: Option<String>,
    /// Where it is, or what it is about.
    pub place: String,
    /// Its keys, or none.
    pub keys: &'static str,
    /// Its icon.
    pub icon: &'static str,
    /// Why it cannot run now.
    pub unavailable: Option<Unavailable>,
}

/// What was used last, the latest first, in this run.
#[derive(Debug, Clone, Default)]
pub struct Recents(Vec<Target>);

impl Recents {
    /// How many are shown.
    const SHOWN: usize = 3;
    /// How many are kept: some cannot be used where the user is.
    const KEPT: usize = 12;

    /// `target` was used.
    pub fn used(&mut self, target: Target) {
        if target == Target::SearchMail {
            return;
        }
        self.0.retain(|known| *known != target);
        self.0.insert(0, target);
        self.0.truncate(Self::KEPT);
    }

    fn rank(&self, target: &Target) -> Option<usize> {
        self.0.iter().position(|known| known == target)
    }
}

/// The palette, while it is open.
#[derive(Debug, Clone)]
pub struct Palette {
    situation: Situation,
    places: Places,
    recents: Recents,
    offered: Vec<CommandId>,
    /// It is open in the window of a single message.
    in_message_window: bool,
}

impl Palette {
    /// A palette for `situation`. `offered` are the commands the interface has.
    #[must_use]
    pub fn new(
        situation: Situation,
        places: Places,
        recents: Recents,
        offered: Vec<CommandId>,
    ) -> Self {
        Self {
            situation,
            places,
            recents,
            offered,
            in_message_window: false,
        }
    }

    /// The same in the window of a single message: what is done with that message and where it can
    /// be moved, not the places and settings of the main window.
    #[must_use]
    pub fn in_message_window(mut self) -> Self {
        self.offered.retain(|id| commands::in_message_window(*id));
        // The folder open in the main window.
        self.situation.folder = None;
        self.in_message_window = true;
        self
    }

    /// What the chip before the field says: how many messages are selected, when several are.
    #[must_use]
    pub fn chip(&self) -> String {
        match commands::selected(&self.situation.selection) {
            0 | 1 => String::new(),
            messages => format!("{messages} messages"),
        }
    }

    /// The lines for `query`, the best first and what cannot run last, at most `limit` of them.
    #[must_use]
    pub fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let asked = Query::new(query);
        let mut hits = if asked.is_empty() {
            self.start()
        } else {
            self.matches(&asked)
        };
        hits.truncate(limit);
        if hits.is_empty() && !asked.is_empty() && self.offered.contains(&CommandId::Search) {
            hits.push(Hit {
                target: Target::SearchMail,
                heading: None,
                name: format!("Search mail for “{}”", query.trim()),
                marks: Vec::new(),
                also: None,
                place: String::new(),
                keys: commands::command(CommandId::Search).shown_keys(),
                icon: "search",
                unavailable: None,
            });
        }
        hits
    }

    /// Nothing typed yet: what was used last, then what the situation is for.
    fn start(&self) -> Vec<Hit> {
        use CommandId as C;
        let messages = commands::selected(&self.situation.selection);
        let mut recent: Vec<Hit> = self
            .recents
            .0
            .iter()
            .filter_map(|target| self.hit(target))
            .filter(|hit| hit.unavailable.is_none())
            .take(Recents::SHOWN)
            .collect();
        if let Some(first) = recent.first_mut() {
            first.heading = Some("Recent".to_owned());
        }
        let (heading, wanted): (String, &[CommandId]) = match messages {
            0 => match &self.situation.folder {
                Some(folder) => (
                    format!("For {}", folder.name.as_str()),
                    &[
                        C::MarkAllRead,
                        C::NewFolderInside,
                        C::RenameFolder,
                        C::EmptyFolder,
                    ],
                ),
                None => (
                    "Commands".to_owned(),
                    &[C::NewMail, C::Search, C::SyncNow, C::OpenSettings],
                ),
            },
            1 => ("For this message".to_owned(), Self::FOR_MESSAGES),
            messages => (format!("For {messages} messages"), Self::FOR_MESSAGES),
        };
        let mut own: Vec<Hit> = wanted
            .iter()
            .filter(|id| self.offered.contains(id))
            .filter_map(|id| self.hit(&Target::Command(*id)))
            .filter(|hit| {
                hit.unavailable.is_none() && recent.iter().all(|known| known.target != hit.target)
            })
            .map(|mut hit| {
                // The heading says it.
                hit.place = String::new();
                hit
            })
            .collect();
        if let Some(first) = own.first_mut() {
            first.heading = Some(heading);
        }
        recent.extend(own);
        recent
    }

    const FOR_MESSAGES: &'static [CommandId] = &[
        CommandId::Archive,
        CommandId::Delete,
        CommandId::Move,
        CommandId::Snooze,
        CommandId::ToggleFlag,
        CommandId::MarkRead,
        CommandId::MarkUnread,
        CommandId::Categories,
    ];

    /// The line of one target; `None` when there is no such thing (any more).
    fn hit(&self, target: &Target) -> Option<Hit> {
        self.candidates()
            .into_iter()
            .find(|candidate| candidate.target == *target)
            .map(|candidate| candidate.hit(Vec::new(), None))
    }

    fn matches(&self, query: &Query) -> Vec<Hit> {
        let mut found: Vec<(bool, u32, u8, Hit)> = self
            .candidates()
            .into_iter()
            .filter_map(|candidate| {
                let words: Vec<&str> = candidate.words.iter().map(String::as_str).collect();
                let (mut score, marks, also) =
                    query.find(&candidate.name, &words, &candidate.place)?;
                if let Some(rank) = self.recents.rank(&candidate.target) {
                    score += 12_u32.saturating_sub(u32::try_from(rank).unwrap_or(u32::MAX));
                }
                let kind = candidate.kind;
                let hit = candidate.hit(marks, also);
                Some((hit.unavailable.is_some(), score, kind, hit))
            })
            .collect();
        // Stable: what is alike stays in the order of the lists.
        found.sort_by_key(|(unavailable, score, kind, _)| (*unavailable, Reverse(*score), *kind));
        found.into_iter().map(|(.., hit)| hit).collect()
    }

    /// Everything there is.
    fn candidates(&self) -> Vec<Candidate> {
        let now = &self.situation;
        let about = match commands::selected(&now.selection) {
            0 => String::new(),
            1 => "This message".to_owned(),
            messages => format!("{messages} messages"),
        };
        let mut all: Vec<Candidate> = COMMANDS
            .iter()
            // It is open.
            .filter(|command| command.id != CommandId::CommandPalette)
            .filter(|command| self.offered.contains(&command.id))
            // Outside a label's own list there is nothing it could be about.
            .filter(|command| command.id != CommandId::RemoveLabel || now.in_label)
            .map(|command| Candidate {
                target: Target::Command(command.id),
                name: label(command.id, now),
                words: command.words.iter().map(|&word| word.to_owned()).collect(),
                place: match command.on {
                    On::Messages => about.clone(),
                    On::Folder => now
                        .folder
                        .as_ref()
                        .map(|folder| folder.name.as_str().to_owned())
                        .unwrap_or_default(),
                    On::Window => String::new(),
                },
                keys: command.shown_keys(),
                icon: command.icon,
                unavailable: availability(command.id, now).err(),
                kind: 0,
            })
            .collect();
        if self.in_message_window {
            for folder in &self.places.folders {
                self.folder(folder, &mut all);
            }
            self.labels(&mut all);
            return all;
        }
        all.extend(self.places.settings.iter().map(|setting| Candidate {
            target: Target::Setting(setting.id.clone()),
            name: setting.name.clone(),
            words: setting.words.clone(),
            place: setting.place.clone(),
            keys: "",
            icon: "settings",
            unavailable: None,
            kind: 1,
        }));
        for folder in &self.places.folders {
            self.folder(folder, &mut all);
        }
        self.labels(&mut all);
        all.extend(self.places.accounts.iter().map(|(id, name)| Candidate {
            target: Target::GoToAccount(*id),
            name: format!("Go to {name}"),
            words: Vec::new(),
            place: "Account".to_owned(),
            keys: "",
            icon: "person",
            unavailable: None,
            kind: 4,
        }));
        all
    }

    fn labels(&self, all: &mut Vec<Candidate>) {
        let now = &self.situation;
        for label in &self.places.labels {
            let account = self.places.accounts.iter();
            let account = account
                .clone()
                .find(|(id, _)| *id == label.account)
                .map_or("", |(_, name)| name.as_str());
            let candidate = |target, name, place, icon, kind| Candidate {
                target,
                name,
                words: Vec::new(),
                place,
                keys: "",
                icon,
                unavailable: None,
                kind,
            };
            if now.selection.messages > 0 && now.selection.account == Some(label.account) {
                all.push(candidate(
                    Target::MoveToLabel(label.id),
                    format!("Move to {}", label.name),
                    account.to_owned(),
                    "move",
                    2,
                ));
            }
            if now.list != Some(ListScope::Label(label.id)) && !self.in_message_window {
                all.push(candidate(
                    Target::GoToLabel(label.id),
                    format!("Go to {}", label.name),
                    format!("Label in {account}"),
                    "tag",
                    3,
                ));
            }
        }
    }

    fn folder(&self, folder: &FolderPlace, all: &mut Vec<Candidate>) {
        let now = &self.situation;
        let words: Vec<String> = folder_words(folder.role)
            .iter()
            .map(|&word| word.to_owned())
            .collect();
        // Into where they are, or into another account, nothing can be moved.
        let takes = now.selection.messages > 0
            && now.selection.account == Some(folder.account)
            && now.selection.folder != Some(folder.id)
            && !folder.snoozed;
        if takes {
            all.push(Candidate {
                target: Target::MoveToFolder(folder.id),
                name: format!("Move to {}", folder.name),
                words: words.clone(),
                place: if folder.depth > 0 {
                    format!("in {}", folder.inside)
                } else {
                    folder.inside.clone()
                },
                keys: "",
                icon: "move",
                unavailable: None,
                kind: 2,
            });
        }
        let open = now.folder.as_ref().is_some_and(|open| open.id == folder.id);
        if !open && !self.in_message_window {
            all.push(Candidate {
                target: Target::GoToFolder(folder.id),
                name: format!("Go to {}", folder.name),
                words: words.clone(),
                place: format!("Folder in {}", folder.inside),
                keys: "",
                icon: "folder",
                unavailable: None,
                kind: 3,
            });
        }
        let last_stop = matches!(
            folder.role,
            FolderRole::DeletedItems | FolderRole::JunkEmail
        );
        if last_stop && !open && folder.total > 0 && self.offered.contains(&CommandId::EmptyFolder)
        {
            all.push(Candidate {
                target: Target::EmptyFolder(folder.id),
                name: format!("Empty {}…", folder.name),
                words,
                place: folder.inside.clone(),
                keys: "",
                icon: "delete",
                unavailable: None,
                kind: 4,
            });
        }
    }
}

/// Something a query can find.
struct Candidate {
    target: Target,
    name: String,
    words: Vec<String>,
    place: String,
    keys: &'static str,
    icon: &'static str,
    unavailable: Option<Unavailable>,
    /// Which comes first of two that match alike.
    kind: u8,
}

impl Candidate {
    fn hit(self, marks: Vec<Range<usize>>, also: Option<String>) -> Hit {
        Hit {
            target: self.target,
            heading: None,
            name: self.name,
            marks,
            also,
            place: self.place,
            keys: self.keys,
            icon: self.icon,
            unavailable: self.unavailable,
        }
    }
}

/// How well a name fits what is typed, and where: the higher, the better. Everything fits nothing typed.
#[must_use]
pub fn find_in_name(typed: &str, name: &str) -> Option<(u32, Vec<Range<usize>>)> {
    let (score, marks, _) = Query::new(typed).find(name, &[], "")?;
    Some((score, marks))
}

/// What was typed, word by word, without case.
struct Query(Vec<Vec<char>>);

/// How well a word was found, for each way.
const WHOLE_START: u32 = 100;
const WORD_START: u32 = 80;
const OTHER_WORD: u32 = 60;
const INSIDE: u32 = 30;
const PLACE: u32 = 15;
/// More, when it is the whole word.
const WHOLE_WORD: u32 = 15;

/// The letter `c` as it is compared. One letter stays one letter, so positions hold.
fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

impl Query {
    fn new(text: &str) -> Self {
        Self(
            text.split_whitespace()
                .map(|word| word.chars().map(fold).collect())
                .collect(),
        )
    }

    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether every word typed is in the name, the other words or the place: how well, where in
    /// the name, and by which other word.
    fn find(
        &self,
        name: &str,
        words: &[&str],
        place: &str,
    ) -> Option<(u32, Vec<Range<usize>>, Option<String>)> {
        let mut total = 0;
        let mut marks: Vec<Range<usize>> = Vec::new();
        let mut also = None;
        for typed in &self.0 {
            if let Some((score, mark)) = best(name, typed) {
                total += score;
                marks.push(mark);
            } else if let Some((word, score)) = words.iter().find_map(|word| {
                let (score, _) = best(word, typed)?;
                // The middle of a word nobody sees is no reason to show it.
                (score > INSIDE).then_some((word, score))
            }) {
                total += OTHER_WORD + score / 10;
                also.get_or_insert_with(|| (*word).to_owned());
            } else if best(place, typed).is_some_and(|(score, _)| score > INSIDE) {
                total += PLACE;
            } else {
                return None;
            }
        }
        marks.sort_by_key(|mark| (mark.start, mark.end));
        marks.dedup_by(|next, kept| {
            let overlap = next.start < kept.end;
            if overlap {
                kept.end = kept.end.max(next.end);
            }
            overlap
        });
        let typed = u32::try_from(self.0.len()).unwrap_or(1).max(1);
        Some((total / typed, marks, also))
    }
}

/// The best place `typed` has in `text`.
fn best(text: &str, typed: &[char]) -> Option<(u32, Range<usize>)> {
    let letters: Vec<(usize, char)> = text.char_indices().map(|(at, c)| (at, fold(c))).collect();
    let mut found: Option<(u32, Range<usize>)> = None;
    for start in 0..letters.len() {
        let end = start + typed.len();
        if end > letters.len()
            || !letters[start..end]
                .iter()
                .zip(typed)
                .all(|((_, letter), typed)| letter == typed)
        {
            continue;
        }
        let begins = start == 0 || !letters[start - 1].1.is_alphanumeric();
        let ends = letters
            .get(end)
            .is_none_or(|(_, letter)| !letter.is_alphanumeric());
        let score = match (start, begins) {
            (0, _) => WHOLE_START,
            (_, true) => WORD_START,
            // Two letters are in the middle of nearly everything.
            _ if typed.len() < 3 => continue,
            _ => INSIDE,
        } + if begins && ends { WHOLE_WORD } else { 0 };
        if found.as_ref().is_none_or(|(known, _)| score > *known) {
            let until = letters.get(end).map_or(text.len(), |(at, _)| *at);
            found = Some((score, letters[start].0..until));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use my_mail_model::{DraftId, FolderName};
    use proptest::prelude::*;

    use super::*;
    use crate::commands::FolderFacts;
    use crate::mail::{FolderRow, SelectionFacts};

    fn id(raw: i64) -> FolderId {
        FolderId::from_raw(raw).unwrap()
    }

    fn account(n: u8) -> AccountId {
        format!("00000000-0000-4000-8000-0000000000{n:02x}")
            .parse()
            .unwrap()
    }

    fn row(raw: i64, name: &str, role: FolderRole, depth: usize) -> FolderRow {
        FolderRow {
            id: id(raw),
            name: FolderName::new(name),
            role,
            depth,
            has_children: false,
            collapsed: false,
            unread: 0,
            total: 3,
            loaded: true,
        }
    }

    fn tree(n: u8, rows: Vec<FolderRow>, recent: &[i64]) -> AccountFolders {
        AccountFolders {
            account: account(n),
            rows,
            collapsed: false,
            collapsed_unread: 0,
            snoozed: Some(id(9)),
            recent: recent.iter().map(|raw| id(*raw)).collect(),
            sorts_focused: true,
        }
    }

    fn places() -> Places {
        use FolderRole as R;
        let work = tree(
            1,
            vec![
                row(1, "Inbox", R::Inbox, 0),
                row(2, "Deleted Items", R::DeletedItems, 0),
                row(3, "Old", R::Regular, 1),
                row(4, "Accounting", R::Regular, 0),
                row(5, "Projects", R::Regular, 0),
                row(6, "Q4 reports", R::Regular, 1),
                row(9, "Snoozed", R::Regular, 0),
            ],
            &[5, 99, 6],
        );
        let personal = tree(
            2,
            vec![
                row(21, "Inbox", R::Inbox, 0),
                row(22, "Deleted Items", R::DeletedItems, 0),
            ],
            &[],
        );
        let unknown = tree(3, vec![row(31, "Projects", R::Regular, 0)], &[]);
        Places::new(
            vec![(account(1), "Work".into()), (account(2), "Personal".into())],
            [&work, &personal, &unknown],
            vec![SettingPlace {
                id: "accounts".into(),
                name: "Settings: Accounts".into(),
                place: "Settings".into(),
                words: vec!["sign out".into()],
            }],
        )
    }

    fn all() -> Vec<CommandId> {
        COMMANDS.iter().map(|command| command.id).collect()
    }

    fn selected(messages: u32) -> Situation {
        Situation {
            selection: SelectionFacts {
                messages,
                unread: messages,
                account: (messages > 0).then(|| account(1)),
                folder: (messages > 0).then(|| id(1)),
                ..SelectionFacts::default()
            },
            selected_in: (messages > 0).then_some(FolderRole::Inbox),
            folder: Some(FolderFacts {
                id: id(1),
                name: FolderName::new("Inbox"),
                role: FolderRole::Inbox,
                in_trash: false,
                favourite: false,
                unread: 5,
                total: 9,
            }),
            invitation: true,
            ..Situation::default()
        }
    }

    fn palette(messages: u32) -> Palette {
        Palette::new(selected(messages), places(), Recents::default(), all())
    }

    /// Marks as (start, end), as `assert_eq!` compares them.
    fn ends(marks: &[Range<usize>]) -> Vec<(usize, usize)> {
        marks.iter().map(|mark| (mark.start, mark.end)).collect()
    }

    fn names(hits: &[Hit]) -> Vec<&str> {
        hits.iter().map(|hit| hit.name.as_str()).collect()
    }

    fn at<'a>(hits: &'a [Hit], name: &str) -> &'a Hit {
        hits.iter()
            .find(|hit| hit.name == name)
            .unwrap_or_else(|| panic!("no {name} in {:?}", names(hits)))
    }

    #[test]
    fn typing_finds_commands_folders_settings_and_accounts() {
        let hits = palette(1).search("acc", 20);
        assert_eq!(hits[0].name, "Accept the invitation");
        assert_eq!(ends(&hits[0].marks), [(0, 3)]);
        assert_eq!(hits[0].place, "This message");
        let settings = at(&hits, "Settings: Accounts");
        assert_eq!(
            (ends(&settings.marks), settings.place.as_str()),
            (vec![(10, 13)], "Settings")
        );
        assert_eq!(at(&hits, "Go to Accounting").place, "Folder in Work");
        assert_eq!(at(&hits, "Move to Accounting").place, "Work");
        assert_eq!(ends(&at(&hits, "Add an account").marks), [(7, 10)]);
        // By its place alone, so it comes last.
        assert_eq!(hits.last().unwrap().name, "Go to Personal");
        assert_eq!(
            at(&palette(1).search("q4", 9), "Go to Q4 reports").place,
            "Folder in Projects"
        );
        assert_eq!(
            at(&palette(1).search("q4", 9), "Move to Q4 reports").place,
            "in Projects"
        );
    }

    #[test]
    fn another_word_finds_too_and_says_so() {
        let hits = palette(1).search("trash", 20);
        assert_eq!(hits[0].name, "Delete");
        assert_eq!(hits[0].also.as_deref(), Some("trash"));
        assert_eq!(ends(&hits[0].marks), [(0, 0); 0]);
        let folders: Vec<_> = hits
            .iter()
            .filter(|hit| hit.name == "Go to Deleted Items")
            .map(|hit| hit.place.as_str())
            .collect();
        assert_eq!(folders, ["Folder in Work", "Folder in Personal"]);
        assert_eq!(at(&hits, "Empty Deleted Items…").place, "Work");
        let dark = palette(0).search("dark", 9);
        assert_eq!(dark[0].name, "Use the dark theme");
        assert_eq!(
            at(&dark, "Use the light theme").also.as_deref(),
            Some("dark")
        );
    }

    #[test]
    fn what_cannot_run_is_last_with_its_reason() {
        let hits = palette(0).search("re", 30);
        let first = hits
            .iter()
            .position(|hit| hit.unavailable.is_some())
            .unwrap();
        assert!(first > 0);
        assert!(hits[first..].iter().all(|hit| hit.unavailable.is_some()));
        let why = |name| at(&hits, name).unavailable.as_ref().unwrap().to_string();
        assert_eq!(why("Reply"), "Select a message first");
        assert_eq!(why("Rename folder"), "Inbox keeps its name");
        assert_eq!(at(&hits, "Mark all as read").place, "Inbox");
        assert!(hits.iter().all(|hit| !hit.name.starts_with("Move to Q4")));
    }

    #[test]
    fn nothing_is_moved_where_it_cannot_go() {
        let mut now = selected(2);
        let moves = |now: &Situation| -> Vec<Target> {
            Palette::new(now.clone(), places(), Recents::default(), all())
                .search("move", 50)
                .into_iter()
                .map(|hit| hit.target)
                .filter(|target| matches!(target, Target::MoveToFolder(_)))
                .collect()
        };
        // Not into the Inbox they are in, the Snoozed folder, or the other account.
        assert_eq!(
            moves(&now),
            [2, 3, 4, 5, 6].map(|raw| Target::MoveToFolder(id(raw)))
        );
        now.selection.account = None;
        assert_eq!(moves(&now).len(), 0);
    }

    #[test]
    fn before_anything_is_typed_the_recent_ones_come_first() {
        let mut recents = Recents::default();
        for target in [
            Target::Command(CommandId::Unsnooze),
            Target::Command(CommandId::Archive),
            Target::GoToFolder(id(6)),
            Target::MoveToFolder(id(5)),
            Target::SearchMail,
            Target::GoToFolder(id(777)),
            Target::Command(CommandId::Archive),
        ] {
            recents.used(target);
        }
        let hits = Palette::new(selected(1), places(), recents.clone(), all()).search("  ", 20);
        assert_eq!(
            names(&hits)[..5],
            [
                "Archive",
                "Move to Projects",
                "Go to Q4 reports",
                "Delete",
                "Move to…"
            ]
        );
        assert_eq!(hits[0].heading.as_deref(), Some("Recent"));
        assert_eq!(hits[3].heading.as_deref(), Some("For this message"));
        assert_eq!(hits.iter().filter(|hit| hit.heading.is_some()).count(), 2);
        assert!(hits.iter().all(|hit| hit.unavailable.is_none()));

        let several = palette(12);
        assert_eq!(several.chip(), "12 messages");
        assert_eq!(
            several.search("", 9)[0].heading.as_deref(),
            Some("For 12 messages")
        );
        assert_eq!(palette(1).chip(), "");
        // A draft that only this computer has: what can be done to it, and no folder to move it to.
        let mut here = selected(0);
        here.selection.drafts_here = vec![DraftId::from_raw(4).unwrap()];
        let here = Palette::new(here, places(), Recents::default(), all());
        let hits = here.search("", 9);
        assert_eq!(names(&hits), ["Delete"]);
        assert_eq!(hits[0].heading.as_deref(), Some("For this message"));
        let hits = here.search("archive", 9);
        let archive = hits.iter().find(|hit| hit.name == "Archive");
        assert_eq!(
            archive.and_then(|hit| hit.unavailable.clone()),
            Some(Unavailable::OnlyHere)
        );
        assert!(
            here.search("move", 99)
                .iter()
                .all(|hit| !matches!(hit.target, Target::MoveToFolder(_)))
        );
        assert_eq!(
            palette(0).search("", 9)[0].heading.as_deref(),
            Some("For Inbox")
        );
        let nowhere = Palette::new(Situation::default(), Places::default(), recents, all());
        assert_eq!(names(&nowhere.search("", 1)), ["New mail"]);

        for n in 100..140 {
            let mut many = Recents::default();
            many.used(Target::GoToFolder(id(n)));
            assert_eq!(many.0.len(), 1);
        }
    }

    #[test]
    fn what_was_used_last_wins_among_equals() {
        let mut recents = Recents::default();
        recents.used(Target::GoToFolder(id(22)));
        let palette = Palette::new(selected(0), places(), recents, all());
        let hits = palette.search("deleted", 9);
        assert_eq!(hits[0].place, "Folder in Personal");
    }

    #[test]
    fn in_a_message_window_only_what_is_done_with_the_message() {
        let window = palette(1).in_message_window();
        let mut found = 0;
        for text in ["", "a", "e", "o", "go", "set", "work"] {
            for hit in window.search(text, usize::MAX) {
                found += 1;
                match hit.target {
                    Target::Command(id) => assert!(commands::in_message_window(id), "{id:?}"),
                    Target::MoveToFolder(_) => {}
                    other => panic!("{other:?} is the main window's"),
                }
            }
        }
        assert!(found > 0);
        assert_eq!(
            window.search("", 9)[0].heading.as_deref(),
            Some("For this message")
        );
        assert_eq!(window.search("xyz", 9), [], "nor is mail searched from it");
        // Its message is gone: the folder open in the main window is not what it is about.
        assert!(palette(0).in_message_window().search("", 9).iter().all(
            |hit| matches!(hit.target, Target::Command(id) if commands::in_message_window(id))
        ));
    }

    #[test]
    fn without_a_match_the_mail_can_be_searched() {
        let hits = palette(0).search(" xyz ", 9);
        assert_eq!(names(&hits), ["Search mail for “xyz”"]);
        assert_eq!(
            (hits[0].target.clone(), hits[0].keys),
            (
                Target::SearchMail,
                commands::command(CommandId::Search).shown_keys()
            )
        );
        let without = Palette::new(selected(0), places(), Recents::default(), Vec::new());
        assert_eq!(without.search("xyz", 9), []);
        assert!(
            names(&without.search("reply", 9))
                .iter()
                .all(|name| !name.contains("Reply"))
        );
    }

    #[test]
    fn the_folder_picker_lists_and_finds() {
        let places = places();
        let list = places.pick(Some(account(1)), Some(id(1)), false, "", 50);
        let shown: Vec<_> = list
            .iter()
            .map(|hit| (hit.name.as_str(), hit.depth, hit.recent))
            .collect();
        assert_eq!(
            shown,
            [
                ("Projects", 0, true),
                ("Q4 reports", 1, true),
                ("Deleted Items", 0, false),
                ("Old", 1, false),
                ("Accounting", 0, false),
                ("Projects", 0, false),
                ("Q4 reports", 1, false),
            ]
        );
        let found = places.pick(None, None, false, "rep", 50);
        assert_eq!(found.len(), 1);
        assert_eq!(
            (ends(&found[0].marks), found[0].inside.as_str()),
            (vec![(3, 6)], "Projects")
        );
        assert_eq!(places.pick(None, None, false, "trash", 50).len(), 2);
        assert_eq!(places.pick(None, None, false, "snoozed", 50), []);
        assert_eq!(places.pick(None, None, true, "snoozed", 50).len(), 1);
        assert_eq!(places.pick(Some(account(2)), None, false, "rep", 50), []);
        assert!(places.folder(id(3)).unwrap().in_trash);
    }

    fn label_id(raw: i64) -> LabelId {
        LabelId::from_raw(raw).unwrap()
    }

    /// Work has labels, one inside another; Personal has one.
    fn with_labels() -> Places {
        let label = |raw, name| Category {
            id: label_id(raw),
            name: CategoryName::new(name).unwrap(),
            colour: my_mail_model::CategoryColour::NONE,
            messages: 3,
            unread: 0,
            shown: true,
        };
        places()
            .with_labels(
                account(1),
                &[
                    label(1, "Travel/Norway"),
                    label(2, "Reports"),
                    label(3, "Travel"),
                ],
            )
            .with_labels(account(2), &[label(4, "Travel")])
    }

    #[test]
    fn the_picker_has_the_labels_as_a_tree_or_the_matches() {
        let places = with_labels();
        let picked = |account, without, query| -> Vec<(i64, String, usize)> {
            places
                .pick_labels(account, without, query, 9)
                .into_iter()
                .map(|hit| (hit.label.id.raw(), hit.label.nested, hit.label.depth))
                .collect()
        };
        let row = |id, name: &str, depth| (id, name.to_owned(), depth);
        assert_eq!(
            picked(Some(account(1)), None, ""),
            [
                row(2, "Reports", 0),
                row(3, "Travel", 0),
                row(1, "Norway", 1)
            ]
        );
        assert_eq!(
            picked(None, Some(label_id(3)), "tra").len(),
            2,
            "not the one that is open"
        );
        let found = places.pick_labels(None, None, "nor", 9);
        assert_eq!(ends(&found[0].marks), [(7, 10)], "in its whole name");
        assert_eq!(picked(None, None, "xyz"), []);
        assert_eq!(places.pick_labels(None, None, "", 2).len(), 2);
        assert_eq!(places.label(label_id(4)).unwrap().account, account(2));
        assert!(places.label(label_id(9)).is_none());
    }

    #[test]
    fn labels_are_gone_to_and_moved_to() {
        let search = |now: Situation, query: &str| {
            Palette::new(now, with_labels(), Recents::default(), all()).search(query, 30)
        };
        let hits = search(selected(1), "travel");
        let shown: Vec<(&Target, &str, &str)> = hits
            .iter()
            .map(|hit| (&hit.target, hit.name.as_str(), hit.place.as_str()))
            .collect();
        for one in [
            (
                Target::GoToLabel(label_id(3)),
                "Go to Travel",
                "Label in Work",
            ),
            (
                Target::GoToLabel(label_id(1)),
                "Go to Travel/Norway",
                "Label in Work",
            ),
            (
                Target::GoToLabel(label_id(4)),
                "Go to Travel",
                "Label in Personal",
            ),
            (Target::MoveToLabel(label_id(3)), "Move to Travel", "Work"),
        ] {
            assert!(shown.contains(&(&one.0, one.1, one.2)), "{one:?}");
        }
        // Not one of another account, nor anything without a selection, nor the one that is open.
        assert!(
            !shown
                .iter()
                .any(|one| *one.0 == Target::MoveToLabel(label_id(4)))
        );
        let mut open = selected(0);
        open.list = Some(ListScope::Label(label_id(3)));
        let hits = search(open.clone(), "travel");
        let moves = |hit: &Hit| matches!(hit.target, Target::MoveToLabel(_));
        assert!(!hits.iter().any(moves));
        assert!(
            !hits
                .iter()
                .any(|hit| hit.target == Target::GoToLabel(label_id(3)))
        );

        // What takes a label off is only there where one is open.
        let removes = |now: Situation| {
            search(now, "remove the label")
                .iter()
                .any(|hit| hit.target == Target::Command(CommandId::RemoveLabel))
        };
        assert!(!removes(selected(1)));
        let mut inside = selected(1);
        inside.in_label = true;
        assert!(removes(inside.clone()));
        let window =
            Palette::new(inside, with_labels(), Recents::default(), all()).in_message_window();
        let hits = window.search("travel", 30);
        assert!(hits.iter().any(moves));
        assert!(
            !hits
                .iter()
                .any(|hit| matches!(hit.target, Target::GoToLabel(_)))
        );
    }

    #[test]
    fn several_words_match_in_any_order() {
        let query = Query::new("items GO");
        let (_, marks, also) = query.find("Go to Deleted Items", &[], "").unwrap();
        assert_eq!((marks, also), (vec![0..2, 14..19], None));
        assert!(
            Query::new("go nothing")
                .find("Go to Deleted Items", &[], "")
                .is_none()
        );
        // Letters that overlap are marked once.
        let (_, marks, _) = Query::new("dele delet").find("Delete", &[], "").unwrap();
        assert_eq!(ends(&marks), [(0, 5)]);
        let (_, marks, _) = Query::new("ÜBER").find("Alles über", &[], "").unwrap();
        assert_eq!(ends(&marks), [(6, 11)]);
    }

    proptest! {
        /// Whatever is typed and however things are called: the marks are parts of the name.
        #[test]
        fn marks_are_always_in_the_name(name in "\\PC{0,24}", query in "\\PC{0,12}") {
            if let Some((_, marks, _)) = Query::new(&query).find(&name, &["trash"], &query) {
                let mut end = 0;
                for mark in marks {
                    prop_assert!(mark.start >= end && mark.end > mark.start);
                    prop_assert!(name.get(mark.clone()).is_some());
                    end = mark.end;
                }
            }
        }

        /// The start of a name always finds it.
        #[test]
        fn the_start_of_a_name_finds_it(name in "[a-zA-ZäöüßİıÇ]{1,12}", length in 1_usize..12) {
            let typed: String = name.chars().take(length).collect();
            prop_assert!(Query::new(&typed).find(&name, &[], "").is_some());
        }
    }

    #[test]
    fn a_name_is_found_with_its_place() {
        assert_eq!(find_in_name("", "Team"), Some((0, Vec::new())));
        let (_, marks) = find_in_name("te", "Work Team").unwrap();
        assert_eq!((marks.len(), marks[0].clone()), (1, 5..7));
        assert_eq!(find_in_name("x", "Team"), None);
        let score = |typed, name| find_in_name(typed, name).map(|(score, _)| score);
        assert!(score("te", "Team") > score("te", "Work Team"));
    }

    #[test]
    fn the_theme_commands_say_which_one_is_used() {
        let dark = Target::Command(CommandId::DarkTheme);
        assert_eq!(now(&dark, ThemePreference::System), Some("now: System"));
        assert_eq!(now(&dark, ThemePreference::Light), Some("now: Light"));
        assert_eq!(now(&dark, ThemePreference::Dark), Some("now: Dark"));
        let archive = Target::Command(CommandId::Archive);
        assert_eq!(now(&archive, ThemePreference::Dark), None);
    }
}
