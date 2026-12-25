//! `Accounts`: the QML singleton list model of the accounts, in the order of the folder pane
//! (ARCHITECTURE §9.2, DESIGN §3.10).
//!
//! Its rows follow the core's [`Event::Accounts`]: each new list is replayed on the model as row
//! moves, inserts, removals and changes ([`plan`]), never as a reset, so the list keeps its
//! current row and focus. Moving and removing change the rows at once and then tell the core;
//! the core's next list agrees (or, when the action failed, puts the rows back). Lists that
//! come while moves wait for their answers are held ([`Moves`]). A removal first asks the core what
//! would be lost, and the user when that is something ([`Removal`]). Signing in (Add an account, a
//! row's Sign in again) is `SignIn`'s.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use my_mail_core::{AccountAction, AccountId, AccountSummary, Command, Event};

use super::accounts_view::{Answered, Moves, Removal, Row, Step, apply, move_row, moved, plan};
use super::hub;
use super::import_text::stops_with_account;
use super::mail_files::{being_saved, unfinished};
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
        #[qproperty(i32, count, READ, NOTIFY)]
        type Accounts = super::AccountsRust;

        /// Words for screen readers ("Moved Sam Lee to position 1 of 3").
        #[qsignal]
        fn announcement(self: Pin<&mut Accounts>, text: QString);

        /// Moves the account at `from` to `to`.
        #[qinvokable]
        fn move_account(self: Pin<&mut Accounts>, from: i32, to: i32);

        /// Something would be lost with the account: its question, for the confirmation dialog.
        /// `answerRemoval` is the answer.
        #[qsignal]
        fn removal_asked(self: Pin<&mut Accounts>, title: QString, text: QString);

        /// The account the open question is about is gone: there is nothing to answer.
        #[qsignal]
        fn removal_withdrawn(self: Pin<&mut Accounts>);

        /// The account at `row` was removed as the user asked, and its row is gone.
        #[qsignal]
        fn account_removed(self: Pin<&mut Accounts>, row: i32);

        /// Removes the account at `row` (Undo on the toast brings it back), after `removalAsked` when
        /// something would be lost with it.
        #[qinvokable]
        fn ask_removal(self: Pin<&mut Accounts>, row: i32);

        /// The answer to `removalAsked`: whether to remove the account. `false` also when the user went
        /// away before there was a question; then none comes.
        #[qinvokable]
        fn answer_removal(self: Pin<&mut Accounts>, remove: bool);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Accounts>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Accounts>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Accounts>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Accounts>);
        #[inherit]
        #[cxx_name = "beginMoveRows"]
        unsafe fn begin_move_rows(
            self: Pin<&mut Accounts>,
            source_parent: &QModelIndex,
            source_first: i32,
            source_last: i32,
            destination_parent: &QModelIndex,
            destination_child: i32,
        ) -> bool;
        #[inherit]
        #[cxx_name = "endMoveRows"]
        unsafe fn end_move_rows(self: Pin<&mut Accounts>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Accounts>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Accounts, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Accounts, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Accounts) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Accounts, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Accounts {}
    impl cxx_qt::Initialize for Accounts {}
}

/// The roles, from `Qt::UserRole` (256) on, with their QML names.
const ROLES: [&str; 7] = [
    "accountId",
    "displayName",
    "address",
    "initials",
    "kindLine",
    "needsSignIn",
    "spokenName",
];
const FIRST_ROLE: i32 = 256;

/// The Rust side of `Accounts`.
#[derive(Default)]
pub struct AccountsRust {
    count: i32,
    rows: Vec<Row>,
    moves: Moves,
    removal: Removal,
}

impl cxx_qt::Initialize for qobject::Accounts {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        let Some(context) = context::get() else {
            tracing::error!("Accounts created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_)
                    | Event::AccountMoved { .. }
                    | Event::Removal(_)
                    | Event::AccountsProblem(_)
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |accounts| accounts.apply(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        // The list the core started with was sent before this object attached: ask again.
        send(Command::QueryAccounts);
    }
}

fn qt_index(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(i32::MAX)
}

impl qobject::Accounts {
    fn apply(mut self: Pin<&mut Self>, event: &Event) {
        match event {
            Event::Accounts(list) => {
                let shown = {
                    let rust = self.as_mut().rust_mut();
                    let rust = rust.get_mut();
                    rust.moves.list(list, &rust.rows)
                };
                if let Some(list) = shown {
                    self.show(&list);
                } else {
                    tracing::debug!("accounts held while moves wait");
                }
            }
            Event::AccountMoved {
                account,
                position,
                count,
            } => {
                if let Some(list) = self.as_mut().rust_mut().moves.answered() {
                    self.as_mut().show(&list);
                }
                self.announcement(QString::from(&moved(account, *position, *count)));
            }
            Event::Removal(facts) => {
                let stops = stops_with_account(
                    &unfinished(facts.account.id),
                    &being_saved(facts.account.id),
                );
                let answered = self.as_mut().rust_mut().removal.told(facts, &stops);
                match answered {
                    Answered::Nothing => {}
                    Answered::Remove(account) => self.remove_account(account),
                    Answered::Ask([title, text]) => {
                        let (changes, unsent) = (facts.changes, facts.unsent);
                        let snoozed = facts.snoozed;
                        tracing::debug!(changes, unsent, snoozed, "removal asked");
                        self.removal_asked(QString::from(&title), QString::from(&text));
                    }
                }
            }
            // Its toast is `Toasts`'.
            Event::AccountsProblem(problem) if problem.action == AccountAction::Remove => {
                self.rust_mut().removal.failed(problem.account.id);
            }
            Event::AccountsProblem(problem) if problem.action == AccountAction::Move => {
                if let Some(list) = self.as_mut().rust_mut().moves.answered() {
                    self.show(&list);
                }
            }
            _ => {}
        }
    }

    /// Turns the rows into `list`.
    fn show(mut self: Pin<&mut Self>, list: &[AccountSummary]) {
        let new: Vec<Row> = list.iter().map(Row::of).collect();
        let steps = plan(&self.rows, &new);
        for step in &steps {
            self.as_mut().replay(*step, &new);
        }
        debug_assert_eq!(self.rows, new);
        tracing::debug!(count = new.len(), "accounts shown");
        self.as_mut().update_count();
        if self.as_mut().rust_mut().removal.shown(&new) {
            self.removal_withdrawn();
        }
    }

    /// Plays one step on the model, with Qt's notifications around it.
    fn replay(mut self: Pin<&mut Self>, step: Step, new: &[Row]) {
        let root = QModelIndex::default();
        // SAFETY: each begin call is paired with its end call right after the rows change, with
        // indexes `plan` keeps in range.
        unsafe {
            match step {
                Step::Remove(index) => {
                    let at = qt_index(index);
                    self.as_mut().begin_remove_rows(&root, at, at);
                    apply(&mut self.as_mut().rust_mut().rows, new, &[step]);
                    self.as_mut().end_remove_rows();
                }
                Step::Insert { at, .. } => {
                    let at = qt_index(at);
                    self.as_mut().begin_insert_rows(&root, at, at);
                    apply(&mut self.as_mut().rust_mut().rows, new, &[step]);
                    self.as_mut().end_insert_rows();
                }
                Step::Move { from, to } => {
                    let (from_at, to_at) = (qt_index(from), qt_index(to));
                    if self
                        .as_mut()
                        .begin_move_rows(&root, from_at, from_at, &root, to_at)
                    {
                        apply(&mut self.as_mut().rust_mut().rows, new, &[step]);
                        self.as_mut().end_move_rows();
                    }
                }
                Step::Change(index) => {
                    apply(&mut self.as_mut().rust_mut().rows, new, &[step]);
                    let at = self.index(qt_index(index), 0, &root);
                    self.as_mut()
                        .data_changed(&at, &at, &cxx_qt_lib::QVector::default());
                }
            }
        }
    }

    fn update_count(mut self: Pin<&mut Self>) {
        let count = qt_index(self.rows.len());
        if self.count != count {
            self.as_mut().rust_mut().count = count;
            self.count_changed();
        }
    }

    fn row(&self, row: i32) -> Option<&Row> {
        usize::try_from(row).ok().and_then(|row| self.rows.get(row))
    }

    fn move_account(mut self: Pin<&mut Self>, from: i32, to: i32) {
        let (Ok(from), Ok(to)) = (usize::try_from(from), usize::try_from(to)) else {
            return;
        };
        if from >= self.rows.len() || to >= self.rows.len() || from == to {
            return;
        }
        let account = self.rows[from].id;
        let root = QModelIndex::default();
        // Qt names the destination as the row it goes before, counted before the move.
        let destination = if to > from { to + 1 } else { to };
        // SAFETY: paired with `end_move_rows`; the indexes were checked above.
        unsafe {
            if self.as_mut().begin_move_rows(
                &root,
                qt_index(from),
                qt_index(from),
                &root,
                qt_index(destination),
            ) {
                move_row(&mut self.as_mut().rust_mut().rows, from, to);
                self.as_mut().end_move_rows();
            }
        }
        self.as_mut().rust_mut().moves.sent();
        send(Command::MoveAccount {
            account,
            position: to,
        });
    }

    fn ask_removal(self: Pin<&mut Self>, row: i32) {
        let Some(account) = self.row(row).map(|row| row.id) else {
            return;
        };
        if self.rust_mut().removal.ask(account) {
            send(Command::DescribeRemoval { account });
        }
    }

    fn answer_removal(mut self: Pin<&mut Self>, remove: bool) {
        let account = self.as_mut().rust_mut().removal.answer(remove);
        if let Some(account) = account {
            self.remove_account(account);
        }
    }

    fn remove_account(mut self: Pin<&mut Self>, account: AccountId) {
        let Some(index) = self.rows.iter().position(|row| row.id == account) else {
            return;
        };
        let at = qt_index(index);
        // The window keeps the accounts on screen until the toast has gone.
        hub::change(|shared| shared.set_removal_pending(true));
        // SAFETY: paired with `end_remove_rows`; `at` is a row.
        unsafe {
            self.as_mut()
                .begin_remove_rows(&QModelIndex::default(), at, at);
            self.as_mut().rust_mut().rows.remove(index);
            self.as_mut().end_remove_rows();
        }
        self.as_mut().update_count();
        send(Command::RemoveAccount { account });
        self.account_removed(at);
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(row) = self.row(index.row()) else {
            return QVariant::default();
        };
        match role - FIRST_ROLE {
            0 => QVariant::from(&QString::from(&row.account_id)),
            1 => QVariant::from(&QString::from(&row.display_name)),
            2 => QVariant::from(&QString::from(&row.address)),
            3 => QVariant::from(&QString::from(&row.initials)),
            4 => QVariant::from(&QString::from(&row.kind_line)),
            5 => QVariant::from(&row.needs_sign_in),
            6 => QVariant::from(&QString::from(&row.spoken_name)),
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
