//! `Compose`: the QML singleton list model of the writing windows, and of the answer written in the
//! reading pane (ARCHITECTURE §9.7). It hears what the core says of writing for all the objects of the
//! drafts; what they show is the desk (`writing_desk.rs`), changed only through [`run`].

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use my_mail_core::contacts::ContactsEvent;
use my_mail_core::writing::{ComposeId, WritingCommand};
use my_mail_core::{
    AccountId, AppEvent, Command, Event, Permission, PermissionCommand, SignInAttempt,
};

use super::contacts_doing::{Does, carry_out};
use super::desktop::parent_window;
use super::hub;
use super::row_steps::{qt_index, replay, role_names, steps};
use super::sign_in::send;
use super::writing_desk::{self as desk, Desk, Effect, Later, Signal};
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
        #[qproperty(QString, inline_draft, READ, NOTIFY)]
        type Compose = super::ComposeRust;

        /// The main window is to close: true when it can at once. Otherwise what is written in it is
        /// kept first, and `left` follows.
        #[qinvokable]
        fn leave(self: Pin<&mut Compose>) -> bool;

        /// Nothing is written in the main window any more, after `leave`.
        #[qsignal]
        fn left(self: Pin<&mut Compose>);

        /// The draft is open already, or was just opened in the reading pane: it gets the keyboard.
        #[qsignal]
        fn raise_requested(self: Pin<&mut Compose>, draft_id: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Compose>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Compose>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Compose>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Compose>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Compose>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Compose, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Compose, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Compose) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Compose, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Compose {}
    impl cxx_qt::Initialize for Compose {}
}

const ROLES: [&str; 1] = ["draftId"];

/// The Rust side of `Compose`.
#[derive(Default)]
pub struct ComposeRust {
    inline_draft: QString,
    rows: Vec<ComposeId>,
}

/// A draft as QML names it.
fn name(id: ComposeId) -> QString {
    QString::from(&id.0.to_string())
}

/// The draft QML calls by `name`; none for an empty one.
pub(crate) fn draft_of(name: &QString) -> Option<ComposeId> {
    name.to_string().parse().ok().map(ComposeId)
}

/// What a draft does after the current call. Not in [`run`] itself, which would then be made for a
/// new closure without end.
fn go_on(later: Later, id: ComposeId) {
    run(|desk| desk.then(later, id));
}

/// Lets the desk do something, then shows what came of it on every object, in this order: a mail that
/// leaves the screen hands over its texts, windows come and go, and the rest is done.
pub(crate) fn run<R>(call: impl FnOnce(&mut Desk) -> R) -> R {
    let (result, effects) = desk::with(|desk| {
        let result = call(desk);
        (result, desk.take_effects())
    });
    for effect in &effects {
        if let Effect::Settle(id) = *effect {
            hub::drafts(move |draft| draft.settle(id));
        }
    }
    hub::compose(qobject::Compose::refresh);
    hub::open_messages(super::open_messages::qobject::OpenMessages::refresh);
    hub::writing_changed();
    hub::tell_windows();
    for effect in effects {
        match effect {
            Effect::Settle(_) => {}
            Effect::Send(command) => send(command),
            Effect::Then(later, id) => {
                hub::compose(move |_| go_on(later, id));
            }
            Effect::Signal(id, Signal::Bar) => hub::draft_protections(move |one| one.stopped(id)),
            Effect::Signal(id, signal) => hub::drafts(move |draft| draft.hear(id, &signal)),
            Effect::Raise(id) => hub::compose(move |compose| compose.raise_requested(name(id))),
            Effect::Tell(told) => hub::tell_writing(told),
            Effect::SendingOver(draft) => hub::sending_over(draft),
            Effect::Allow(attempt, account) => ask_directory(attempt, account),
            Effect::Group(group) => carry_out(Does::Group(group)),
            Effect::Left => hub::compose(qobject::Compose::left),
        }
    }
    result
}

/// Asks in the browser whether the directory of this account's organisation may be searched.
pub(crate) fn ask_directory(attempt: SignInAttempt, account: AccountId) {
    send(Command::Permission(PermissionCommand::Allow {
        attempt,
        account,
        permission: Permission::Directory,
        window: parent_window(),
    }));
}

impl cxx_qt::Initialize for qobject::Compose {
    fn initialize(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_compose(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Compose created without an application context; it stays empty");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_)
                    | Event::Writing(_)
                    | Event::FileChosen { .. }
                    | Event::App(AppEvent::LinkFailed)
                    // Whether an organisation's directory may be searched, and whom it has.
                    | Event::Permissions(_)
                    | Event::SignIn { .. }
                    | Event::Contacts(ContactsEvent::Directory { .. })
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |_| run(|desk| desk.apply(&event))) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
        let target = hub::selection().target;
        desk::with(|desk| desk.read(target));
        self.as_mut().refresh();
        send(Command::QueryAccounts);
        send(Command::Writing(WritingCommand::QuerySignatures));
        // The core runs already, and keeps what the user has to hear until now. It is shown once the window is loaded.
        send(Command::Writing(WritingCommand::Listen));
    }
}

impl qobject::Compose {
    /// Shows the windows and the answer the desk has now.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let (next, inline) = desk::with(|desk| (desk.windows(), desk.inline()));
        let inline = inline.map_or_else(QString::default, name);
        // First it leaves the reading pane, and then its window comes.
        if self.inline_draft != inline {
            // One answer in the place of another: the view of the first goes first.
            if !self.inline_draft.is_empty() && !inline.is_empty() {
                self.as_mut().rust_mut().inline_draft = QString::default();
                self.as_mut().inline_draft_changed();
            }
            tracing::debug!(shown = !inline.is_empty(), "reply in the reading pane");
            self.as_mut().rust_mut().inline_draft = inline;
            self.as_mut().inline_draft_changed();
        }
        let steps = steps(&self.rows, &next, |id| *id);
        if !steps.is_empty() {
            tracing::debug!(windows = next.len(), "writing windows shown");
        }
        replay!(self, steps);
    }

    fn leave(self: Pin<&mut Self>) -> bool {
        run(Desk::leave)
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = usize::try_from(index.row()).ok();
        match row.and_then(|row| self.rows.get(row)) {
            Some(id) if role == super::row_steps::FIRST_ROLE => QVariant::from(&name(*id)),
            _ => QVariant::default(),
        }
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        role_names(&ROLES)
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            qt_index(self.rows.len())
        }
    }
}
