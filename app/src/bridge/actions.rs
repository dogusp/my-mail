//! `Actions`: the QML singleton of what is selected and what can be done to it (ARCHITECTURE §9.6,
//! DESIGN §3.12). What it shows is worked out in `actions_view.rs` from the state every object
//! shares (`acting.rs`), which it keeps up to date with what the core tells.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QStringList, QVariant};
use my_mail_core::commands::{CommandId, find, pane};
use my_mail_core::{
    AccountId, ActionCommand, ActionEvent, ActionKind, CategoryName, Command, Event, ListScope,
    MailAction, MailCommand, MailEvent, ReadingEvent, Timestamp,
};

use super::acting::{self, Acting, PaneRow};
use super::actions_text::{act, done, failed, not_done, undone};
use super::actions_view::{self as entries, ActionsView, Entry, Face, Notes, Typed};
use super::commands::{act_on, perform};
use super::commands_view::Naming;
use super::compose::run;
use super::drag_out::{DragOut, Went};
use super::folders_view::Key;
use super::hub;
use super::reading_view::{Notice, Offer};
use super::sign_in::send;
use super::values::{list, object, text};
use super::when::Calendar;
use crate::context;
use crate::dispatch::Delivery;

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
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
        #[qproperty(QString, selected_text, READ, NOTIFY)]
        #[qproperty(QString, select_all_text, READ, NOTIFY)]
        #[qproperty(QString, several_text, READ, NOTIFY)]
        #[qproperty(QString, several_note, READ, NOTIFY)]
        #[qproperty(QVariant, several_actions, READ, NOTIFY)]
        #[qproperty(QVariant, notes, READ, NOTIFY)]
        #[qproperty(QString, question_title, READ, NOTIFY)]
        #[qproperty(QString, question_text, READ, NOTIFY)]
        #[qproperty(QString, question_action, READ, NOTIFY)]
        #[qproperty(QString, edit_text, READ, NOTIFY)]
        #[qproperty(QString, drag_text, READ, NOTIFY)]
        #[qproperty(QStringList, drag_files, READ, NOTIFY)]
        #[qproperty(bool, everything, READ, NOTIFY)]
        #[qproperty(i32, count, READ, NOTIFY)]
        #[qproperty(bool, selecting, READ, NOTIFY)]
        #[qproperty(bool, asking, READ, NOTIFY)]
        #[qproperty(i32, edit_row, READ, NOTIFY)]
        #[qproperty(QString, edit_problem, READ, NOTIFY)]
        type Actions = super::ActionsRust;

        /// The lines of the selected messages' menu.
        #[qinvokable]
        fn message_entries(self: &Actions) -> QVariant;

        /// The lines of the toolbar's More menu.
        #[qinvokable]
        fn more_entries(self: &Actions) -> QVariant;

        /// The lines of a folder pane row's menu; -1 is the space under them.
        #[qinvokable]
        fn folder_entries(self: &Actions, row: i32) -> QVariant;

        /// What the pointer finds on a row of the list.
        #[qinvokable]
        fn quick_actions(self: &Actions, row: i32) -> QVariant;

        /// Does a command to one row of the list, whatever is selected.
        #[qinvokable]
        fn run_on_row(self: Pin<&mut Actions>, command: &QString, row: i32);

        /// Does a line of a folder pane row's menu.
        #[qinvokable]
        fn run_on_folder(self: Pin<&mut Actions>, command: &QString, row: i32);

        /// The main menu's lines.
        #[qinvokable]
        fn main_entries(self: &Actions) -> QVariant;

        /// Shows the boxes, or puts them away.
        #[qinvokable]
        fn set_selecting(self: Pin<&mut Actions>, on: bool);

        /// Selects a row besides the others, or takes it out.
        #[qinvokable]
        fn toggle_row(self: Pin<&mut Actions>, row: i32);

        /// Selects from the row last gone to up to this one.
        #[qinvokable]
        fn extend_to(self: Pin<&mut Actions>, row: i32);

        /// Selects all of the list.
        #[qinvokable]
        fn select_all(self: Pin<&mut Actions>);

        /// Selects nothing.
        #[qinvokable]
        fn clear_selection(self: Pin<&mut Actions>);

        /// Takes a category off the message that is read.
        #[qinvokable]
        fn remove_category(self: Pin<&mut Actions>, name: &QString);

        /// The answer to the question.
        #[qinvokable]
        fn answer(self: Pin<&mut Actions>, yes: bool);

        /// The folder's name was typed.
        #[qinvokable]
        fn accept_edit(self: Pin<&mut Actions>, name: &QString);

        /// The name is not wanted.
        #[qinvokable]
        fn cancel_edit(self: Pin<&mut Actions>);

        /// The selected messages are being dragged.
        #[qinvokable]
        fn begin_drag(self: Pin<&mut Actions>);

        /// They are not any more.
        #[qinvokable]
        fn end_drag(self: Pin<&mut Actions>, went: &QString);

        /// Whether they can go to this row of the folder pane.
        #[qinvokable]
        fn can_drop(self: &Actions, row: i32) -> bool;

        /// "Move to Projects".
        #[qinvokable]
        fn drop_text(self: &Actions, row: i32) -> QString;

        /// Where the folder's name is in it.
        #[qinvokable]
        fn drop_marks(self: &Actions, row: i32) -> QString;

        /// They are let go on this row.
        #[qinvokable]
        fn drop_on(self: Pin<&mut Actions>, row: i32);

        /// `automatic-replies`, `sign-in-again` or `account-settings` was chosen for an account.
        #[qsignal]
        fn account_requested(self: Pin<&mut Actions>, command: QString, account_id: QString);

        /// An action was undone, or the server refused it: what it did is taken back.
        #[qsignal]
        fn taken_back(self: Pin<&mut Actions>);
    }

    impl cxx_qt::Threading for Actions {}
    impl cxx_qt::Initialize for Actions {}
}

/// The Rust side of `Actions`.
pub struct ActionsRust {
    notes: QVariant,
    shown_notes: Notes,
    selected_text: QString,
    select_all_text: QString,
    several_text: QString,
    several_note: QString,
    several_actions: QVariant,
    question_title: QString,
    question_text: QString,
    question_action: QString,
    edit_text: QString,
    drag_text: QString,
    drag_files: QStringList,
    everything: bool,
    count: i32,
    selecting: bool,
    asking: bool,
    edit_row: i32,
    edit_problem: QString,
    face: Face,
    view: ActionsView,
    drag: DragOut,
}

impl Default for ActionsRust {
    fn default() -> Self {
        Self {
            selected_text: QString::default(),
            select_all_text: QString::default(),
            several_text: QString::default(),
            several_note: QString::default(),
            several_actions: list([]),
            notes: notes_value(&Notes::default()),
            shown_notes: Notes::default(),
            question_title: QString::default(),
            question_text: QString::default(),
            question_action: QString::default(),
            edit_text: QString::default(),
            drag_text: QString::default(),
            drag_files: QStringList::default(),
            everything: false,
            count: 0,
            selecting: false,
            asking: false,
            edit_row: -1,
            edit_problem: QString::default(),
            face: Face {
                edit_row: -1,
                ..Face::default()
            },
            view: ActionsView::default(),
            drag: DragOut::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::Actions {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_actions(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Actions created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_) | Event::Mail(_) | Event::Reading(ReadingEvent::DragOut { .. })
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |actions| actions.apply(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        send(Command::QueryAccounts);
        send(Command::Mail(MailCommand::Query));
        // What failed when nobody was there to hear it is said now.
        send(act(ActionCommand::Listen));
    }
}

fn notes_value(notes: &Notes) -> QVariant {
    object([
        ("junk", QVariant::from(&notes.junk)),
        ("flag", text(&notes.flag)),
        ("snooze", text(&notes.snooze)),
        ("labels", QVariant::from(&notes.labels)),
        (
            "categories",
            list(notes.categories.iter().map(|(name, colour)| {
                object([("name", text(name.as_str())), ("colour", text(colour))])
            })),
        ),
    ])
}

fn values(entries: &[Entry]) -> QVariant {
    list(entries.iter().map(|entry| {
        object([
            ("group", QVariant::from(&entry.group)),
            ("command", text(entry.command)),
            ("text", text(&entry.text)),
            ("keys", text(entry.keys)),
            ("icon", text(entry.icon)),
            ("destructive", QVariant::from(&entry.destructive)),
            ("available", QVariant::from(&entry.available)),
            ("on", QVariant::from(&entry.on)),
        ])
    }))
}

impl qobject::Actions {
    fn apply(mut self: Pin<&mut Self>, event: &Event) {
        if let Some(command) = self.as_mut().rust_mut().drag.apply(event) {
            send(command);
        }
        self.as_mut().show_drag();
        let (is_ours, refused) = acting::with(|acting| {
            let before = acting.data.refused_passwords();
            let is_first = acting.data.accounts().is_empty();
            let is_ours = acting.apply(event);
            // What was so at the start stands in the pane and the bars; it is no news.
            let refused = if is_first {
                Vec::new()
            } else {
                acting.data.newly_refused(&before)
            };
            (is_ours, refused)
        });
        for account in refused {
            let words = acting::with(|acting| acting.data.needs_words(account));
            hub::tell(Notice::error(words));
        }
        if is_ours {
            hub::acting_changed();
        }
        let Event::Mail(MailEvent::Did(event)) = event else {
            return;
        };
        match event {
            ActionEvent::Done(step) => {
                let calendar = Calendar::system(Timestamp::now());
                let told = done(step, &calendar, has_labels(step.account));
                let deleted = step.kind == ActionKind::Delete
                    && run(|desk| {
                        let told = told.as_ref().map(|(notice, _)| {
                            let undo = notice.offer.as_ref().and_then(|(_, offer)| match offer {
                                Offer::Send(command) => Some(command.clone()),
                                _ => None,
                            });
                            (notice.text.clone(), undo)
                        });
                        desk.messages_deleted(told)
                    });
                if let Some((notice, second)) = told.filter(|_| !deleted) {
                    hub::tell_with(notice, second);
                }
            }
            ActionEvent::Undone(step) => {
                hub::tell(undone(step, has_labels(step.account)));
                self.taken_back();
            }
            ActionEvent::Failed(failure) => {
                tracing::debug!(failed = failure.failed, "an action was refused");
                let seen = act(ActionCommand::Seen {
                    failure: failure.failure,
                });
                hub::tell_in_turn(failed(failure, has_labels(failure.account)), Some(seen));
                self.taken_back();
            }
            ActionEvent::NotDone { .. } => {
                hub::tell(not_done());
                // Drafts that went with them are told of by themselves, and have their Undo.
                run(|desk| desk.messages_deleted(None));
            }
            ActionEvent::Ask(question) => {
                self.as_mut().rust_mut().view.ask(question.clone());
                self.refresh();
            }
            ActionEvent::FolderAnswer { request, result } => {
                if self.as_mut().rust_mut().view.answered(*request, result) {
                    hub::folders(super::folders::qobject::Folders::end_naming);
                }
                self.refresh();
                let (request, result) = (*request, result.clone());
                hub::folder_picker(move |picker| picker.answered(request, &result));
            }
            ActionEvent::CategoryAnswer { request, result } => {
                let (request, result) = (*request, result.clone());
                hub::category_picker(move |picker| picker.answered(request, &result));
            }
            ActionEvent::Waiting(waiting) => {
                let changes = waiting.changes;
                hub::status(move |status| status.show_waiting(changes));
            }
            ActionEvent::WaitsLong(waits) => {
                let waits = waits.clone();
                hub::status(move |status| status.show_long_waits(waits));
            }
            _ => {}
        }
    }

    /// The user wants to sign this account in again, from elsewhere than its row.
    pub(crate) fn sign_in_again(self: Pin<&mut Self>, account: AccountId) {
        self.account_requested(
            QString::from(pane::SIGN_IN_AGAIN),
            QString::from(&account.to_string()),
        );
    }

    /// Shows the selection, the question and the name being typed as they are now.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let calendar = Calendar::system(Timestamp::now());
        let notes = acting::with(|acting| entries::notes(acting, &calendar));
        if self.shown_notes != notes {
            self.as_mut().rust_mut().notes = notes_value(&notes);
            self.as_mut().rust_mut().shown_notes = notes;
            self.as_mut().notes_changed();
        }
        let next = acting::with(|acting| self.view.face(acting));
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        if before == next {
            return;
        }
        if before.several_actions != next.several_actions {
            self.as_mut().rust_mut().several_actions = values(&next.several_actions);
            self.as_mut().several_actions_changed();
        }
        if before.selected_text != next.selected_text {
            self.as_mut().rust_mut().selected_text = QString::from(&*next.selected_text);
            self.as_mut().selected_text_changed();
        }
        if before.select_all_text != next.select_all_text {
            self.as_mut().rust_mut().select_all_text = QString::from(&*next.select_all_text);
            self.as_mut().select_all_text_changed();
        }
        if before.several_text != next.several_text {
            self.as_mut().rust_mut().several_text = QString::from(&*next.several_text);
            self.as_mut().several_text_changed();
        }
        if before.several_note != next.several_note {
            self.as_mut().rust_mut().several_note = QString::from(&*next.several_note);
            self.as_mut().several_note_changed();
        }
        if before.edit_text != next.edit_text {
            self.as_mut().rust_mut().edit_text = QString::from(&*next.edit_text);
            self.as_mut().edit_text_changed();
        }
        if before.drag_text != next.drag_text {
            self.as_mut().rust_mut().drag_text = QString::from(&*next.drag_text);
            self.as_mut().drag_text_changed();
        }
        if before.everything != next.everything {
            self.as_mut().rust_mut().everything = next.everything;
            self.as_mut().everything_changed();
        }
        if before.edit_problem != next.edit_problem {
            self.as_mut().rust_mut().edit_problem = QString::from(&*next.edit_problem);
            self.as_mut().edit_problem_changed();
        }
        if before.question != next.question {
            let [title, text, action] = &next.question;
            self.as_mut().rust_mut().question_title = QString::from(title);
            self.as_mut().rust_mut().question_text = QString::from(text);
            self.as_mut().rust_mut().question_action = QString::from(action);
            self.as_mut().question_title_changed();
            self.as_mut().question_text_changed();
            self.as_mut().question_action_changed();
        }
        // These last: what a view opens for them is there already.
        if before.count != next.count {
            self.as_mut().rust_mut().count = next.count;
            tracing::debug!(count = next.count, "messages selected");
            self.as_mut().count_changed();
        }
        if before.selecting != next.selecting {
            self.as_mut().rust_mut().selecting = next.selecting;
            self.as_mut().selecting_changed();
        }
        if before.asking != next.asking {
            self.as_mut().rust_mut().asking = next.asking;
            tracing::debug!(asking = next.asking, "question");
            self.as_mut().asking_changed();
        }
        if before.edit_row != next.edit_row {
            self.as_mut().rust_mut().edit_row = next.edit_row;
            tracing::debug!(row = next.edit_row, "folder being named");
            self.edit_row_changed();
        }
    }

    fn message_entries(&self) -> QVariant {
        values(&acting::with(|acting| entries::message_entries(acting)))
    }

    fn main_entries(&self) -> QVariant {
        values(&acting::with(|acting| entries::main_entries(acting)))
    }

    fn more_entries(&self) -> QVariant {
        values(&acting::with(|acting| entries::more_entries(acting)))
    }

    fn folder_entries(&self, row: i32) -> QVariant {
        values(&acting::with(|acting| entries::folder_entries(row, acting)))
    }

    fn quick_actions(&self, row: i32) -> QVariant {
        values(&acting::with(|acting| entries::quick_actions(row, acting)))
    }

    fn run_on_row(self: Pin<&mut Self>, command: &QString, row: i32) {
        if let Some(command) = find(&command.to_string()) {
            let id = command.id;
            hub::messages(move |messages| messages.run_on_row(id, row));
        }
    }

    fn run_on_folder(self: Pin<&mut Self>, command: &QString, row: i32) {
        let command = command.to_string();
        let Some(at) = acting::with(|acting| acting.pane_row(row).cloned()) else {
            // The space under the folders.
            match command.as_str() {
                "new-folder" => perform(CommandId::NewFolder, None),
                "add-account" => hub::run_command("add-account"),
                _ => {}
            }
            return;
        };
        match (command.as_str(), at.account) {
            (pane::OPEN, _) => {
                hub::folders(move |folders| folders.open_row(row));
                hub::request(CommandId::ShowMail.id());
            }
            (pane::COLLAPSE, _) => {
                hub::folders(move |folders| folders.set_expanded(row, false));
            }
            (pane::EXPAND, _) => hub::folders(move |folders| folders.set_expanded(row, true)),
            (pane::SHOW_IN_ACCOUNT, _) => {
                if let Some(folder) = acting::with(|acting| acting.pane_folder(row)) {
                    hub::go_to_folder(folder);
                }
            }
            (pane::AUTOMATIC_REPLIES, Some(account)) => {
                hub::replies(move |replies| replies.show(account));
                self.account_requested(
                    QString::from(&command),
                    QString::from(&account.to_string()),
                );
            }
            (pane::SIGN_IN_AGAIN | pane::ACCOUNT_SETTINGS, Some(account)) => {
                self.account_requested(
                    QString::from(&command),
                    QString::from(&account.to_string()),
                );
            }
            (pane::MOVE_UP, _) => move_row(&at, -1),
            (pane::MOVE_DOWN, _) => move_row(&at, 1),
            ("new-folder", Some(account)) => hub::name_folder(Naming::New(account)),
            (command, _) => {
                let Some(command) = find(command) else {
                    return;
                };
                let folder = acting::with(|acting| acting.pane_folder(row));
                if folder.is_some() {
                    perform(command.id, folder);
                } else if command.id == CommandId::MarkAllRead {
                    send(act(match at.key {
                        Key::Account(account) => ActionCommand::MarkAccountRead { account },
                        Key::Label(label) => ActionCommand::MarkAllRead {
                            scope: ListScope::Label(label),
                        },
                        _ => ActionCommand::MarkAllRead {
                            scope: ListScope::AllInboxes,
                        },
                    }));
                }
            }
        }
    }

    fn remove_category(self: Pin<&mut Self>, name: &QString) {
        if let Some(name) = CategoryName::new(&name.to_string()) {
            act_on(
                None,
                MailAction::Categories {
                    add: Vec::new(),
                    remove: vec![name],
                },
            );
        }
    }

    fn set_selecting(self: Pin<&mut Self>, on: bool) {
        hub::messages(move |messages| messages.set_selecting(on));
    }

    fn toggle_row(self: Pin<&mut Self>, row: i32) {
        hub::messages(move |messages| messages.toggle(row));
    }

    fn extend_to(self: Pin<&mut Self>, row: i32) {
        hub::messages(move |messages| messages.extend_to(row));
    }

    fn select_all(self: Pin<&mut Self>) {
        hub::messages(super::messages::qobject::Messages::select_all);
    }

    fn clear_selection(self: Pin<&mut Self>) {
        hub::messages(|messages| messages.set_selecting(false));
    }

    fn answer(mut self: Pin<&mut Self>, yes: bool) {
        let Some((command, deletes)) = self.as_mut().rust_mut().view.answer(yes) else {
            return;
        };
        send(act(command));
        if deletes {
            hub::messages(super::messages::qobject::Messages::taken_out);
        }
        self.refresh();
    }

    /// A folder's name is typed from now on, in its row.
    pub(crate) fn name_folder(mut self: Pin<&mut Self>, naming: Naming) {
        let known = acting::with(|acting| self.as_mut().rust_mut().view.name(naming, acting));
        if known {
            // The row is made or shown first; the pane tells when it is there.
            hub::folders(move |folders| folders.name(naming));
        }
    }

    fn accept_edit(mut self: Pin<&mut Self>, name: &QString) {
        let request = acting::with(Acting::ask);
        let typed = self
            .as_mut()
            .rust_mut()
            .view
            .accept(&name.to_string(), request);
        match typed {
            Typed::Ask(command) => send(act(command)),
            Typed::Close => hub::folders(super::folders::qobject::Folders::end_naming),
            Typed::Stay => {}
        }
        self.refresh();
    }

    fn cancel_edit(mut self: Pin<&mut Self>) {
        if self.as_mut().rust_mut().view.cancel() {
            hub::folders(super::folders::qobject::Folders::end_naming);
        }
        self.refresh();
    }

    fn begin_drag(mut self: Pin<&mut Self>) {
        let (selection, count) =
            acting::with(|acting| (acting.choice().selection.clone(), acting.facts().messages));
        let begun = self.as_mut().rust_mut().drag.begin(selection, count);
        if let Some(command) = begun {
            send(command);
        }
        self.show_drag();
    }

    fn end_drag(mut self: Pin<&mut Self>, went: &QString) {
        let went = match &*went.to_string() {
            "out" => Went::Out,
            "outside" => Went::Nowhere,
            _ => Went::Back,
        };
        let whose = acting::with(|acting| {
            let account = acting.account(true);
            acting.data.server_name(account).to_owned()
        });
        let (command, notice) = self.as_mut().rust_mut().drag.end(went, &whose);
        if let Some(command) = command {
            send(command);
        }
        if let Some(notice) = notice {
            hub::tell(notice);
        }
        self.show_drag();
    }

    fn show_drag(mut self: Pin<&mut Self>) {
        let mut files = QStringList::default();
        for url in self.drag.urls() {
            files.append(QString::from(url));
        }
        if files != self.drag_files {
            tracing::debug!(files = files.len(), "dragged messages shown");
            self.as_mut().rust_mut().drag_files = files;
            self.drag_files_changed();
        }
    }

    fn can_drop(&self, row: i32) -> bool {
        acting::with(|acting| acting.takes(row).is_some())
    }

    fn drop_text(&self, row: i32) -> QString {
        QString::from(&acting::with(|acting| entries::drop_text(row, acting)).0)
    }

    fn drop_marks(&self, row: i32) -> QString {
        QString::from(&acting::with(|acting| entries::drop_text(row, acting)).1)
    }

    fn drop_on(self: Pin<&mut Self>, row: i32) {
        let takes = acting::with(|acting| acting.takes(row).map(|(action, _)| action));
        if let Some(action) = takes {
            act_on(None, action);
        }
    }
}

/// Whether what was done in this account (`None`: in several) is said of labels: in several, when all there are have them.
fn has_labels(account: Option<AccountId>) -> bool {
    acting::with(|acting| match account {
        Some(account) => acting.data.has_labels(account),
        None => acting.all_accounts(|account| acting.data.has_labels(account.id)),
    })
}

/// Moves an account or a favourite up or down among the others; no other row moves.
fn move_row(row: &PaneRow, step: isize) {
    match row.key {
        Key::Account(account) => move_account(account, step),
        Key::Favourite(one) => {
            if let Some(other) = acting::with(|acting| acting.favourite_beside(one, step)) {
                send(Command::Mail(MailCommand::SwapFavourites { one, other }));
            }
        }
        _ => {}
    }
}

fn move_account(account: AccountId, step: isize) {
    let place = acting::with(|acting| {
        let accounts = acting.data.accounts();
        accounts.iter().position(|one| one.id == account)
    });
    if let Some(position) = place.and_then(|at| at.checked_add_signed(step)) {
        send(Command::MoveAccount { account, position });
    }
}
