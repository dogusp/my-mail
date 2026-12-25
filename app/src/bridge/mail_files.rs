//! `MailFiles`: the QML singleton behind Settings → Import and export and the dialog in which mail from files is brought in (DESIGN
//! §3.43), and `MailFilesList`, the model of each of its lists. What they show is worked out in `import_view.rs`.

use core::pin::Pin;
use std::cell::RefCell;
use std::path::PathBuf;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QStringList, QUrl, QVariant};
use my_mail_core::{AccountId, Event, FolderId, ImportKind, MailEvent, Timestamp};

use super::acting;
use super::desktop::ffi::copy_to_clipboard;
use super::desktop::parent_window;
use super::hub;
use super::import_text::{self as words, Goes, Line, Step};
use super::import_view::{Button, Effect, Face, FilesView, Note, Row, Shown};
use super::mail_saving::qobject::MailSaving;
use super::sign_in::send;
use super::values::{ToQt, list, list_model, object, show_face, text};
use super::when::Calendar;
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        /// Qt's base class of list models.
        type QAbstractListModel;

        include!("cxx-qt-lib/qhash.h");
        /// Role numbers to role names.
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qmodelindex.h");
        /// A position in a model.
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qvector.h");
        /// A list of role numbers.
        type QVector_i32 = cxx_qt_lib::QVector<i32>;
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, step, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, text, READ, NOTIFY)]
        #[qproperty(QString, sign, READ, NOTIFY)]
        #[qproperty(QString, busy, READ, NOTIFY)]
        #[qproperty(f64, progress, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        #[qproperty(bool, is_starting, READ, NOTIFY)]
        #[qproperty(QVariant, notes, READ, NOTIFY)]
        #[qproperty(QVariant, lines, READ, NOTIFY)]
        #[qproperty(QVariant, steps, READ, NOTIFY)]
        #[qproperty(QString, message, READ, NOTIFY)]
        #[qproperty(QString, details, READ, NOTIFY)]
        #[qproperty(QVariant, buttons, READ, NOTIFY)]
        #[qproperty(bool, can_go_back, READ, NOTIFY)]
        #[qproperty(QVariant, places, READ, NOTIFY)]
        #[qproperty(QStringList, accounts, READ, NOTIFY)]
        #[qproperty(i32, account, READ, NOTIFY)]
        #[qproperty(QStringList, folders, READ, NOTIFY)]
        #[qproperty(i32, folder, READ, NOTIFY)]
        #[qproperty(QString, question, READ, NOTIFY)]
        type MailFiles = super::MailFilesRust;

        /// Something a screen reader should say.
        #[qsignal]
        fn announcement(self: Pin<&mut MailFiles>, text: QString);

        /// The account has to sign in again, for an import that waits.
        #[qsignal]
        fn sign_in_requested(self: Pin<&mut MailFiles>, account_id: QString);

        /// The account has to allow old mail in the browser, for an import that waits.
        #[qsignal]
        fn permission_requested(self: Pin<&mut MailFiles>, account_id: QString, what: QString);

        /// The folder that is opened now is in the main window: what stands over it closes.
        #[qsignal]
        fn folder_opened(self: Pin<&mut MailFiles>);

        /// A button of the page or of the dialog, by its id.
        #[qinvokable]
        fn act(self: Pin<&mut MailFiles>, id: &QString);

        /// A button of a row of "Now and before".
        #[qinvokable]
        fn act_on(self: Pin<&mut MailFiles>, key: &QString, id: &QString);

        /// The dialog was closed with Esc or its Close button.
        #[qinvokable]
        fn close(self: Pin<&mut MailFiles>);

        /// The password of the file.
        #[qinvokable]
        fn unlock(self: Pin<&mut MailFiles>, password: &QString);

        /// The check of a folder, a calendar or an address book.
        #[qinvokable]
        fn want(self: Pin<&mut MailFiles>, row: i32);

        /// What a label means.
        #[qinvokable]
        fn mean(self: Pin<&mut MailFiles>, row: i32, choice: i32);

        #[qinvokable]
        fn select_account(self: Pin<&mut MailFiles>, index: i32);

        #[qinvokable]
        fn select_folder(self: Pin<&mut MailFiles>, index: i32);

        /// "Remove what came in?" was answered.
        #[qinvokable]
        fn answer(self: Pin<&mut MailFiles>, remove: bool);

        /// The end of the list of what is missing came in sight.
        #[qinvokable]
        fn more_losses(self: Pin<&mut MailFiles>);

        /// Whether a row of the folder pane takes these files.
        #[qinvokable]
        fn can_drop(self: &MailFiles, urls: &QStringList, row: i32) -> bool;

        /// "Bring 3 messages into Travel".
        #[qinvokable]
        fn drop_text(self: &MailFiles, urls: &QStringList, row: i32) -> QString;

        #[qinvokable]
        fn drop_on(self: Pin<&mut MailFiles>, urls: &QStringList, row: i32);

        /// Times are said anew: the page opened.
        #[qinvokable]
        fn refresh(self: Pin<&mut MailFiles>);
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qproperty(QString, show, READ, WRITE = put_show, NOTIFY)]
        #[qproperty(i32, count, READ, NOTIFY)]
        type MailFilesList = super::MailFilesListRust;

        /// Which list it is: "rows", "folders", "labels", "losses", or "saved" for the folders to be saved.
        fn put_show(self: Pin<&mut MailFilesList>, show: QString);

        /// The first row after `from` whose name begins with `text`, round the end; -1 for none.
        #[qinvokable]
        fn find(self: &MailFilesList, text: &QString, from: i32) -> i32;
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut MailFilesList>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut MailFilesList>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut MailFilesList>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut MailFilesList>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut MailFilesList>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &MailFilesList, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &MailFilesList, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &MailFilesList) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &MailFilesList, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for MailFiles {}
    impl cxx_qt::Initialize for MailFiles {}
    impl cxx_qt::Threading for MailFilesList {}
    impl cxx_qt::Initialize for MailFilesList {}
}

thread_local! {
    /// What the page, the dialog and their lists show. They all live on Qt's thread.
    static VIEW: RefCell<FilesView> = RefCell::new(FilesView::default());
}

pub(crate) fn with<R>(call: impl FnOnce(&mut FilesView) -> R) -> R {
    VIEW.with(|view| call(&mut view.borrow_mut()))
}

/// The files that are being brought into this account, for what is said when it is removed.
pub(crate) fn unfinished(account: AccountId) -> Vec<String> {
    with(|view| view.unfinished(account))
}

/// What of this account is being saved as files, for the same.
pub(crate) fn being_saved(account: AccountId) -> Vec<ImportKind> {
    with(|view| view.saving.unfinished(account))
}

fn button(button: &Button) -> QVariant {
    object([
        ("id", text(button.id)),
        ("text", text(&button.text)),
        ("primary", QVariant::from(&button.primary)),
        ("link", QVariant::from(&button.link)),
        ("enabled", QVariant::from(&button.enabled)),
    ])
}

fn note(note: &Note) -> QVariant {
    let (id, label) = note.act.unwrap_or_default();
    object([
        ("sign", text(note.sign)),
        ("title", text(&note.title)),
        ("text", text(&note.text)),
        ("act", text(id)),
        ("actText", text(label)),
    ])
}

fn line(line: &Line) -> QVariant {
    object([
        ("sign", text(line.sign)),
        ("text", text(&line.text)),
        ("more", text(&line.more)),
    ])
}

fn goes(goes: &Goes) -> QVariant {
    object([("sign", text(goes.sign)), ("text", text(&goes.text))])
}

fn step(step: &Step) -> QVariant {
    let whole: Vec<&str> = step.words.iter().map(|(word, _)| *word).collect();
    let part = |(word, is_strong): &(&str, bool)| {
        object([("text", text(word)), ("strong", QVariant::from(is_strong))])
    };
    object([
        ("text", text(&whole.join(" "))),
        ("words", list(step.words.iter().map(part))),
        ("more", text(&step.more)),
        ("opens", QVariant::from(&step.opens)),
    ])
}

macro_rules! lists {
    ($($kind:ty => $one:ident),+) => {$(
        impl ToQt for Vec<$kind> {
            type Qt = QVariant;

            fn to_qt(&self) -> QVariant {
                list(self.iter().map($one))
            }
        }
    )+};
}

/// The Rust side of `MailFiles`.
pub struct MailFilesRust {
    step: QString,
    title: QString,
    text: QString,
    sign: QString,
    busy: QString,
    progress: f64,
    problem: QString,
    is_starting: bool,
    notes: QVariant,
    lines: QVariant,
    steps: QVariant,
    message: QString,
    details: QString,
    buttons: QVariant,
    can_go_back: bool,
    places: QVariant,
    accounts: QStringList,
    account: i32,
    folders: QStringList,
    folder: i32,
    question: QString,
    face: Face,
}

impl Default for MailFilesRust {
    fn default() -> Self {
        // Empty, not undefined, before there is a dialog.
        let none = || list([]);
        Self {
            step: QString::default(),
            title: QString::default(),
            text: QString::default(),
            sign: QString::default(),
            busy: QString::default(),
            progress: -1.0,
            problem: QString::default(),
            is_starting: false,
            notes: none(),
            lines: none(),
            steps: none(),
            message: QString::default(),
            details: QString::default(),
            buttons: none(),
            can_go_back: false,
            places: none(),
            accounts: QStringList::default(),
            account: -1,
            folders: QStringList::default(),
            folder: -1,
            question: QString::default(),
            face: Face {
                progress: -1.0,
                account: -1,
                folder: -1,
                ..Face::default()
            },
        }
    }
}

impl cxx_qt::Initialize for qobject::MailFiles {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_mail_files(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!(
                "MailFiles created without an application context: no mail can be brought in"
            );
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            let is_ours = matches!(
                event,
                Event::Import(_)
                    | Event::Export(_)
                    | Event::Accounts(_)
                    | Event::FileChosen { .. }
                    | Event::SignIn { .. }
                    | Event::Permissions(_)
                    | Event::Mail(MailEvent::Folders(_))
            );
            if !is_ours {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |files| files.change(|view| view.apply(&event))) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        for effect in FilesView::begin() {
            if let Effect::Send(command) = effect {
                send(command);
            }
        }
    }
}

impl qobject::MailFiles {
    /// Changes the view, shows what it is now, and does what follows.
    pub(crate) fn change(
        mut self: Pin<&mut Self>,
        call: impl FnOnce(&mut FilesView) -> Vec<Effect>,
    ) {
        let effects = with(call);
        self.as_mut().refresh();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(command),
                Effect::Tell(notice) => hub::tell(notice),
                Effect::Announce(words) => self.as_mut().announcement(QString::from(&words)),
                Effect::Copy(words) => copy_to_clipboard(&QString::from(&words)),
                Effect::Open(folder) => {
                    hub::go_to_folder(folder);
                    self.as_mut().folder_opened();
                }
                Effect::OpenLink(url) => hub::open_web_link(url.to_owned()),
                Effect::SignIn(account) => {
                    self.as_mut()
                        .sign_in_requested(QString::from(&account.to_string()));
                }
                Effect::Permission(account, permission) => {
                    let what = QString::from(super::import_text::permission_name(permission));
                    self.as_mut()
                        .permission_requested(QString::from(&account.to_string()), what);
                }
            }
        }
    }

    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let calendar = Calendar::system(Timestamp::now());
        let (next, status) = with(|view| {
            // Mail that comes in has the place first.
            let status = view.status();
            let status = if status.is_empty() {
                view.saving.status()
            } else {
                status
            };
            (view.face(&calendar), status)
        });
        if self.face.step != next.step {
            tracing::debug!(step = next.step, "import dialog shown");
        }
        hub::mail_files_lists(qobject::MailFilesList::refresh);
        hub::mail_savings(MailSaving::refresh);
        hub::status(move |bar| bar.show_import(status));
        // The step last: whoever goes by it sees the rest already.
        show_face!(self, next, {
            title => title_changed,
            text => text_changed,
            sign => sign_changed,
            busy => busy_changed,
            progress => progress_changed,
            problem => problem_changed,
            is_starting => is_starting_changed,
            notes => notes_changed,
            lines => lines_changed,
            steps => steps_changed,
            message => message_changed,
            details => details_changed,
            buttons => buttons_changed,
            can_go_back => can_go_back_changed,
            places => places_changed,
            accounts => accounts_changed,
            account => account_changed,
            folders => folders_changed,
            folder => folder_changed,
            question => question_changed,
            step => step_changed,
        });
    }

    fn act(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.change(|view| view.act(&id, parent_window()));
    }

    fn act_on(self: Pin<&mut Self>, key: &QString, id: &QString) {
        let (key, id) = (key.to_string(), id.to_string());
        self.change(|view| view.act_on(&key, &id, parent_window()));
    }

    fn close(self: Pin<&mut Self>) {
        self.change(|view| view.act(super::import_view::act::CLOSE, parent_window()));
    }

    fn unlock(self: Pin<&mut Self>, password: &QString) {
        let password = password.to_string();
        self.change(|view| view.unlock(password));
    }

    fn want(self: Pin<&mut Self>, row: i32) {
        self.change(|view| usize::try_from(row).map_or_else(|_| Vec::new(), |row| view.want(row)));
    }

    fn mean(self: Pin<&mut Self>, row: i32, choice: i32) {
        self.change(
            |view| match (usize::try_from(row), usize::try_from(choice)) {
                (Ok(row), Ok(choice)) => view.mean(row, choice),
                _ => Vec::new(),
            },
        );
    }

    fn select_account(self: Pin<&mut Self>, index: i32) {
        self.change(|view| {
            usize::try_from(index).map_or_else(|_| Vec::new(), |index| view.select_account(index))
        });
    }

    fn select_folder(self: Pin<&mut Self>, index: i32) {
        self.change(|view| {
            usize::try_from(index).map_or_else(|_| Vec::new(), |index| view.select_folder(index))
        });
    }

    fn answer(self: Pin<&mut Self>, remove: bool) {
        self.change(|view| view.answered(remove));
    }

    fn more_losses(self: Pin<&mut Self>) {
        self.change(|view| view.more_losses());
    }

    fn can_drop(&self, urls: &QStringList, row: i32) -> bool {
        folder_at(row).is_some() && words::can_drop(&local_files(urls))
    }

    fn drop_text(&self, urls: &QStringList, row: i32) -> QString {
        let name = folder_at(row).and_then(|id| with(|view| view.takes(id).map(ToOwned::to_owned)));
        let text = name.map(|name| words::drop_text(&local_files(urls), &name));
        QString::from(&text.unwrap_or_default())
    }

    /// A message that is open as a file goes into this folder, as if it had been dropped there.
    pub(crate) fn bring(self: Pin<&mut Self>, file: PathBuf, folder: FolderId) {
        self.change(|view| view.drop_on(vec![file], folder));
    }

    fn drop_on(self: Pin<&mut Self>, urls: &QStringList, row: i32) {
        let files = local_files(urls);
        if let Some(folder) = folder_at(row)
            && words::can_drop(&files)
        {
            self.change(|view| view.drop_on(files, folder));
        }
    }
}

/// The folder in this row of the folder pane, when files can go into it.
fn folder_at(row: i32) -> Option<FolderId> {
    let folder = acting::with(|acting| acting.pane_folder(row))?;
    with(|view| view.takes(folder).is_some()).then_some(folder)
}

/// The local files among `urls`; none at all when one of them is somewhere else.
fn local_files(urls: &QStringList) -> Vec<PathBuf> {
    let files: Option<Vec<PathBuf>> = (urls.iter())
        .map(|url| Some(QUrl::from(url).to_local_file()?.to_string().into()))
        .collect();
    files.unwrap_or_default()
}

const ROLES: [&str; 13] = [
    "key", "name", "note", "sign", "boxed", "spoken", "progress", "indent", "value", "heading",
    "current", "buttons", "choices",
];

fn cell(row: &Row, role: &str) -> QVariant {
    match role {
        "key" => text(&row.key),
        "name" => text(&row.text),
        "note" => text(&row.note),
        "sign" => text(row.sign),
        "boxed" => QVariant::from(&row.boxed),
        "spoken" => text(&row.spoken),
        "progress" => QVariant::from(&row.progress),
        "indent" => QVariant::from(&row.depth),
        "value" => QVariant::from(&row.value),
        "heading" => QVariant::from(&row.heading),
        "current" => text(row.current),
        "buttons" => list(row.buttons.iter().map(button)),
        _ => QVariant::from(&row.choices.to_qt()),
    }
}

/// The Rust side of `MailFilesList`.
#[derive(Default)]
pub struct MailFilesListRust {
    show: QString,
    count: i32,
    rows: Vec<Row>,
}

list_model!(qobject::MailFilesList, Row, ROLES, cell);

impl cxx_qt::Initialize for qobject::MailFilesList {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_mail_files_list(self.qt_thread());
    }
}

impl qobject::MailFilesList {
    fn put_show(mut self: Pin<&mut Self>, show: QString) {
        if self.show == show {
            return;
        }
        self.as_mut().rust_mut().show = show;
        self.as_mut().show_changed();
        self.refresh();
    }

    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let Some(shown) = Shown::of(&self.show.to_string()) else {
            return;
        };
        let rows = with(|view| view.list(shown, &Calendar::system(Timestamp::now())));
        self.as_mut().show_rows(rows);
        let count = i32::try_from(self.rows.len()).unwrap_or(i32::MAX);
        if self.count != count {
            self.as_mut().rust_mut().count = count;
            self.count_changed();
        }
    }

    fn find(&self, text: &QString, from: i32) -> i32 {
        let text = text.to_string().to_lowercase();
        let of = self.rows.len();
        let first = usize::try_from(from.saturating_add(1)).unwrap_or(0);
        (0..of)
            .map(|step| (first + step) % of)
            .find(|at| self.rows[*at].text.to_lowercase().starts_with(&text))
            .and_then(|at| i32::try_from(at).ok())
            .unwrap_or(-1)
    }
}

lists!(Note => note, Line => line, Goes => goes, Step => step, Button => button);
