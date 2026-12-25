//! `Commands`: the QML singleton list model of the main window's commands and their keys
//! (ARCHITECTURE §9.3, §9.6), one row for each key. The list is the core's; what each does here is
//! `commands_view.rs`. It happens on the object it is about, or in the window (`requested`).

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QStringList, QVariant,
    QVector,
};
use my_mail_core::calendar::CalendarCommand;
use my_mail_core::commands::{CommandId, find};
use my_mail_core::{ActionCommand, Command, FolderId, MailAction, MailCommand, SettingChange};

use super::acting::{self, Choice};
use super::actions_text::act;
use super::commands_view::{
    self, COPY_TO_FOLDER, Does, SELECT_MESSAGES, SNOOZE_DATE, does, key_ready, offered, takes_out,
};
use super::compose::run;
use super::hub;
use super::sign_in::send;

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
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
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
        #[qproperty(QStringList, available, READ, CONSTANT)]
        type Commands = super::CommandsRust;

        /// The first key of a command, empty for none.
        #[qinvokable]
        fn keys_of(self: &Commands, command_id: &QString) -> QString;

        /// Does a command.
        #[qinvokable]
        fn run(self: Pin<&mut Commands>, command_id: &QString);

        /// The command's effect is the window's.
        #[qsignal]
        fn requested(self: Pin<&mut Commands>, command_id: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Commands>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Commands, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Commands, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Commands) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Commands, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Commands {}
    impl cxx_qt::Initialize for Commands {}
}

const ROLES: [&str; 3] = ["commandId", "keys", "ready"];
const FIRST_ROLE: i32 = 256;

/// The Rust side of `Commands`.
pub struct CommandsRust {
    available: QStringList,
    /// The rows, and whether each can run now.
    rows: Vec<Held>,
}

struct Held {
    id: CommandId,
    keys: &'static str,
    ready: bool,
}

impl Default for CommandsRust {
    fn default() -> Self {
        let mut available = QStringList::default();
        for command in offered() {
            available.append(QString::from(command.id.id()));
        }
        available.append(QString::from(SELECT_MESSAGES));
        let rows = commands_view::rows().map(|(command, keys)| Held {
            id: command.id,
            keys,
            ready: acting::with(|acting| key_ready(command.id, keys, acting)),
        });
        Self {
            available,
            rows: rows.collect(),
        }
    }
}

impl cxx_qt::Initialize for qobject::Commands {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_commands(self.qt_thread());
    }
}

fn qt_index(index: usize) -> i32 {
    i32::try_from(index).unwrap_or(i32::MAX)
}

/// Does a command, about `folder` when it is not about the open one.
pub(crate) fn perform(id: CommandId, folder: Option<FolderId>) {
    if folder.is_none() && hub::opens_first(id) {
        tracing::debug!(command = id.id(), "a command that waits for its message");
        return;
    }
    let Some(does) = acting::with(|acting| does(id, folder, acting)) else {
        tracing::debug!(command = id.id(), "a command that cannot run now");
        return;
    };
    tracing::debug!(command = id.id(), "command");
    match does {
        Does::Window => hub::request(id.id()),
        Does::SyncNow => {
            send(Command::Mail(MailCommand::Refresh));
            send(Command::Calendar(CalendarCommand::Refresh));
        }
        Does::SwitchTab => hub::messages(super::messages::qobject::Messages::switch_tab),
        Does::GoToInbox => {
            hub::folders(super::folders::qobject::Folders::go_to_inbox);
            // The agenda may stand in the list's place.
            hub::request(CommandId::ShowMail.id());
        }
        Does::Step(step) => hub::step(step),
        Does::Zoom(step) => {
            let zoom = step.from(hub::settings().body_zoom);
            hub::change_setting(SettingChange::BodyZoom(zoom));
        }
        Does::Act(action) => act_on(None, action),
        Does::Core(command) => send(act(command)),
        Does::OpenWindow(message) => {
            hub::open_messages(move |windows| windows.open_message(message));
        }
        Does::MakeRule(message) => hub::rule_editor(move |editor| editor.like(message)),
        Does::GoOn(draft) => run(|desk| desk.go_on_here(draft)),
        Does::ViewSource(message) => {
            hub::message_source(move |source| source.open(message));
            hub::request(id.id());
        }
        Does::SaveAs(message, subject) => {
            hub::message_source(move |source| source.save(message, &subject));
        }
        Does::CopyToFolder => hub::request(COPY_TO_FOLDER),
        Does::UndoToast => hub::undo_toast(),
        Does::Favourite(folder, favourite) => {
            send(Command::Mail(MailCommand::SetFavourite {
                folder,
                favourite,
            }));
        }
        Does::Name(naming) => hub::name_folder(naming),
        Does::Answer(answer) => hub::reading_in_front(move |reading| reading.answer_shown(answer)),
        Does::ProposeTime => {
            hub::reading_in_front(super::reading::qobject::Reading::propose_shown);
        }
        Does::BlockPictures => {
            hub::reading_in_front(super::reading::qobject::Reading::block_all_pictures);
        }
        Does::ReadingPane => {
            let shown = hub::settings().reading_pane_shown;
            hub::change_setting(SettingChange::ReadingPaneShown(!shown));
        }
        // The palette is the keyboard's.
        Does::SharedCalendar => hub::shared_calendar(|shared| shared.begin(None, true)),
        Does::Theme(theme) => hub::change_setting(SettingChange::Theme(theme)),
        Does::Write(account) => run(|desk| desk.write(account)),
        Does::Respond(message, kind) => {
            let window = hub::front();
            run(|desk| desk.answer(message, kind, window));
        }
    }
}

/// Does something to the selected messages, or to those of `choice`.
pub(crate) fn act_on(choice: Option<Choice>, action: MailAction) {
    let selected = choice.is_none();
    let (messages, drafts) = acting::with(|acting| {
        let facts = choice
            .as_ref()
            .map_or(acting.facts(), |choice| &choice.known);
        (facts.messages > 0, facts.drafts_here.clone())
    });
    let selection = match choice {
        Some(choice) => choice.selection,
        None => acting::with(|acting| {
            let selection = acting.selection();
            if selection.is_some() {
                acting.did(&action);
            }
            selection
        }),
    };
    let Some(selection) = selection else {
        return;
    };
    let takes_out =
        selected && acting::with(|acting| takes_out(&action, acting)) && !asks_first(&action);
    if action == MailAction::Delete && !drafts.is_empty() {
        // Before the messages, whose toast then waits for theirs.
        run(|desk| desk.throw_away(drafts, messages));
    }
    if messages {
        send(act(ActionCommand::Act { selection, action }));
        if selected && !takes_out {
            hub::ask_about_selection();
        }
    }
    if takes_out && let Some(message) = hub::front() {
        // Its window goes with it.
        hub::open_messages(move |windows| windows.close_message(message));
    } else if takes_out {
        hub::messages(super::messages::qobject::Messages::taken_out);
    }
    hub::acting_changed();
}

/// Whether the core asks before it does this: in Deleted Items "Delete" is for good.
fn asks_first(action: &MailAction) -> bool {
    *action == MailAction::Delete && acting::with(|acting| acting.situation().selected_in_trash)
}

impl qobject::Commands {
    /// What can run now is told where it changed.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let root = QModelIndex::default();
        for row in 0..self.rows.len() {
            let Held { id, keys, .. } = self.rows[row];
            let ready = acting::with(|acting| key_ready(id, keys, acting));
            if self.rows[row].ready != ready {
                self.as_mut().rust_mut().rows[row].ready = ready;
                let at = self.index(qt_index(row), 0, &root);
                self.as_mut().data_changed(&at, &at, &QVector::default());
            }
        }
    }

    fn keys_of(&self, command_id: &QString) -> QString {
        find(&command_id.to_string())
            .and_then(|command| command.own_keys().first())
            .map_or_else(QString::default, |keys| QString::from(*keys))
    }

    pub(crate) fn run(self: Pin<&mut Self>, command_id: &QString) {
        let id = command_id.to_string();
        // Two things only the window knows.
        if id == SELECT_MESSAGES {
            hub::messages(|messages| messages.set_selecting(true));
        } else if id == SNOOZE_DATE {
            self.requested(QString::from(SNOOZE_DATE));
        } else if let Some(command) = find(&id) {
            perform(command.id, None);
        } else {
            tracing::warn!("a command that does not exist was asked for");
        }
    }

    /// The window does this.
    pub(crate) fn request(self: Pin<&mut Self>, id: &str) {
        self.requested(QString::from(id));
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = usize::try_from(index.row()).ok();
        let Some(row) = row.and_then(|row| self.rows.get(row)) else {
            return QVariant::default();
        };
        match role - FIRST_ROLE {
            0 => QVariant::from(&QString::from(row.id.id())),
            1 => QVariant::from(&QString::from(row.keys)),
            2 => QVariant::from(&row.ready),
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
