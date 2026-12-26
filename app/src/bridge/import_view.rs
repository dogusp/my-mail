//! Settings → Import and export, and the dialog in which mail from files is brought in (DESIGN §3.43): what is shown, worked out from
//! what the core says. Plain Rust, tested without Qt. The words are in `import_text.rs`.
//!
//! The core is asked for its rows from the start and for good: the status bar, a screen reader and the question before an account is
//! removed need them without the page.

use std::collections::HashMap;
use std::path::PathBuf;

use my_mail_core::{
    AccountId, AccountKind, Chosen, Command, Event, ExportId, FileChoice, FileText, FolderId,
    FolderRole, ImportCommand, ImportDialog, ImportEvent, ImportFolderRow, ImportId, ImportKind,
    ImportLabelRow, ImportLossKind, ImportLossRow, ImportPlace, ImportReason, ImportResult,
    ImportRow, ImportShelfRow, ImportState, ImportStays, ImportTarget, ImportTick, ImportTrouble,
    ImportUnsure, ImportWhere, MailEvent, ParentWindow, Permission, PermissionCommand,
    PermissionState, SafeFileName, SignInFailure, SignInState, TakesImports, TakesThings,
    Timestamp, TypedPassword,
};

use super::import_text as words;
use super::mail_data::{MailData, SERVER};
use super::reading_text::file_reason;
use super::reading_view::Notice;
use super::saving_view::{self, SavingView};
use super::when::Calendar;

/// Requests to the file chooser are numbered from here: the answers go to every object that asks for files.
const FIRST_REQUEST: u64 = 7 << 32;

/// So long what came in can be taken out again.
const KEPT: i64 = 30 * 24 * 60 * 60 * 1000;

/// What the buttons do.
pub(crate) mod act {
    pub(crate) const FILES: &str = "files";
    pub(crate) const FOLDER: &str = "folder";
    pub(crate) const CONTINUE: &str = "continue";
    pub(crate) const BACK: &str = "back";
    pub(crate) const START: &str = "start";
    pub(crate) const CLOSE: &str = "close";
    pub(crate) const OPEN_PAGE: &str = "open-page";
    pub(crate) const COPY: &str = "copy";
    pub(crate) const COPY_DETAILS: &str = "copy-details";
    pub(crate) const SAVE_LIST: &str = "save-list";
    pub(crate) const OPEN_FOLDER: &str = "open-folder";
    pub(crate) const REMOVE: &str = "remove";
    pub(crate) const PAUSE: &str = "pause";
    pub(crate) const GO_ON: &str = "go-on";
    pub(crate) const STOP: &str = "stop";
    pub(crate) const NEW_FOLDER: &str = "new-folder";
    pub(crate) const LOOK_AGAIN: &str = "look-again";
    pub(crate) const PASSWORD: &str = "password";
    pub(crate) const SIGN_IN: &str = "sign-in";
    pub(crate) const ALLOW: &str = "allow";
    pub(crate) const SHOW: &str = "show";
    pub(crate) const SHOW_CARD: &str = "show-card";
}

/// What is asked of the application.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(Command),
    Tell(Notice),
    Announce(String),
    Copy(String),
    Open(FolderId),
    OpenLink(&'static str),
    /// The account's own sign-in, in its card.
    SignIn(AccountId),
    /// The browser is asked for a permission: its card opens.
    Permission(AccountId, Permission),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Button {
    pub(crate) id: &'static str,
    pub(crate) text: String,
    pub(crate) primary: bool,
    /// Only words, without an outline.
    pub(crate) link: bool,
    pub(crate) enabled: bool,
}

pub(crate) fn button(id: &'static str, text: &str) -> Button {
    Button {
        id,
        text: text.to_owned(),
        primary: false,
        link: false,
        enabled: true,
    }
}

pub(crate) fn link(id: &'static str, text: &str) -> Button {
    Button {
        link: true,
        ..button(id, text)
    }
}

pub(crate) fn primary(id: &'static str, text: &str) -> Button {
    Button {
        primary: true,
        ..button(id, text)
    }
}

/// A box with a sign, a title in 600, words, and perhaps something to press.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Note {
    pub(crate) sign: &'static str,
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) act: Option<(&'static str, &'static str)>,
}

impl Note {
    /// One without a title and a button.
    fn new(sign: &'static str, text: String) -> Self {
        Self {
            sign,
            text,
            ..Self::default()
        }
    }
}

/// One row of any of the lists: the page's, the folders, the labels, what is missing.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Row {
    /// Stays the same while the row does.
    pub(crate) key: String,
    pub(crate) text: String,
    pub(crate) note: String,
    /// The glyph before it: what a folder of the file is, or how an import stands. "warning" where the user should look.
    pub(crate) sign: &'static str,
    /// It needs a decision, and stands in a box of its own.
    pub(crate) boxed: bool,
    /// Said by a screen reader in place of the two.
    pub(crate) spoken: String,
    /// 0 to 1; below 0 there is none.
    pub(crate) progress: f64,
    pub(crate) depth: i32,
    /// 0 off, 1 some, 2 on; the place of the meaning for a label.
    pub(crate) value: i32,
    pub(crate) heading: bool,
    /// What a label means now.
    pub(crate) current: &'static str,
    pub(crate) buttons: Vec<Button>,
    pub(crate) choices: Vec<String>,
}

/// Which list a model shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shown {
    Rows,
    Folders,
    Labels,
    Losses,
    /// The folders of an account, to be saved.
    Saved,
}

impl Shown {
    pub(crate) fn of(name: &str) -> Option<Self> {
        Some(match name {
            "rows" => Self::Rows,
            "folders" => Self::Folders,
            "labels" => Self::Labels,
            "losses" => Self::Losses,
            "saved" => Self::Saved,
            _ => return None,
        })
    }
}

/// The dialog, as QML draws it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Face {
    /// "looking", "password", "labels", "what", "where", "asking", "not-allowed", "result", "refused"; empty while there is no dialog.
    pub(crate) step: &'static str,
    pub(crate) title: String,
    pub(crate) text: String,
    pub(crate) sign: &'static str,
    /// What is waited for, and how far it is: 0 to 1, below 0 when nobody knows.
    pub(crate) busy: String,
    pub(crate) progress: f64,
    pub(crate) problem: &'static str,
    /// Everything stands still: it is just beginning.
    pub(crate) is_starting: bool,
    pub(crate) notes: Vec<Note>,
    pub(crate) lines: Vec<words::Line>,
    pub(crate) steps: Vec<words::Step>,
    pub(crate) message: String,
    pub(crate) details: String,
    pub(crate) buttons: Vec<Button>,
    /// "Back" stands over the title.
    pub(crate) can_go_back: bool,
    /// Where the mail, the events and the contacts go.
    pub(crate) places: Vec<words::Goes>,
    pub(crate) accounts: Vec<String>,
    pub(crate) account: i32,
    pub(crate) folders: Vec<String>,
    pub(crate) folder: i32,
    /// What removing leads to, while it is asked.
    pub(crate) question: String,
}

/// So many messages dropped on a folder come in without the dialog.
const AT_ONCE: u64 = 100;

/// Files that were dropped on a folder. The drop answers "Where to?" for these files and for no others: they are known by what they are
/// called together, and any command that begins or opens something else ends it ([`FilesView::settled`]).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
enum AtOnce {
    #[default]
    No,
    /// Into this folder.
    Yes(FolderId, FileText),
    Started(FileText),
}

impl AtOnce {
    /// Whether `dialog` is about the files that were dropped.
    fn is_about(&self, dialog: &ImportDialog) -> bool {
        match self {
            Self::No => false,
            Self::Yes(_, name) | Self::Started(name) => name_of(dialog) == Some(name),
        }
    }
}

/// What files are called together, as the core does. Called otherwise there, they would be asked about.
fn called(paths: &[PathBuf]) -> FileText {
    FileText::new(match paths {
        [one] => one
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
        many => format!("{} files", many.len()),
    })
}

/// The files, or the file, a step is about.
fn name_of(dialog: &ImportDialog) -> Option<&FileText> {
    match dialog {
        ImportDialog::Looking { name, .. }
        | ImportDialog::Password { name, .. }
        | ImportDialog::Labels { name, .. }
        | ImportDialog::What { name, .. }
        | ImportDialog::Refused { name, .. } => Some(name),
        ImportDialog::Where(step) => Some(&step.name),
        ImportDialog::Result(row) => Some(&row.name),
        _ => None,
    }
}

/// Whether a command leaves the dialog with what it is about. All others put something else in its place, or could.
const fn stays(command: &ImportCommand) -> bool {
    matches!(
        command,
        ImportCommand::Query
            | ImportCommand::Continue
            | ImportCommand::Start { .. }
            | ImportCommand::Losses { .. }
            | ImportCommand::SaveLosses { .. }
            | ImportCommand::Pause(_)
            | ImportCommand::GoOn(_)
            | ImportCommand::Stop(_)
            | ImportCommand::Remove(_)
            | ImportCommand::NewFolder(_)
    )
}

/// Whether mail from files can go into a folder of this role.
pub(crate) const fn may_take(role: FolderRole) -> bool {
    !matches!(role, FolderRole::Drafts)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choosing {
    Take,
    Again(ImportId),
    List(ImportId),
}

/// What is missing in the import whose result is shown.
#[derive(Debug, Default)]
struct Losses {
    import: Option<ImportId>,
    rows: Vec<ImportLossRow>,
    is_all: bool,
}

#[derive(Debug, Default)]
pub(crate) struct FilesView {
    data: MailData,
    /// Saving as files, on the same page.
    pub(crate) saving: SavingView,
    rows: Vec<ImportRow>,
    dialog: Option<ImportDialog>,
    losses: Losses,
    requests: u64,
    choosing: HashMap<u64, Choosing>,
    /// "Remove what came in?" is on screen, about this one.
    question: Option<ImportId>,
    /// The card about IMAP for an import that has begun.
    card: Option<ImportId>,
    at_once: AtOnce,
    /// The unfinished imports of accounts that just went, for the toast.
    gone: HashMap<AccountId, Vec<String>>,
    /// "Try again" was pressed on the card about IMAP.
    tried: bool,
    /// What the new folder would be called.
    new_name: String,
    /// Why the permission was not given.
    refused: Option<SignInFailure>,
    /// The import that goes on once this account has its permission.
    allowing: Option<(ImportId, AccountId, Option<Permission>)>,
}

const fn send(command: ImportCommand) -> Effect {
    Effect::Send(Command::Import(command))
}

impl FilesView {
    pub(crate) fn begin() -> [Effect; 2] {
        [send(ImportCommand::Query), SavingView::begin()]
    }

    // ----- What the core says -----

    pub(crate) fn apply(&mut self, event: &Event) -> Vec<Effect> {
        if self.data.apply(event) {
            return match event {
                Event::Mail(MailEvent::Folders(tree)) => self.folders_came(tree.account),
                _ => Vec::new(),
            };
        }
        match event {
            Event::Import(event) => self.import(event),
            Event::Export(event) => self.saving.apply(event, &self.data),
            Event::FileChosen { request, chosen } => match self.saving.chosen(*request, chosen) {
                Some(effects) => effects,
                None => self.chosen(*request, chosen),
            },
            Event::SignIn { state, .. } => {
                if matches!(self.dialog, Some(ImportDialog::Asking { .. })) {
                    self.refused = match state {
                        SignInState::Failed(failure) => Some(failure.clone()),
                        _ => None,
                    };
                }
                Vec::new()
            }
            Event::Permissions(told) => self.permitted(told.account, |permission| {
                told.state(permission) == PermissionState::Needed
            }),
            _ => Vec::new(),
        }
    }

    /// The folder an import made comes with a later list of folders than the import's end: which one it is, is asked then.
    fn folders_came(&self, account: AccountId) -> Vec<Effect> {
        let is_open = |row: &ImportRow| {
            row.account == account
                && row.state.is_ended()
                && row.messages > 0
                && row.folder.is_some()
                && row.folder_id.is_none()
        };
        let is_any = self.rows.iter().any(is_open);
        is_any
            .then(|| send(ImportCommand::Query))
            .into_iter()
            .collect()
    }

    /// What an account allows was told. An import that waits for a permission of it asks for the first that is missing, and goes on once
    /// that is given; it may have been given long ago, and then nobody is asked.
    fn permitted(
        &mut self,
        account: AccountId,
        is_needed: impl Fn(Permission) -> bool,
    ) -> Vec<Effect> {
        let Some((import, waits, asked)) = self.allowing else {
            return Vec::new();
        };
        if waits != account {
            return Vec::new();
        }
        let missing = match asked {
            Some(asked) => Some(asked).filter(|asked| is_needed(*asked)),
            None => self.needs(import).into_iter().find(|own| is_needed(*own)),
        };
        match (missing, asked) {
            (None, _) => {
                self.allowing = None;
                vec![send(ImportCommand::GoOn(import))]
            }
            // It is being asked for, or the user said no.
            (Some(_), Some(_)) => Vec::new(),
            (Some(permission), None) => {
                self.allowing = Some((import, account, Some(permission)));
                vec![Effect::Permission(account, permission)]
            }
        }
    }

    /// What an import needs the user's permission for, in the order it brings them in.
    fn needs(&self, import: ImportId) -> Vec<Permission> {
        let row = self.rows.iter().find(|row| row.import == import);
        let kinds = row.into_iter().flat_map(parts_of).map(|part| part.kind);
        kinds
            .map(|kind| match kind {
                ImportKind::Mail => Permission::OldMail,
                ImportKind::Calendar => Permission::Calendars,
                ImportKind::Contacts => Permission::Contacts,
            })
            .collect()
    }

    fn import(&mut self, event: &ImportEvent) -> Vec<Effect> {
        match event {
            ImportEvent::Dialog(dialog) => self.dialog_told(dialog.as_deref()),
            ImportEvent::Rows(rows) => {
                self.gone
                    .retain(|account, _| rows.iter().all(|row| row.account != *account));
                for row in rows {
                    let stood = self.rows.iter().find(|stood| stood.import == row.import);
                    if stood
                        .is_none_or(|stood| (stood.state, stood.reason) != (row.state, row.reason))
                    {
                        tracing::debug!(import = row.import.raw(), state = ?row.state, reason = ?row.reason, "an import stands");
                    }
                }
                for row in &self.rows {
                    let is_gone = rows.iter().all(|now| now.account != row.account);
                    if is_gone && !row.state.is_ended() {
                        self.gone
                            .entry(row.account)
                            .or_default()
                            .push(words::file(&row.name));
                    }
                }
                self.rows.clone_from(rows);
                let here = |import: ImportId| rows.iter().any(|row| row.import == import);
                self.question = self.question.filter(|import| here(*import));
                // It goes on, or was stopped: the card has nothing to say any more.
                self.card = (self.card).filter(|import| {
                    rows.iter().any(|row| {
                        row.import == *import && row.reason == Some(ImportReason::Blocked)
                    })
                });
                Vec::new()
            }
            ImportEvent::Quarter { import, quarter } => {
                let Some(row) = self.rows.iter().find(|row| row.import == *import) else {
                    return Vec::new();
                };
                let file = words::file(&row.name);
                let said = if *quarter >= 4 {
                    format!("{file} is in")
                } else {
                    format!("{}, {}%", self.title(row), u32::from(*quarter) * 25)
                };
                vec![Effect::Announce(said)]
            }
            ImportEvent::Losses {
                import,
                after,
                rows,
                is_all,
            } => {
                self.losses_told(*import, *after, rows, *is_all);
                Vec::new()
            }
            ImportEvent::ListSaved { result, .. } => vec![Effect::Tell(match result {
                Ok(()) => Notice {
                    text: "The list is saved.".to_owned(),
                    offer: None,
                    error: false,
                    undoable: false,
                },
                Err(problem) => Notice::error(format!(
                    "Couldn't save the list. {}",
                    file_reason(problem, SERVER)
                )),
            })],
            ImportEvent::Failed(_) => vec![Effect::Tell(Notice::error(
                "my-mail couldn't write to its data on this computer; the disk may be full."
                    .to_owned(),
            ))],
            _ => Vec::new(),
        }
    }

    fn dialog_told(&mut self, dialog: Option<&ImportDialog>) -> Vec<Effect> {
        // A notice about the asking stands until something else is done.
        if !matches!(
            dialog,
            Some(
                ImportDialog::Where(_)
                    | ImportDialog::Asking { .. }
                    | ImportDialog::NotAllowed { .. }
            )
        ) {
            self.refused = None;
            self.tried = false;
        }
        if dialog.is_some() {
            self.card = None;
        }
        match dialog {
            Some(ImportDialog::Where(step)) => {
                if step.place == ImportPlace::New {
                    self.new_name = words::shown(&step.folder);
                }
            }
            Some(ImportDialog::Asking { .. } | ImportDialog::NotAllowed { .. }) => {}
            _ => self.new_name.clear(),
        }
        self.dialog = dialog.cloned();
        let effects = self.go_at_once();
        if !effects.is_empty() {
            return effects;
        }
        let Some(ImportDialog::Result(row)) = dialog else {
            self.losses = Losses::default();
            self.question = None;
            return Vec::new();
        };
        if self.losses.import == Some(row.import) {
            return Vec::new();
        }
        self.losses = Losses {
            import: Some(row.import),
            ..Losses::default()
        };
        vec![send(ImportCommand::Losses {
            import: row.import,
            after: 0,
        })]
    }

    /// Files dropped on a folder go through the steps by themselves, as long as nothing has to be asked or told.
    fn go_at_once(&mut self) -> Vec<Effect> {
        let was = std::mem::take(&mut self.at_once);
        let is_about = self
            .dialog
            .as_ref()
            .is_some_and(|dialog| was.is_about(dialog));
        if !is_about {
            return Vec::new();
        }
        match &self.dialog {
            Some(ImportDialog::Looking { .. }) => self.at_once = was,
            Some(ImportDialog::What {
                messages,
                chosen,
                left_out,
                shelves,
                ..
            }) if (1..=AT_ONCE).contains(messages)
                && chosen == messages
                && left_out.is_empty()
                && shelves.is_empty() =>
            {
                self.at_once = was;
                return vec![send(ImportCommand::Continue)];
            }
            Some(ImportDialog::Where(step)) => {
                let target = step
                    .accounts
                    .iter()
                    .find(|target| Some(target.account) == step.account);
                match target.map(|target| &target.takes) {
                    _ if step.is_starting => self.at_once = was,
                    Some(TakesImports::Asking) => self.at_once = was,
                    Some(TakesImports::Yes {
                        asks_first: false,
                        can_take_out: true,
                        ..
                    }) if step.trouble.is_none() && step.days.is_none() && !step.is_outlook => {
                        // Told again with the button still there: it did not begin.
                        if let AtOnce::Yes(into, name) = was
                            && step.place == ImportPlace::Folder(into)
                        {
                            self.at_once = AtOnce::Started(name);
                            return vec![send(ImportCommand::Start {
                                window: ParentWindow::none(),
                            })];
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn losses_told(&mut self, import: ImportId, after: i64, rows: &[ImportLossRow], is_all: bool) {
        let last = self.losses.rows.last().map_or(0, |row| row.id);
        if self.losses.import == Some(import) && last == after {
            self.losses.rows.extend_from_slice(rows);
            self.losses.is_all = is_all;
        }
    }

    /// The list is seen to its end: the next of it.
    pub(crate) fn more_losses(&self) -> Vec<Effect> {
        if self.saved().is_some() {
            return self.saving.more_losses();
        }
        match (self.losses.import, self.losses.rows.last()) {
            (Some(import), Some(last)) if !self.losses.is_all => {
                vec![send(ImportCommand::Losses {
                    import,
                    after: last.id,
                })]
            }
            _ => Vec::new(),
        }
    }

    // ----- Choosing files -----

    fn choose(
        &mut self,
        choosing: Choosing,
        choice: FileChoice,
        window: ParentWindow,
    ) -> Vec<Effect> {
        // One chooser at a time.
        if !self.choosing.is_empty() {
            return Vec::new();
        }
        self.requests += 1;
        let request = FIRST_REQUEST + self.requests;
        self.choosing.insert(request, choosing);
        vec![Effect::Send(Command::ChooseFile {
            request,
            choice,
            window,
        })]
    }

    fn chosen(&mut self, request: u64, chosen: &Chosen) -> Vec<Effect> {
        let Some(choosing) = self.choosing.remove(&request) else {
            return Vec::new();
        };
        let paths: Vec<PathBuf> = match chosen {
            Chosen::Path(path) => vec![path.clone()],
            Chosen::Files(paths) => paths.clone(),
            Chosen::Cancelled => return Vec::new(),
            Chosen::Failed => {
                return vec![Effect::Tell(Notice::error(
                    "Couldn't open the file chooser.".to_owned(),
                ))];
            }
        };
        let effects = match choosing {
            Choosing::Take => vec![send(ImportCommand::Take { paths, into: None })],
            Choosing::Again(import) => vec![send(ImportCommand::ChooseAgain { import, paths })],
            Choosing::List(import) => paths
                .into_iter()
                .next()
                .map(|to| send(ImportCommand::SaveLosses { import, to }))
                .into_iter()
                .collect(),
        };
        self.settled(effects)
    }

    /// Before anything is sent: what was dropped gives way to whatever begins or opens now, and where that was to go is no answer for it.
    fn settled(&mut self, effects: Vec<Effect>) -> Vec<Effect> {
        let gives_way = effects
            .iter()
            .any(|effect| matches!(effect, Effect::Send(Command::Import(own)) if !stays(own)));
        if gives_way {
            self.at_once = AtOnce::No;
        }
        effects
    }

    /// The folder of an account that files can be dropped on, by its number.
    pub(crate) fn takes(&self, folder: FolderId) -> Option<&str> {
        let (_, row) = self.data.folder(folder)?;
        may_take(row.role).then(|| row.name.as_str())
    }

    /// Files were dropped on a folder. A few messages come in at once; the dialog only opens when there is more to it.
    pub(crate) fn drop_on(&mut self, paths: Vec<PathBuf>, into: FolderId) -> Vec<Effect> {
        if paths.is_empty() || self.takes(into).is_none() {
            return Vec::new();
        }
        self.at_once = AtOnce::Yes(into, called(&paths));
        vec![send(ImportCommand::Take {
            paths,
            into: Some(into),
        })]
    }

    /// The export whose end is in the dialog.
    fn saved(&self) -> Option<ExportId> {
        let is_free = self.dialog.is_none() && self.card.is_none();
        self.saving.shown().filter(|_| is_free)
    }

    // ----- What the user does -----

    /// A button of the page's boxes or of the dialog.
    pub(crate) fn act(&mut self, id: &str, window: ParentWindow) -> Vec<Effect> {
        let effects = self.acted(id, window);
        self.settled(effects)
    }

    fn acted(&mut self, id: &str, window: ParentWindow) -> Vec<Effect> {
        match id {
            act::FILES => return self.choose(Choosing::Take, FileChoice::OldMail, window),
            act::FOLDER => return self.choose(Choosing::Take, FileChoice::OldMailFolder, window),
            act::OPEN_PAGE => return vec![Effect::OpenLink(words::IMAP_PAGE)],
            act::COPY_DETAILS => return vec![Effect::Copy(self.details())],
            act::COPY => {
                return self
                    .carded()
                    .map(|account| Effect::Copy(words::to_it(self.address(account))))
                    .into_iter()
                    .collect();
            }
            _ => {}
        }
        if let Some(export) = self.saved() {
            return match id {
                act::CLOSE => self.saving.act(id, window),
                id => self.saving.act_on(export, id, window),
            };
        }
        if let Some(import) = self.card {
            self.card = None;
            return match id {
                act::START => vec![send(ImportCommand::GoOn(import))],
                _ => Vec::new(),
            };
        }
        let shown = match &self.dialog {
            Some(ImportDialog::Result(row)) => Some(row.import),
            _ => None,
        };
        match (id, shown) {
            (act::CONTINUE, _) => vec![send(ImportCommand::Continue)],
            (act::BACK, _) => {
                self.refused = None;
                vec![send(ImportCommand::Back)]
            }
            (act::START, _) => {
                self.refused = None;
                self.tried |= matches!(self.dialog, Some(ImportDialog::NotAllowed { .. }));
                vec![send(ImportCommand::Start { window })]
            }
            (act::CLOSE, _) if self.dialog.is_some() => vec![send(ImportCommand::Dismiss)],
            (act::REMOVE, Some(import)) => {
                self.question = Some(import);
                Vec::new()
            }
            (act::OPEN_FOLDER, Some(import)) => {
                let mut effects = self.row_act(import, act::OPEN_FOLDER, window);
                if !effects.is_empty() {
                    effects.insert(0, send(ImportCommand::Dismiss));
                }
                effects
            }
            (act::SAVE_LIST, Some(import)) => {
                let name = (self.rows.iter().find(|row| row.import == import))
                    .map(|row| words::file(&row.name))
                    .unwrap_or_default();
                let stem = name
                    .rsplit_once('.')
                    .map_or(name.as_str(), |(stem, _)| stem);
                let name =
                    SafeFileName::with_extension(&format!("What is missing from {stem}"), "txt");
                self.choose(Choosing::List(import), FileChoice::SaveAs(name), window)
            }
            _ => Vec::new(),
        }
    }

    /// A button of a row of "Now and before".
    pub(crate) fn act_on(&mut self, key: &str, id: &str, window: ParentWindow) -> Vec<Effect> {
        if let Some(export) = saving_view::export_of(key) {
            return self.saving.act_on(export, id, window);
        }
        match self
            .rows
            .iter()
            .find(|row| row.import.raw().to_string() == key)
        {
            Some(row) => {
                let effects = self.row_act(row.import, id, window);
                self.settled(effects)
            }
            None => Vec::new(),
        }
    }

    fn row_act(&mut self, import: ImportId, id: &str, window: ParentWindow) -> Vec<Effect> {
        let Some(row) = self.rows.iter().find(|row| row.import == import) else {
            return Vec::new();
        };
        let account = row.account;
        let command = match id {
            act::PAUSE => ImportCommand::Pause(import),
            act::GO_ON => ImportCommand::GoOn(import),
            act::STOP => ImportCommand::Stop(import),
            act::NEW_FOLDER => ImportCommand::NewFolder(import),
            act::LOOK_AGAIN => ImportCommand::LookAgain(import),
            act::PASSWORD => ImportCommand::AskPassword(import),
            act::SHOW => ImportCommand::ShowResult(import),
            act::OPEN_FOLDER => {
                return self.folder_of(row).map(Effect::Open).into_iter().collect();
            }
            act::SIGN_IN => return vec![Effect::SignIn(account)],
            act::ALLOW => {
                self.allowing = Some((import, account, None));
                let show = PermissionCommand::Show { account };
                return vec![Effect::Send(Command::Permission(show))];
            }
            act::SHOW_CARD => {
                self.card = Some(import);
                return Vec::new();
            }
            act::FILES => return self.choose(Choosing::Again(import), FileChoice::OldMail, window),
            act::FOLDER => {
                return self.choose(Choosing::Again(import), FileChoice::OldMailFolder, window);
            }
            _ => return Vec::new(),
        };
        vec![send(command)]
    }

    pub(crate) fn unlock(&self, password: String) -> Vec<Effect> {
        if password.is_empty() || !matches!(self.dialog, Some(ImportDialog::Password { .. })) {
            return Vec::new();
        }
        vec![send(ImportCommand::Unlock(TypedPassword::new(password)))]
    }

    /// The check of a folder was pressed: all of it, or nothing when all of it was wanted. The calendars and address books come after the
    /// folders.
    pub(crate) fn want(&self, row: usize) -> Vec<Effect> {
        let Some(ImportDialog::What {
            folders, shelves, ..
        }) = &self.dialog
        else {
            return Vec::new();
        };
        let command = match (folders.get(row), row.checked_sub(folders.len())) {
            (Some(folder), _) => ImportCommand::Want {
                folder: folder.folder,
                is_wanted: folder.tick != ImportTick::On,
            },
            (None, Some(row)) if row < shelves.len() => ImportCommand::WantShelf {
                shelf: shelves[row].shelf,
                is_wanted: !shelves[row].is_wanted,
            },
            _ => return Vec::new(),
        };
        vec![send(command)]
    }

    pub(crate) fn mean(&self, row: usize, choice: usize) -> Vec<Effect> {
        let Some(ImportDialog::Labels { rows, .. }) = &self.dialog else {
            return Vec::new();
        };
        let (Some(label), Some(means)) = (rows.get(row), words::MEANINGS.get(choice)) else {
            return Vec::new();
        };
        if label.means == *means {
            return Vec::new();
        }
        vec![
            send(ImportCommand::SetLabel {
                index: row,
                means: *means,
            }),
            Effect::Announce(format!(
                "{}. {}",
                words::means(*means),
                words::means_does(*means)
            )),
        ]
    }

    fn step_where(&self) -> Option<&ImportWhere> {
        match &self.dialog {
            Some(ImportDialog::Where(step)) => Some(step),
            _ => None,
        }
    }

    pub(crate) fn select_account(&mut self, index: usize) -> Vec<Effect> {
        let account = self
            .step_where()
            .and_then(|step| Some(step.accounts.get(index)?.account));
        self.refused = None;
        (account
            .map(|account| send(ImportCommand::Account(account)))
            .into_iter())
        .collect()
    }

    /// The first is the new folder; the others are the account's.
    pub(crate) fn select_folder(&self, index: usize) -> Vec<Effect> {
        let Some(step) = self.step_where() else {
            return Vec::new();
        };
        let place = match index.checked_sub(1) {
            None => ImportPlace::New,
            Some(index) => match self.places(step.account).get(index) {
                Some((id, _)) => ImportPlace::Folder(*id),
                None => return Vec::new(),
            },
        };
        vec![send(ImportCommand::Place(place))]
    }

    /// The question before what came in is taken out was answered.
    pub(crate) fn answered(&mut self, remove: bool) -> Vec<Effect> {
        match self.question.take() {
            // The row says how far it is.
            Some(import) if remove => vec![
                send(ImportCommand::Remove(import)),
                send(ImportCommand::Dismiss),
            ],
            _ => Vec::new(),
        }
    }

    // ----- What others ask -----

    /// "Bringing in mail · 38%", while something is brought in.
    pub(crate) fn status(&self) -> String {
        let running: Vec<&ImportRow> = (self.rows.iter())
            .filter(|row| matches!(row.state, ImportState::Running | ImportState::Checking))
            .collect();
        let sum = |of: fn(&ImportRow) -> u64| running.iter().map(|row| of(row)).sum::<u64>();
        let (done, of) = (sum(dealt_with), sum(chosen));
        let has = |kind| {
            let mut parts = running.iter().flat_map(|row| parts_of(row));
            parts.any(|part| part.kind == kind)
        };
        let what = if has(ImportKind::Mail) {
            "mail"
        } else if has(ImportKind::Calendar) {
            "events"
        } else {
            "contacts"
        };
        (done.min(of) * 100)
            .checked_div(of)
            .map(|part| format!("Bringing in {what} · {part}%"))
            .unwrap_or_default()
    }

    /// The files that are being brought into an account.
    pub(crate) fn unfinished(&self, account: AccountId) -> Vec<String> {
        if let Some(names) = self.gone.get(&account) {
            return names.clone();
        }
        (self.rows.iter())
            .filter(|row| row.account == account && !row.state.is_ended())
            .map(|row| words::file(&row.name))
            .collect()
    }

    // ----- The page -----

    fn title(&self, row: &ImportRow) -> String {
        format!(
            "{} to {}",
            words::file(&row.name),
            self.data.name(row.account)
        )
    }

    /// The folder it went into, as long as the account has it. A result that is open is older than the rows, which learn of it later.
    fn folder_of(&self, row: &ImportRow) -> Option<FolderId> {
        let newest = self.rows.iter().find(|own| own.import == row.import);
        let folder = (newest.unwrap_or(row).folder_id).filter(|_| row.messages > 0)?;
        self.data.folder(folder).is_some().then_some(folder)
    }

    fn page_row(&self, row: &ImportRow, calendar: &Calendar) -> Row {
        let line = self.standing(row, calendar);
        let has_bar = !row.state.is_ended() || row.state == ImportState::Removing;
        let (done, of) = if row.state == ImportState::Removing {
            (
                sum(row, |result| result.removed),
                sum(row, |result| result.there),
            )
        } else {
            (dealt_with(row), chosen(row))
        };
        Row {
            key: row.import.raw().to_string(),
            boxed: line.title.is_some(),
            text: line.title.unwrap_or_else(|| self.title(row)),
            note: line.text,
            sign: line.sign,
            progress: if has_bar && of > 0 {
                part(done, of)
            } else {
                -1.0
            },
            buttons: line.buttons,
            ..Row::default()
        }
    }

    fn standing(&self, row: &ImportRow, calendar: &Calendar) -> Standing {
        let count = so_far(row);
        let stop = || link(act::STOP, "Stop here");
        let pause = || vec![button(act::PAUSE, "Pause")];
        let open = || (self.folder_of(row)).map(|_| link(act::OPEN_FOLDER, "Open the folder"));
        let is_in = |last| words::all_counted(&counts(row, words::is_in), last);
        match row.state {
            ImportState::Waiting => self.waiting(row, calendar),
            ImportState::Queued | ImportState::New => Standing::of(
                "clock",
                match &row.after {
                    Some(after) => format!("Comes after {}", words::file(after)),
                    None if row.reason == Some(ImportReason::Offline) => {
                        "Waiting for a connection".to_owned()
                    }
                    None => count,
                },
                vec![stop()],
            ),
            ImportState::Running => {
                let left = row.left.map(|left| format!(" · {}", words::left(left)));
                let text = format!("{count}{}", left.unwrap_or_default());
                Standing::of("retry", text, pause())
            }
            ImportState::Paused => Standing::of(
                "clock",
                format!("Paused · {count}"),
                vec![button(act::GO_ON, "Go on"), stop()],
            ),
            ImportState::Checking => Standing::of(
                "retry",
                format!(
                    "Everything is sent · counting at {} whether all of it arrived",
                    self.server(row.account)
                ),
                Vec::new(),
            ),
            ImportState::Stopping => {
                Standing::of("retry", format!("Stopping · {count}"), Vec::new())
            }
            ImportState::Stopped => {
                let (is, they) = if sum(row, words::is_in) == 1 {
                    ("is", "it stays")
                } else {
                    ("are", "they stay")
                };
                let mut buttons = vec![link(act::SHOW, "Details")];
                buttons.extend(open());
                let rest = words::not_in(&parts_of(row));
                let text = format!("Stopped. {} {is} in; {they}.{rest}", is_in(" and "));
                Standing::of("info", text, buttons)
            }
            ImportState::Removing => Standing::of(
                "delete",
                format!(
                    "Removing · {} of {}",
                    words::number(sum(row, |result| result.removed)),
                    words::number(sum(row, |result| result.there))
                ),
                Vec::new(),
            ),
            ImportState::Removed => {
                let stays = row.result.there > row.result.removed;
                let buttons = open().filter(|_| stays).into_iter().collect();
                let text = words::removed(&day_of(row, calendar), &parts_of(row));
                let is_not_deleted =
                    |part: &words::Part<'_>| part.stays == Some(ImportStays::NotDeleted);
                let sign = if parts_of(row).iter().any(is_not_deleted) {
                    "warning"
                } else {
                    "check"
                };
                Standing::of(sign, text, buttons)
            }
            ImportState::Done => {
                let missing = sum(row, |result| result.failed);
                let mut when = format!("{} · {}", day_of(row, calendar), is_in(", "));
                if missing > 0 {
                    when = format!("{when}, {} didn't come in", words::number(missing));
                }
                if let Some(unsure) = words::not_certain(&parts_of(row)) {
                    when = format!("{when} · {unsure}");
                }
                if missing + sum(row, |result| result.unsure) > 0 {
                    return Standing::of("warning", when, vec![link(act::SHOW, "Show")]);
                }
                let mut buttons = vec![link(act::SHOW, "Details")];
                buttons.extend(open());
                Standing::of("check", when, buttons)
            }
        }
    }

    fn waiting(&self, row: &ImportRow, calendar: &Calendar) -> Standing {
        let file = words::file(&row.name);
        let account = self.data.name(row.account);
        let server = self.server(row.account);
        let goes_on = |words| goes_on(words, row, calendar);
        let pause = vec![button(act::PAUSE, "Pause")];
        let stop = link(act::STOP, "Stop here");
        let go_on = || vec![button(act::GO_ON, "Go on"), stop.clone()];
        match row.reason {
            Some(ImportReason::Offline) => {
                Standing::of("offline", "Waiting for a connection".to_owned(), pause)
            }
            Some(ImportReason::Busy) => {
                Standing::of("clock", goes_on(format!("{server} is busy")), pause)
            }
            Some(ImportReason::Daily) => Standing::of(
                "clock",
                goes_on(format!("Today's 450 MB at {server} are used")),
                pause,
            ),
            Some(ImportReason::Disk) => Standing::of(
                "warning",
                "Less than 2 GB are free on this computer · goes on when there is room".to_owned(),
                pause,
            ),
            Some(ImportReason::FileInUse) => Standing::of(
                "clock",
                format!("{file} is open in another program."),
                pause,
            ),
            Some(ImportReason::SignIn) => Standing::of(
                "person",
                "Waits until you sign in again".to_owned(),
                vec![button(act::SIGN_IN, "Sign in")],
            ),
            Some(ImportReason::Permission) => Standing::of(
                "lock",
                format!("Waits for your permission: {server} asks for one more"),
                vec![button(act::ALLOW, "Allow…"), stop],
            ),
            Some(ImportReason::Blocked) => {
                blocked(self.kind(row.account) == Some(AccountKind::Personal), stop)
            }
            Some(ImportReason::ServerFull) => Standing::of(
                "warning",
                words::full(account, &parts_of(row)),
                go_on(),
            ),
            Some(ImportReason::FolderGone) => Standing::boxed(
                format!(
                    "The folder “{}” is gone",
                    words::shown(row.folder.as_deref().unwrap_or_default())
                ),
                words::folder_gone(&mail_of(row)),
                vec![button(act::NEW_FOLDER, "New folder for the rest"), stop],
            ),
            Some(ImportReason::FileChanged) => Standing::boxed(
                format!("{file} has changed"),
                "Another program wrote into it, so my-mail can't go on where it was. It can look through the file again; what is in already \
                 isn't brought in twice."
                    .to_owned(),
                vec![button(act::LOOK_AGAIN, "Look through it again"), stop],
            ),
            Some(ImportReason::FileMissing) => Standing::of(
                "warning",
                format!("{file} was moved or deleted. Choose it again to go on."),
                vec![
                    button(act::FILES, "Choose files…"),
                    button(act::FOLDER, "Choose a folder…"),
                    stop,
                ],
            ),
            Some(ImportReason::Password) => Standing::of(
                "lock",
                "Waits for the password of the file".to_owned(),
                vec![button(act::PASSWORD, "Enter password…")],
            ),
            Some(ImportReason::NoReader) => Standing::of(
                "warning",
                "Outlook files can't be read on this computer. .mbox and .eml files can."
                    .to_owned(),
                go_on(),
            ),
            Some(ImportReason::Refusing) => Standing::of(
                "warning",
                words::not_taken(server, &parts_of(row)),
                go_on(),
            ),
            Some(ImportReason::FileUnreadable) => Standing::of(
                "warning",
                format!(
                    "{file} can't be read right now. Is the drive it is on still connected?"
                ),
                go_on(),
            ),
            // A reason of a later version: how far it is, and what can be done.
            None => Standing::of("warning", so_far(row), go_on()),
        }
    }

    fn kind(&self, account: AccountId) -> Option<AccountKind> {
        self.data.account(account).map(|account| account.kind)
    }

    fn address(&self, account: AccountId) -> &str {
        self.data
            .account(account)
            .map_or("", |account| &account.address)
    }

    fn server(&self, account: AccountId) -> &'static str {
        server(&self.data, account)
    }

    // ----- The lists -----

    pub(crate) fn list(&self, shown: Shown, calendar: &Calendar) -> Vec<Row> {
        match shown {
            Shown::Rows => self.page_rows(calendar),
            Shown::Saved => self.saving.folder_rows(),
            Shown::Folders => match &self.dialog {
                Some(ImportDialog::What {
                    folders, shelves, ..
                }) => (folders.iter().map(|folder| self.folder_row(folder)))
                    .chain(shelves.iter().map(shelf_row))
                    .collect(),
                _ => Vec::new(),
            },
            Shown::Labels => match &self.dialog {
                Some(ImportDialog::Labels { rows, .. }) => {
                    let of = rows.len();
                    let row = |(at, row)| label_row(at, of, row);
                    rows.iter().enumerate().map(row).collect()
                }
                _ => Vec::new(),
            },
            Shown::Losses if self.saved().is_some() => self.saving.loss_rows(calendar),
            Shown::Losses => self.loss_rows(),
        }
    }

    /// What was brought in and what was saved, each with its newest first: together, those that go on stand above those that are over.
    fn page_rows(&self, calendar: &Calendar) -> Vec<Row> {
        let mut saved = self.saving.page_rows(&self.data, calendar).peekable();
        let is_later = |one: Option<Timestamp>, other: Option<Timestamp>| {
            let (Some(one), Some(other)) = (one, other) else {
                return one.is_none() && other.is_some();
            };
            one > other
        };
        let mut rows = Vec::new();
        for row in &self.rows {
            while let Some((_, saved)) = saved.next_if(|(ended, _)| is_later(*ended, row.ended)) {
                rows.push(saved);
            }
            rows.push(self.page_row(row, calendar));
        }
        rows.extend(saved.map(|(_, row)| row));
        rows
    }

    fn folder_row(&self, folder: &ImportFolderRow) -> Row {
        let name = words::shown(folder.name.as_str());
        let name = if name.is_empty() { self.source() } else { name };
        Row {
            key: folder.folder.to_string(),
            sign: words::sign(ImportKind::Mail),
            spoken: format!("{name}, {}", words::messages(folder.messages)),
            text: name,
            note: words::number(folder.messages),
            depth: i32::try_from(folder.depth).unwrap_or(0),
            value: match folder.tick {
                ImportTick::Off => 0,
                ImportTick::Part => 1,
                ImportTick::On => 2,
            },
            progress: -1.0,
            ..Row::default()
        }
    }

    /// What was missing, and under a heading of its own what was only noticed.
    fn loss_rows(&self) -> Vec<Row> {
        let row = |loss: &ImportLossRow| Row {
            key: loss.id.to_string(),
            text: loss.text_here(),
            progress: -1.0,
            ..Row::default()
        };
        let (missing, noticed): (Vec<_>, Vec<_>) =
            self.losses.rows.iter().partition(|loss| loss.is_loss);
        let heading = (!noticed.is_empty()).then(|| Row {
            key: "noticed".to_owned(),
            text: "Not missing, only noticed".to_owned(),
            heading: true,
            progress: -1.0,
            ..Row::default()
        });
        (missing.into_iter().map(row))
            .chain(heading)
            .chain(noticed.into_iter().map(row))
            .collect()
    }

    /// The folders of an account that mail can go into, with their names.
    fn places(&self, account: Option<AccountId>) -> Vec<(FolderId, String)> {
        let tree = account.and_then(|account| self.data.tree(account));
        let rows = tree.map_or(&[][..], |tree| &tree.rows);
        (rows.iter())
            .filter(|row| may_take(row.role))
            .map(|row| {
                (
                    row.id,
                    format!(
                        "{}{}",
                        "\u{2003}".repeat(row.depth),
                        words::shown(row.name.as_str())
                    ),
                )
            })
            .collect()
    }

    // ----- The dialog -----

    fn source(&self) -> String {
        let name = self.dialog.as_ref().and_then(name_of);
        name.map_or_else(String::new, words::file)
    }

    /// The account of the card about IMAP, if that is shown.
    fn carded(&self) -> Option<AccountId> {
        if let Some(import) = self.card {
            return self
                .rows
                .iter()
                .find(|row| row.import == import)
                .map(|row| row.account);
        }
        match &self.dialog {
            Some(ImportDialog::NotAllowed { account, .. }) => Some(*account),
            _ => None,
        }
    }

    fn details(&self) -> String {
        match &self.dialog {
            Some(ImportDialog::NotAllowed { details, .. }) => details.clone(),
            Some(ImportDialog::Refused { details, .. }) => details.clone().unwrap_or_default(),
            _ => String::new(),
        }
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let blank = Face {
            progress: -1.0,
            account: -1,
            details: self.details(),
            ..Face::default()
        };
        if let Some(row) = self
            .card
            .and_then(|import| self.rows.iter().find(|row| row.import == import))
        {
            return self.not_allowed(row.account, words::rest_waits(&mail_of(row)), false, blank);
        }
        if self.at_once != AtOnce::No {
            return blank;
        }
        if self.dialog.is_none() {
            return self
                .saving
                .result_face(&self.data, blank.clone())
                .unwrap_or(blank);
        }
        let name = self.source();
        match &self.dialog {
            Some(ImportDialog::Looking {
                is_again, done, of, ..
            }) => Face {
                step: "looking",
                title: name.clone(),
                busy: if *is_again {
                    "Looking through the file again…".to_owned()
                } else {
                    "Looking through the file…".to_owned()
                },
                progress: if *of > 0 { part(*done, *of) } else { -1.0 },
                buttons: vec![button(act::CLOSE, "Cancel")],
                ..blank
            },
            Some(ImportDialog::Password {
                was_wrong,
                is_checking,
                ..
            }) => password_face(&name, *was_wrong, *is_checking, blank),
            Some(ImportDialog::Labels { are_all, .. }) => labels_face(*are_all, blank),
            Some(what @ ImportDialog::What { .. }) => what_face(what, &name, calendar, blank),
            Some(ImportDialog::Where(step)) => self.where_face(step, blank),
            Some(ImportDialog::Asking { .. }) => Face {
                step: "asking",
                title: "Where to?".to_owned(),
                ..blank
            },
            Some(ImportDialog::NotAllowed { account, .. }) => {
                self.not_allowed(*account, words::NOTHING_YET.to_owned(), true, blank)
            }
            Some(ImportDialog::Result(row)) => self.result_face(row, calendar, blank),
            Some(ImportDialog::Refused { why, .. }) => {
                let (sign, text, has_folder) = words::refused(*why, &name);
                let mut buttons = vec![button(act::CLOSE, "Close")];
                if has_folder {
                    buttons.insert(0, primary(act::FOLDER, "Choose a folder…"));
                }
                Face {
                    step: "refused",
                    title: name.clone(),
                    sign,
                    text,
                    buttons,
                    ..blank
                }
            }
            // None, or a step of a later version.
            _ => blank,
        }
    }

    /// The dialog for saving.
    pub(crate) fn saving_face(&self, calendar: &Calendar) -> saving_view::Face {
        self.saving.face(&self.data, calendar)
    }

    /// Whether it can begin, what stands in the way, and what is good to know before.
    fn before_it_begins(&self, step: &ImportWhere) -> (bool, &'static str, Vec<Note>) {
        let place = step.account.map(|account| self.data.name(account));
        let target = (step.accounts.iter()).find(|target| Some(target.account) == step.account);
        let server = step
            .account
            .map_or("the server", |account| self.server(account));
        let mut notes = Vec::new();
        let mut can_start = false;
        if step.is_outlook {
            notes.push(Note {
                sign: "warning",
                title: "Close Outlook first".to_owned(),
                text: words::OUTLOOK_NOTE.to_owned(),
                act: None,
            });
        }
        let mut problem = "";
        // Without mail nobody asks whether the account takes any.
        let takes = target.map(|target| &target.takes);
        if step.messages == 0 {
            // One that has a place for none of it would bring in nothing.
            can_start = target
                .is_some_and(|target| things_of(target).any(|(_, takes)| takes != TakesThings::No));
        }
        match takes.filter(|_| step.messages > 0) {
            Some(TakesImports::Yes {
                room,
                a_day,
                can_take_out,
                ..
            }) => {
                can_start = true;
                match (step.days, a_day) {
                    (Some(days), Some(a_day)) => {
                        let [title, text] = words::days(days, step.bytes, server, *a_day);
                        notes.push(Note {
                            sign: "clock",
                            title,
                            text,
                            act: Some((act::BACK, "Choose fewer folders")),
                        });
                    }
                    _ => notes.push(Note::new("info", words::going(step.bytes, server, *room))),
                }
                if !can_take_out {
                    let is_new = step.place == ImportPlace::New;
                    let text = words::no_way_back(place.unwrap_or_default(), is_new);
                    notes.push(Note::new("info", text));
                }
            }
            Some(TakesImports::Blocked(_)) => {
                problem = if step.account.and_then(|account| self.kind(account))
                    == Some(AccountKind::Personal)
                {
                    words::NOT_LET_IN
                } else {
                    "Your organisation doesn't allow bringing in old mail"
                };
            }
            Some(TakesImports::NotNow(why)) => notes.push(Note::new(
                "warning",
                words::not_now(*why, place.unwrap_or_default()),
            )),
            Some(TakesImports::Asking) | None => {}
        }
        // Whether the user has to allow something first is known in a moment.
        can_start &= !target
            .is_some_and(|target| things_of(target).any(|(_, takes)| takes == TakesThings::Asking));
        match target {
            Some(target) => notes.extend(no_places(target, place.unwrap_or_default())),
            None => notes.extend(no_account(step)),
        }
        notes.extend(
            target
                .and_then(|target| target.events)
                .and_then(nobody_told),
        );
        if let Some(trouble) = step.trouble {
            can_start &= matches!(trouble, ImportTrouble::AccountFull { .. });
            let text = words::trouble(trouble, &step.folder);
            if !text.is_empty() {
                notes.push(Note::new("warning", text));
            }
        }
        if let Some((title, text)) = self.refused.as_ref().and_then(not_given) {
            notes.insert(
                0,
                Note {
                    sign: "warning",
                    title: title.to_owned(),
                    text: text.to_owned(),
                    act: None,
                },
            );
        }
        (can_start, problem, notes)
    }

    fn where_face(&self, step: &ImportWhere, blank: Face) -> Face {
        let (can_start, problem, notes) = self.before_it_begins(step);
        let has_mail = step.messages > 0;
        let folders = self.places(step.account);
        let chosen = match step.place {
            ImportPlace::New => Some(0),
            ImportPlace::Folder(id) => folders
                .iter()
                .position(|(own, _)| *own == id)
                .map(|at| at + 1),
        };
        // While another is chosen the core doesn't tell the name of the new one: it is remembered.
        let new = if step.place == ImportPlace::New {
            words::shown(&step.folder)
        } else if self.new_name.is_empty() {
            "A new folder".to_owned()
        } else {
            self.new_name.clone()
        };
        let accounts = step
            .accounts
            .iter()
            .map(|target| self.data.name(target.account).to_owned());
        let at = step
            .accounts
            .iter()
            .position(|target| Some(target.account) == step.account);
        Face {
            step: "where",
            title: "Where to?".to_owned(),
            can_go_back: true,
            text: if has_mail && step.place == ImportPlace::New {
                words::NEW_FOLDER.to_owned()
            } else {
                String::new()
            },
            places: goes_into(step),
            message: if has_mail {
                format!("{} {}", words::AS_READ, words::AGAIN)
            } else {
                String::new()
            },
            problem,
            notes,
            is_starting: step.is_starting,
            accounts: accounts.collect(),
            account: index(at),
            folders: if has_mail {
                std::iter::once(new)
                    .chain(folders.into_iter().map(|(_, name)| name))
                    .collect()
            } else {
                Vec::new()
            },
            folder: index(chosen.filter(|_| has_mail)),
            buttons: vec![
                Button {
                    enabled: can_start && !step.is_starting,
                    ..primary(
                        act::START,
                        &if step.is_starting {
                            "Starting…".to_owned()
                        } else if step.events + step.contacts > 0 {
                            "Bring in".to_owned()
                        } else {
                            format!("Bring in {}", words::number(step.messages))
                        },
                    )
                },
                Button {
                    enabled: !step.is_starting,
                    ..button(act::CLOSE, "Cancel")
                },
            ],
            ..blank
        }
    }

    fn not_allowed(&self, account: AccountId, so_far: String, is_new: bool, blank: Face) -> Face {
        let is_personal = self.kind(account) == Some(AccountKind::Personal);
        let address = self.address(account);
        let lead = if is_personal {
            words::OUTLOOK_COM
        } else {
            words::COMPANY
        };
        let mut notes = Vec::new();
        if is_new && is_personal && self.tried {
            notes.push(Note {
                sign: "info",
                title: words::STILL_NOT.to_owned(),
                text: words::STILL_NOT_MORE.to_owned(),
                act: Some((act::BACK, "Choose another account")),
            });
        }
        let mut buttons = if is_personal {
            vec![primary(act::START, "Try again")]
        } else {
            vec![
                primary(act::COPY, "Copy message"),
                button(act::START, "Try again"),
            ]
        };
        buttons.push(button(act::CLOSE, "Cancel"));
        if is_new && !is_personal {
            buttons.push(button(act::BACK, "Choose another account"));
        }
        Face {
            step: "not-allowed",
            // Whether IMAP is off, or it is only not the time, Microsoft doesn't say.
            title: words::NOT_LET_IN.to_owned(),
            sign: "warning",
            text: format!("{} {lead}", words::USUALLY),
            busy: so_far,
            notes,
            steps: if is_personal {
                words::steps(address)
            } else {
                Vec::new()
            },
            message: if is_personal {
                String::new()
            } else {
                words::to_it(address)
            },
            buttons,
            ..blank
        }
    }

    fn result_face(&self, row: &ImportRow, calendar: &Calendar, blank: Face) -> Face {
        let account = self.data.name(row.account);
        let server = self.server(row.account);
        let file = words::file(&row.name);
        let title = if row.state == ImportState::Done {
            format!("{file} is in")
        } else {
            file.clone()
        };
        let mut notes = Vec::new();
        let ended = row
            .ended
            .map(|ended| Timestamp::from_unix_millis(ended.unix_millis() + KEPT));
        if let Some(until) = ended
            .filter(|_| row.can_remove)
            .and_then(|until| calendar.day_of(until))
        {
            let (_, month, date) = until.date();
            notes.push(Note {
                act: Some((act::REMOVE, "Remove them…")),
                ..Note::new("info", words::until(&calendar.day_of_the_year(month, date)))
            });
        }
        if self.kind(row.account) == Some(AccountKind::Personal) && row.state == ImportState::Done {
            notes.push(Note::new("info", words::SWITCH_OFF.to_owned()));
        }
        let mut buttons = Vec::new();
        if self.folder_of(row).is_some() {
            buttons.push(primary(act::OPEN_FOLDER, "Open the folder"));
        }
        if row.losses > 0 {
            buttons.push(button(act::SAVE_LIST, "Save the list…"));
        }
        buttons.push(link(act::CLOSE, "Close"));
        let question = match self.question {
            Some(import) if import == row.import => self.removal(row, &file, account),
            _ => String::new(),
        };
        Face {
            step: "result",
            title,
            lines: words::result(&parts_of(row), account, self.tally(), server),
            notes,
            buttons,
            question,
            ..blank
        }
    }

    fn removal(&self, row: &ImportRow, file: &str, account: &str) -> String {
        let bin = if self.server(row.account) == "Google" {
            // Google deletes nothing at once: it goes to its bin, by the name that has there.
            let rows = self
                .data
                .tree(row.account)
                .map_or(&[][..], |tree| &tree.rows);
            (rows.iter().find(|row| row.role == FolderRole::DeletedItems))
                .map(|row| words::shown(row.name.as_str()))
        } else {
            None
        };
        words::removal(&parts_of(row), file, account, bin.as_deref())
    }

    /// What the list says of how many; nothing before all of it is read, as the numbers would be wrong.
    fn tally(&self) -> words::Tally {
        if !self.losses.is_all {
            return words::Tally::default();
        }
        let sum = |kinds: &[ImportLossKind]| {
            let of = self
                .losses
                .rows
                .iter()
                .filter(|row| kinds.contains(&row.kind));
            of.map(|row| row.count.unwrap_or(1)).sum()
        };
        words::Tally {
            damaged: sum(&[ImportLossKind::Damaged, ImportLossKind::Stopped]),
            slow: sum(&[ImportLossKind::TooSlow]),
            labels: sum(&[ImportLossKind::Labels]),
            twice: sum(&[ImportLossKind::Twice]),
        }
    }
}

/// Whose server it is, as the sentences name it: "Microsoft", "Google", "the server".
pub(crate) fn server(data: &MailData, account: AccountId) -> &'static str {
    match data.account(account).map(|account| account.kind) {
        Some(AccountKind::Personal | AccountKind::WorkOrSchool) => "Microsoft",
        Some(AccountKind::Gmail | AccountKind::GoogleWorkspace) => "Google",
        Some(AccountKind::MailServer) | None => "the server",
    }
}

pub(crate) struct Standing {
    pub(crate) sign: &'static str,
    /// In place of the file and the account, where a decision is needed.
    title: Option<String>,
    pub(crate) text: String,
    pub(crate) buttons: Vec<Button>,
}

impl Standing {
    pub(crate) const fn of(sign: &'static str, text: String, buttons: Vec<Button>) -> Self {
        Self {
            sign,
            title: None,
            text,
            buttons,
        }
    }

    const fn boxed(title: String, text: String, buttons: Vec<Button>) -> Self {
        Self {
            sign: "warning",
            title: Some(title),
            text,
            buttons,
        }
    }
}

fn mail_of(row: &ImportRow) -> words::Part<'_> {
    words::Part {
        kind: ImportKind::Mail,
        chosen: row.messages,
        result: &row.result,
        place: row.folder.as_deref(),
        unsure: row.unsure,
        stays: None,
    }
}

/// The account doesn't let old mail in: the card says what can be done.
fn blocked(is_personal: bool, stop: Button) -> Standing {
    let (words, card) = if is_personal {
        (
            "Outlook.com no longer lets my-mail bring in mail",
            button(act::SHOW_CARD, "Show me how"),
        )
    } else {
        (
            "Your organisation doesn't allow bringing in old mail",
            link(act::SHOW_CARD, "Details"),
        )
    };
    Standing::of("warning", words.to_owned(), vec![card, stop])
}

/// "… · goes on at 14:20", when it is known.
fn goes_on(words: String, row: &ImportRow, calendar: &Calendar) -> String {
    match row.until.map(|until| calendar.ahead(until)) {
        Some((day, time)) if day == "today" => format!("{words} · goes on at {time}"),
        Some((day, time)) => format!("{words} · goes on {day} at {time}"),
        None => words,
    }
}

/// What an account says about the events and the contacts, as far as there are any.
fn things_of(target: &ImportTarget) -> impl Iterator<Item = (ImportKind, TakesThings)> {
    [
        (ImportKind::Calendar, target.events),
        (ImportKind::Contacts, target.contacts),
    ]
    .into_iter()
    .filter_map(|(kind, takes)| Some((kind, takes?)))
}

/// The account has no place for the events or the contacts, or could not be asked.
fn no_places(target: &ImportTarget, account: &str) -> Vec<Note> {
    let with = |own: TakesThings| -> Vec<ImportKind> {
        let kinds = things_of(target).filter(|(_, takes)| *takes == own);
        kinds.map(|(kind, _)| kind).collect()
    };
    let texts = [
        words::no_place(&with(TakesThings::No), account, true),
        words::no_place(&with(TakesThings::NotNow), account, false),
    ];
    let note = |text| Note::new("warning", text);
    texts.into_iter().flatten().map(note).collect()
}

/// Why no account is proposed, once all of them have answered. While one could not be asked nobody knows whether it can.
fn no_account(step: &ImportWhere) -> Option<Note> {
    let has_mail = step.messages > 0;
    let is_asking = |target: &ImportTarget| match target.takes {
        TakesImports::Asking if has_mail => true,
        _ => things_of(target).any(|(_, takes)| takes == TakesThings::Asking),
    };
    let could_not = |target: &ImportTarget| match target.takes {
        _ if !has_mail => things_of(target).any(|(_, takes)| takes == TakesThings::NotNow),
        TakesImports::NotNow(_) => true,
        _ => false,
    };
    let accounts = &step.accounts;
    if accounts.is_empty() || accounts.iter().any(is_asking) {
        return None;
    }
    let text = if accounts.iter().any(could_not) {
        words::NOT_ASKED
    } else {
        words::NO_ACCOUNT
    };
    Some(Note::new("warning", text.to_owned()))
}

/// Whether anybody gets an invitation, when events come in.
fn nobody_told(takes: TakesThings) -> Option<Note> {
    let text = match takes {
        TakesThings::Yes {
            without_guests: true,
            ..
        } => words::NOBODY_AT_MICROSOFT,
        TakesThings::Yes { .. } | TakesThings::AsksFirst | TakesThings::NotNow => words::NOBODY,
        TakesThings::Asking | TakesThings::No => return None,
    };
    Some(Note::new("info", text.to_owned()))
}

/// The mail, the events and the contacts of an import, as far as there are any; the mail when there is nothing.
fn parts_of(row: &ImportRow) -> Vec<words::Part<'_>> {
    let things = [
        (ImportKind::Calendar, &row.events),
        (ImportKind::Contacts, &row.contacts),
    ];
    let mut parts: Vec<_> = (things.into_iter())
        .filter_map(|(kind, things)| {
            let things = things.as_ref()?;
            Some(words::Part {
                kind,
                chosen: things.chosen,
                result: &things.result,
                place: Some(&things.name),
                unsure: ImportUnsure::default(),
                stays: things.stays,
            })
        })
        .collect();
    if row.messages > 0 || parts.is_empty() {
        parts.insert(0, mail_of(row));
    }
    parts
}

fn counts(row: &ImportRow, of: fn(&ImportResult) -> u64) -> Vec<words::Count> {
    let parts = parts_of(row);
    parts
        .iter()
        .map(|part| (part.kind, of(part.result)))
        .collect()
}

fn sum(row: &ImportRow, of: fn(&ImportResult) -> u64) -> u64 {
    parts_of(row).iter().map(|part| of(part.result)).sum()
}

/// How much of it has an outcome, whichever: how far it is, not how much is in.
fn dealt_with(row: &ImportRow) -> u64 {
    sum(row, words::dealt)
}

fn chosen(row: &ImportRow) -> u64 {
    parts_of(row).iter().map(|part| part.chosen).sum()
}

/// "18,320 of 48,210 messages": the mail, which takes longest. Without any, what comes in just now.
fn so_far(row: &ImportRow) -> String {
    let parts = parts_of(row);
    let unfinished = |part: &&words::Part<'_>| {
        part.kind == ImportKind::Mail || words::dealt(part.result) < part.chosen
    };
    (parts.iter().find(unfinished).or(parts.last()))
        .map(|part| {
            format!(
                "{} of {}",
                words::number(words::dealt(part.result)),
                words::counted((part.kind, part.chosen))
            )
        })
        .unwrap_or_default()
}

/// Where they go, as far as it can be said. Whether contacts get a group is only known once the account said so.
fn place_of(
    kind: ImportKind,
    takes: TakesThings,
    folder: Option<&str>,
    things: &str,
) -> Option<words::Goes> {
    match (kind, takes) {
        (_, TakesThings::No)
        | (ImportKind::Contacts, TakesThings::Asking | TakesThings::NotNow) => None,
        (
            ImportKind::Contacts,
            TakesThings::Yes {
                without_groups: true,
                ..
            },
        ) => Some(words::into_address_book()),
        // Only Microsoft asks first, and it has groups.
        _ => Some(words::goes_into(kind, folder, things)),
    }
}

/// Said only when more than mail comes in: "Where to?" names the folder already.
fn goes_into(step: &ImportWhere) -> Vec<words::Goes> {
    let target = (step.accounts.iter()).find(|target| Some(target.account) == step.account);
    let Some(target) = target else {
        return Vec::new();
    };
    let folder = (step.messages > 0).then_some(step.folder.as_str());
    let things: Vec<_> = [
        (ImportKind::Calendar, target.events),
        (ImportKind::Contacts, target.contacts),
    ]
    .into_iter()
    .filter_map(|(kind, takes)| place_of(kind, takes?, folder, &step.things))
    .collect();
    let mail = folder.filter(|_| !things.is_empty());
    (mail.map(|_| words::goes_into(ImportKind::Mail, folder, &step.things)))
        .into_iter()
        .chain(things)
        .collect()
}

/// `done` of `of`, 0 to 1, in thousandths: finer than a bar can show, and exact in every number.
pub(crate) fn part(done: u64, of: u64) -> f64 {
    let thousandths = u128::from(done.min(of)) * 1000 / u128::from(of.max(1));
    f64::from(u16::try_from(thousandths).unwrap_or(1000)) / 1000.0
}

pub(crate) fn index(at: Option<usize>) -> i32 {
    at.and_then(|at| i32::try_from(at).ok()).unwrap_or(-1)
}

/// "24 December".
fn day_of(row: &ImportRow, calendar: &Calendar) -> String {
    row.ended
        .map(|ended| calendar.since(ended))
        .unwrap_or_default()
}

fn shelf_row(shelf: &ImportShelfRow) -> Row {
    let name = words::shown(shelf.name.as_str());
    let name = if name.is_empty() {
        words::unnamed(shelf.kind).to_owned()
    } else {
        name
    };
    let count = words::counted((shelf.kind, shelf.count));
    Row {
        // Folders have numbers of their own.
        key: format!("shelf-{}", shelf.shelf),
        spoken: format!("{name}, {count}"),
        text: name,
        note: if shelf.kind == ImportKind::Calendar {
            count
        } else {
            words::number(shelf.count)
        },
        sign: words::sign(shelf.kind),
        value: if shelf.is_wanted { 2 } else { 0 },
        progress: -1.0,
        ..Row::default()
    }
}

fn label_row(at: usize, of: usize, row: &ImportLabelRow) -> Row {
    let name = words::shown(row.label.as_str());
    let guess = |means| Some(means) == row.guess;
    let meaning = words::means(row.means);
    let by = if guess(row.means) {
        ", my-mail's guess"
    } else {
        ""
    };
    let choices = words::MEANINGS.iter().map(|one| {
        let end = if guess(*one) {
            " (my-mail's guess)"
        } else {
            ""
        };
        format!("{}{end}", words::means(*one))
    });
    Row {
        key: at.to_string(),
        spoken: format!(
            "{name}, {}. {meaning}{by}. {} {} of {of}.",
            words::label_note(row.count, row.guess.is_some()),
            words::means_does(row.means),
            at + 1,
        ),
        text: name,
        note: words::label_note(row.count, row.guess.is_some()),
        value: index(words::MEANINGS.iter().position(|one| *one == row.means)),
        choices: choices.collect(),
        current: meaning,
        progress: -1.0,
        ..Row::default()
    }
}

fn password_face(name: &str, was_wrong: bool, is_checking: bool, blank: Face) -> Face {
    Face {
        step: "password",
        title: format!("{name} has a password"),
        text: words::PASSWORD_LEAD.to_owned(),
        problem: if was_wrong && !is_checking {
            "That isn't the password of this file."
        } else {
            ""
        },
        notes: vec![Note::new("info", words::PASSWORD_NOTE.to_owned())],
        buttons: vec![
            Button {
                enabled: !is_checking,
                ..primary(act::CONTINUE, "Continue")
            },
            button(act::CLOSE, "Cancel"),
        ],
        ..blank
    }
}

fn labels_face(are_all: bool, blank: Face) -> Face {
    Face {
        step: "labels",
        title: "What do these labels mean?".to_owned(),
        text: words::LABELS_LEAD.to_owned(),
        notes: vec![Note::new("warning", words::LABELS_NOTE.to_owned())],
        message: if are_all {
            String::new()
        } else {
            words::MORE_LABELS.to_owned()
        },
        buttons: vec![
            primary(act::CONTINUE, "Continue"),
            button(act::CLOSE, "Cancel"),
        ],
        ..blank
    }
}

fn what_face(what: &ImportDialog, name: &str, calendar: &Calendar, blank: Face) -> Face {
    let ImportDialog::What {
        messages,
        bytes,
        first,
        last,
        chosen,
        shelves,
        left_out,
        has_labels,
        has_more_labels,
        ..
    } = what
    else {
        return blank;
    };
    let mut notes = Vec::new();
    let has_things = (shelves.iter()).any(|shelf| shelf.is_wanted && shelf.count > 0);
    let under = [words::left_out(left_out), words::COMPARE];
    let mut buttons = vec![
        Button {
            enabled: *chosen > 0 || has_things,
            ..primary(act::CONTINUE, "Continue")
        },
        button(act::CLOSE, "Cancel"),
    ];
    if *has_labels {
        buttons.push(button(act::BACK, "Labels…"));
    }
    if *has_more_labels && !has_labels {
        notes.push(Note::new("info", words::MORE_LABELS.to_owned()));
    }
    Face {
        step: "what",
        title: format!("What is in {name}"),
        text: if *messages > 0 {
            words::what(calendar, *messages, *bytes, *first, *last)
        } else {
            String::new()
        },
        message: (under.into_iter().filter(|words| !words.is_empty()))
            .collect::<Vec<_>>()
            .join("\n"),
        notes,
        buttons,
        ..blank
    }
}

/// Why the permission was not given, in the words of the sign-in's card (DESIGN §3.3).
fn not_given(failure: &SignInFailure) -> Option<(&'static str, &'static str)> {
    Some(match failure {
        SignInFailure::Cancelled => return None,
        SignInFailure::Offline { .. } => {
            ("You're offline", "Connect to the internet, then try again.")
        }
        SignInFailure::WrongAccount { .. } => {
            ("That was a different account", "Nothing was changed.")
        }
        SignInFailure::Blocked { .. } => (
            "Your organisation's rules don't allow signing in from here",
            "This is a rule set by your IT team (for example, sign-in only from managed devices or certain networks). Ask them.",
        ),
        SignInFailure::AdminApprovalNeeded { .. } => (
            "Your organisation needs to approve my-mail first",
            "Only an administrator can allow a new app for this work account. Nothing is wrong with your account.",
        ),
        _ => (
            "Couldn't sign in",
            "Microsoft's sign-in service didn't answer as expected. Trying again usually helps.",
        ),
    })
}

#[cfg(test)]
#[path = "import_view_tests.rs"]
pub(crate) mod tests;
