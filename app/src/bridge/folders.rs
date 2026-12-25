//! `Folders`: the QML singleton list model of the folder pane (ARCHITECTURE §9.3). What it shows and
//! asks is worked out in `folders_view.rs`; each new state is replayed on the model as rows
//! removed, inserted and changed ([`plan`]), never as a reset, so the keys and the scroll position
//! stay.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant, QVector,
};
use my_mail_core::{
    AccountId, ActionEvent, Command, Event, FolderId, LabelId, ListScope, MailCommand, MailEvent,
};

use super::acting::{self, PaneRow};
use super::commands_view::Naming;
use super::folders_view::{Effect, FoldersView, Key, Row, Step, next, parent, plan};
use super::hub;
use super::sign_in::send;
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
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qvector.h");
        /// A list of role numbers.
        type QVector_i32 = cxx_qt_lib::QVector<i32>;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(i32, current_row, READ, NOTIFY)]
        #[qproperty(bool, has_favourites, READ, NOTIFY)]
        type Folders = super::FoldersRust;

        /// Opens the favourite or the folder at `row`.
        #[qinvokable]
        fn open_row(self: Pin<&mut Folders>, row: i32);

        /// Opens or closes the account or the folder at `row`.
        #[qinvokable]
        fn set_expanded(self: Pin<&mut Folders>, row: i32, expanded: bool);

        /// What the menu offers for `row`: `add`, `remove`, or empty.
        #[qinvokable]
        fn favourite_action(self: &Folders, row: i32) -> QString;

        /// Adds the folder at `row` to the favourites or takes it out.
        #[qinvokable]
        fn set_favourite(self: Pin<&mut Folders>, row: i32, favourite: bool);

        /// Opens the Inbox of an account that was just added, as soon as its folders are here.
        #[qinvokable]
        fn show_account(self: Pin<&mut Folders>, account_id: &QString);

        /// The id of the account `row` is of.
        #[qinvokable]
        fn account_of(self: &Folders, row: i32) -> QString;

        /// The row `row` is under, -1 for none.
        #[qinvokable]
        fn parent_row(self: &Folders, row: i32) -> i32;

        /// The next row the keys can stand on, -1 for none.
        #[qinvokable]
        fn next_row(self: &Folders, row: i32, step: i32) -> i32;

        /// Another folder was opened from elsewhere: the keys go to its row.
        #[qsignal]
        fn reveal_requested(self: Pin<&mut Folders>, row: i32);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Folders>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Folders>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Folders>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Folders>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Folders>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Folders, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Folders, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Folders) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Folders, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Folders {}
    impl cxx_qt::Initialize for Folders {}
}

/// The roles, from `Qt::UserRole` (256) on, with their QML names.
const ROLES: [&str; 12] = [
    "kind",
    "name",
    "provider",
    "depth",
    "count",
    "countUnread",
    "expandable",
    "expanded",
    "needsSignIn",
    "current",
    "spokenName",
    "colour",
];
const FIRST_ROLE: i32 = 256;

/// The Rust side of `Folders`.
pub struct FoldersRust {
    current_row: i32,
    has_favourites: bool,
    rows: Vec<Row>,
    view: FoldersView,
}

impl Default for FoldersRust {
    fn default() -> Self {
        Self {
            current_row: -1,
            has_favourites: false,
            rows: Vec::new(),
            view: FoldersView::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::Folders {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_folders(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Folders created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_)
                    | Event::Mail(
                        MailEvent::Folders(_)
                            | MailEvent::Favourites(_)
                            | MailEvent::Sync(_)
                            | MailEvent::Did(ActionEvent::Categories(_))
                    )
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            let shown = thread.queue(move |mut folders| {
                let effects = folders.as_mut().rust_mut().view.apply(&event);
                folders.after(effects);
            });
            match shown {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        send(Command::Mail(MailCommand::Query));
    }
}

fn qt_index(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(i32::MAX)
}

/// A row as QML counts them: -1 for none.
fn qt_row(row: Option<usize>) -> i32 {
    row.map_or(-1, qt_index)
}

fn pane_row(row: &Row) -> PaneRow {
    PaneRow {
        key: row.key,
        account: row.account,
        expanded: row.expanded,
        needs_sign_in: row.needs_sign_in,
    }
}

impl qobject::Folders {
    fn key(&self, row: i32) -> Option<Key> {
        let row = usize::try_from(row).ok()?;
        self.rows.get(row).map(|row| row.key)
    }

    /// Shows the pane as it is now, then does what the view asks.
    fn after(mut self: Pin<&mut Self>, effects: Vec<Effect>) {
        self.as_mut().show();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(Command::Mail(command)),
                Effect::Open(scope) => hub::open_list(scope),
                Effect::OpenOutbox => hub::open_outbox(None),
                Effect::Reveal => {
                    let row = self.current_row;
                    if row >= 0 {
                        self.as_mut().reveal_requested(row);
                    }
                }
            }
        }
    }

    fn show(mut self: Pin<&mut Self>) {
        let new = self.view.rows();
        let steps = plan(&self.rows, &new);
        let moved = steps
            .iter()
            .any(|step| !matches!(step, Step::Change { .. }));
        for step in steps {
            self.as_mut().replay(step);
        }
        if moved {
            tracing::debug!(rows = self.rows.len(), "folders shown");
        }
        debug_assert_eq!(self.rows, new);
        acting::with(|acting| {
            acting.pane = new.iter().map(pane_row).collect();
        });
        hub::actions(super::actions::qobject::Actions::refresh);
        let current = qt_row(new.iter().position(|row| row.current));
        if self.current_row != current {
            self.as_mut().rust_mut().current_row = current;
            self.as_mut().current_row_changed();
        }
        let favourites = new.first().is_some_and(|row| row.kind == "favourite");
        if self.has_favourites != favourites {
            self.as_mut().rust_mut().has_favourites = favourites;
            self.has_favourites_changed();
        }
    }

    /// Plays one step on the model, with Qt's notifications around it.
    fn replay(mut self: Pin<&mut Self>, step: Step) {
        let root = QModelIndex::default();
        // SAFETY: each begin call is paired with its end call right after the rows change, with
        // the ranges `plan` keeps in the rows.
        unsafe {
            match step {
                Step::Remove { first, count } => {
                    self.as_mut().begin_remove_rows(
                        &root,
                        qt_index(first),
                        qt_index(first + count - 1),
                    );
                    self.as_mut().rust_mut().rows.drain(first..first + count);
                    self.end_remove_rows();
                }
                Step::Insert { first, rows } => {
                    self.as_mut().begin_insert_rows(
                        &root,
                        qt_index(first),
                        qt_index(first + rows.len() - 1),
                    );
                    self.as_mut().rust_mut().rows.splice(first..first, rows);
                    self.end_insert_rows();
                }
                Step::Change { at, row } => {
                    self.as_mut().rust_mut().rows[at] = row;
                    let at = self.index(qt_index(at), 0, &root);
                    self.data_changed(&at, &at, &QVector::default());
                }
            }
        }
    }

    /// How many messages wait to go out, and how many of them need the user.
    pub(crate) fn set_outbox(mut self: Pin<&mut Self>, all: usize, needing: usize) {
        self.as_mut().rust_mut().view.set_outbox(all, needing);
        self.show();
    }

    /// The outbox stands in the place of the list, or does not.
    pub(crate) fn set_outbox_shown(mut self: Pin<&mut Self>, shown: bool) {
        self.as_mut().rust_mut().view.set_outbox_shown(shown);
        self.show();
    }

    /// A folder's name is typed: a new one gets a row, and a hidden one is shown.
    pub(crate) fn name(mut self: Pin<&mut Self>, naming: Naming) {
        let folder_account =
            |folder| acting::with(|acting| acting.data.folder(folder).map(|(account, _)| account));
        let view = &mut self.as_mut().rust_mut().view;
        view.end_naming();
        let effects = match naming {
            Naming::New(account) => view.name_new(account, None),
            Naming::Inside(folder) => match folder_account(folder) {
                Some(account) => view.name_new(account, Some(folder)),
                None => return,
            },
            Naming::Rename(folder) => view.uncover(folder),
        };
        self.after(effects);
    }

    /// The name was typed, or is not wanted.
    pub(crate) fn end_naming(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().view.end_naming();
        self.after(Vec::new());
    }

    /// Opens a folder from elsewhere: the picker, the palette, "Show in its account".
    pub(crate) fn show_folder(mut self: Pin<&mut Self>, folder: FolderId) {
        let effects = self.as_mut().rust_mut().view.show_folder(folder);
        self.after(effects);
    }

    /// Opens a label from elsewhere: the picker, the palette.
    pub(crate) fn show_label(mut self: Pin<&mut Self>, label: LabelId) {
        let effects = self.as_mut().rust_mut().view.show_label(label);
        self.after(effects);
    }

    /// Opens an account's Inbox.
    pub(crate) fn go_to_account(mut self: Pin<&mut Self>, account: AccountId) {
        let effects = self.as_mut().rust_mut().view.show_account(account);
        self.after(effects);
    }

    /// "Go to Inbox".
    pub(crate) fn go_to_inbox(mut self: Pin<&mut Self>) {
        let effects = self.as_mut().rust_mut().view.go_to_inbox();
        self.after(effects);
    }

    /// Shows the Inbox mail came to: of this account, or of all.
    pub(crate) fn show_inbox(mut self: Pin<&mut Self>, account: Option<AccountId>) {
        let effects = self.as_mut().rust_mut().view.show_inbox(account);
        self.after(effects);
    }

    /// The message list closed: its folder is gone.
    pub(crate) fn list_closed(mut self: Pin<&mut Self>, scope: ListScope) {
        let effects = self.as_mut().rust_mut().view.closed(scope);
        self.after(effects);
    }

    pub(crate) fn open_row(mut self: Pin<&mut Self>, row: i32) {
        if let Some(key) = self.key(row) {
            let effects = self.as_mut().rust_mut().view.open_row(key);
            self.after(effects);
        }
    }

    pub(crate) fn set_expanded(mut self: Pin<&mut Self>, row: i32, expanded: bool) {
        if let Some(key) = self.key(row) {
            let effects = self.as_mut().rust_mut().view.set_expanded(key, expanded);
            self.after(effects);
        }
    }

    fn favourite_action(&self, row: i32) -> QString {
        let action = self
            .key(row)
            .map_or("", |key| self.view.favourite_action(key));
        QString::from(action)
    }

    fn set_favourite(self: Pin<&mut Self>, row: i32, favourite: bool) {
        if let Some(key) = self.key(row) {
            let effects = self.view.set_favourite(key, favourite);
            self.after(effects);
        }
    }

    fn show_account(mut self: Pin<&mut Self>, account_id: &QString) {
        let Ok(account) = account_id.to_string().parse() else {
            tracing::warn!("an account that does not exist was to be shown");
            return;
        };
        let effects = self.as_mut().rust_mut().view.show_account(account);
        self.after(effects);
    }

    fn account_of(&self, row: i32) -> QString {
        usize::try_from(row)
            .ok()
            .and_then(|row| self.rows.get(row)?.account)
            .map_or_else(QString::default, |account| {
                QString::from(&account.to_string())
            })
    }

    fn parent_row(&self, row: i32) -> i32 {
        qt_row(
            usize::try_from(row)
                .ok()
                .and_then(|row| parent(&self.rows, row)),
        )
    }

    fn next_row(&self, row: i32, step: i32) -> i32 {
        qt_row(next(&self.rows, row, step))
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(row) = usize::try_from(index.row())
            .ok()
            .and_then(|row| self.rows.get(row))
        else {
            return QVariant::default();
        };
        let text = |text: &str| QVariant::from(&QString::from(text));
        match role - FIRST_ROLE {
            0 => text(row.kind),
            1 => text(&row.name),
            2 => text(row.provider),
            3 => QVariant::from(&row.depth),
            4 => text(&row.count),
            5 => QVariant::from(&row.count_unread),
            6 => QVariant::from(&row.expandable),
            7 => QVariant::from(&row.expanded),
            8 => QVariant::from(&row.needs_sign_in),
            9 => QVariant::from(&row.current),
            10 => text(&row.spoken_name),
            11 => text(row.colour),
            _ => QVariant::default(),
        }
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (offset, name) in (0..).zip(ROLES) {
            roles.insert(FIRST_ROLE + offset, QByteArray::from(name));
        }
        roles
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            qt_index(self.rows.len())
        }
    }
}
