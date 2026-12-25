//! `CommandPalette`: the QML singleton list model of the command palette (ARCHITECTURE §9.6, DESIGN
//! §3.4). What it lists and does is worked out in `command_palette_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant, QVector,
};
use my_mail_core::commands::{CommandId, command};
use my_mail_core::{TimeZone, Timestamp};

use super::acting::{self, Acting};
use super::actions_text::act;
use super::command_palette_view::{CommandPaletteView, Does, Face, Line};
use super::commands::act_on;
use super::commands_view::SNOOZE_DATE;
use super::hub;
use super::sign_in::send;
use super::values::text;
use super::when::Calendar;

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
        #[qproperty(QString, placeholder, READ, NOTIFY)]
        #[qproperty(QString, chip, READ, NOTIFY)]
        #[qproperty(bool, can_go_back, READ, NOTIFY)]
        #[qproperty(QString, query, READ, NOTIFY)]
        #[qproperty(QString, empty_text, READ, NOTIFY)]
        #[qproperty(QString, enter_text, READ, NOTIFY)]
        #[qproperty(i32, marked_row, READ, NOTIFY)]
        #[qproperty(QString, marked_text, READ, NOTIFY)]
        #[qproperty(QString, step, READ, NOTIFY)]
        type CommandPalette = super::CommandPaletteRust;

        /// Starts.
        #[qinvokable]
        fn open(self: Pin<&mut CommandPalette>);

        /// It is not shown any more.
        #[qinvokable]
        fn close(self: Pin<&mut CommandPalette>);

        /// Shows what fits what is typed.
        #[qinvokable]
        fn search(self: Pin<&mut CommandPalette>, text: &QString);

        /// Moves the mark, over what can run.
        #[qinvokable]
        fn move_mark(self: Pin<&mut CommandPalette>, step: i32);

        /// Runs a line.
        #[qinvokable]
        fn run(self: Pin<&mut CommandPalette>, row: i32);

        /// One step back.
        #[qinvokable]
        fn back(self: Pin<&mut CommandPalette>);

        /// It is done: the palette closes.
        #[qsignal]
        fn finished(self: Pin<&mut CommandPalette>);

        /// The settings are to be shown, there.
        #[qsignal]
        fn setting_requested(self: Pin<&mut CommandPalette>, setting: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut CommandPalette>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut CommandPalette>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut CommandPalette>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &CommandPalette, row: i32, column: i32, parent: &QModelIndex)
        -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &CommandPalette, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &CommandPalette) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &CommandPalette, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for CommandPalette {}
    impl cxx_qt::Initialize for CommandPalette {}
}

const ROLES: [&str; 8] = [
    "heading",
    "icon",
    "name",
    "marks",
    "detail",
    "keys",
    "available",
    "spokenName",
];
const FIRST_ROLE: i32 = 256;

/// The Rust side of `CommandPalette`.
#[derive(Default)]
pub struct CommandPaletteRust {
    placeholder: QString,
    chip: QString,
    can_go_back: bool,
    query: QString,
    empty_text: QString,
    enter_text: QString,
    marked_row: i32,
    marked_text: QString,
    step: QString,
    rows: Vec<Line>,
    face: Face,
    view: CommandPaletteView,
}

impl cxx_qt::Initialize for qobject::CommandPalette {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_command_palette(self.qt_thread());
        acting::with(|acting| acting.settings = super::settings::places());
    }
}

impl qobject::CommandPalette {
    fn with<R>(
        mut self: Pin<&mut Self>,
        call: impl FnOnce(&mut CommandPaletteView, &mut Acting) -> R,
    ) -> R {
        let result = acting::with(|acting| call(&mut self.as_mut().rust_mut().view, acting));
        self.as_mut().show_rows();
        let face = self.view.face();
        self.show_face(&face);
        result
    }

    fn open(self: Pin<&mut Self>) {
        let theme = hub::settings().theme;
        self.with(|view, acting| view.open(theme, acting));
    }

    fn close(self: Pin<&mut Self>) {
        self.with(|view, _| *view = CommandPaletteView::default());
    }

    fn search(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        let now = Timestamp::now();
        let calendar = Calendar::system(now);
        self.with(|view, acting| view.search(&text, acting, &calendar, now, &TimeZone::system()));
    }

    fn move_mark(self: Pin<&mut Self>, step: i32) {
        self.with(|view, _| view.move_mark(step));
    }

    fn run(mut self: Pin<&mut Self>, row: i32) {
        let Ok(row) = usize::try_from(row) else {
            return;
        };
        let now = Timestamp::now();
        let calendar = Calendar::system(now);
        let does = self
            .as_mut()
            .with(|view, acting| view.run(row, acting, &calendar, now, &TimeZone::system()));
        let Some(does) = does else {
            return;
        };
        // It closes first: what the command opens takes the focus from where it was before.
        self.as_mut().finished();
        match does {
            Does::Run(id) => hub::run_command(command(id).id.id()),
            Does::Search(text) => {
                hub::search(move |search| search.set_text(&QString::from(&text)));
                hub::run_command(CommandId::Search.id());
            }
            Does::SnoozeDate => hub::run_command(SNOOZE_DATE),
            Does::Open(folder) => hub::go_to_folder(folder),
            Does::OpenLabel(label) => hub::go_to_label(label),
            Does::OpenAccount(account) => hub::go_to_account(account),
            Does::Act(action) => act_on(None, action),
            Does::Core(command) => send(act(command)),
            Does::Setting(setting) => self.setting_requested(QString::from(&setting)),
        }
    }

    fn back(self: Pin<&mut Self>) {
        self.with(|view, acting| view.back(acting));
    }

    /// Copies the view's words into the properties and tells of those that changed.
    fn show_face(mut self: Pin<&mut Self>, next: &Face) {
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        if before == *next {
            return;
        }
        if before.placeholder != next.placeholder {
            self.as_mut().rust_mut().placeholder = QString::from(next.placeholder);
            self.as_mut().placeholder_changed();
        }
        if before.chip != next.chip {
            self.as_mut().rust_mut().chip = QString::from(&*next.chip);
            self.as_mut().chip_changed();
        }
        if before.can_go_back != next.can_go_back {
            self.as_mut().rust_mut().can_go_back = next.can_go_back;
            self.as_mut().can_go_back_changed();
        }
        if before.query != next.query {
            self.as_mut().rust_mut().query = QString::from(&*next.query);
            self.as_mut().query_changed();
        }
        if before.empty_text != next.empty_text {
            self.as_mut().rust_mut().empty_text = QString::from(&*next.empty_text);
            self.as_mut().empty_text_changed();
        }
        if before.enter_text != next.enter_text {
            self.as_mut().rust_mut().enter_text = QString::from(next.enter_text);
            self.as_mut().enter_text_changed();
        }
        if before.marked_row != next.marked_row {
            self.as_mut().rust_mut().marked_row = next.marked_row;
            self.as_mut().marked_row_changed();
        }
        if before.marked_text != next.marked_text {
            self.as_mut().rust_mut().marked_text = QString::from(&*next.marked_text);
            self.as_mut().marked_text_changed();
        }
        if before.step != next.step {
            self.as_mut().rust_mut().step = QString::from(next.step);
            self.as_mut().step_changed();
        }
    }

    /// Shows the rows as they are now. As many as before are the same ones, said anew.
    fn show_rows(mut self: Pin<&mut Self>) {
        let new = self.view.lines().to_vec();
        if new == self.rows {
            return;
        }
        let root = QModelIndex::default();
        if new.len() == self.rows.len() {
            self.as_mut().rust_mut().rows = new;
            let last = i32::try_from(self.rows.len()).unwrap_or(i32::MAX) - 1;
            let first = self.index(0, 0, &root);
            let last = self.index(last, 0, &root);
            self.data_changed(&first, &last, &QVector::default());
            return;
        }
        // SAFETY: the two calls are paired around the change of the rows.
        unsafe {
            self.as_mut().begin_reset_model();
            self.as_mut().rust_mut().rows = new;
            self.end_reset_model();
        }
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = usize::try_from(index.row()).ok();
        let Some(row) = row.and_then(|row| self.rows.get(row)) else {
            return QVariant::default();
        };
        match role - FIRST_ROLE {
            0 => text(&row.heading),
            1 => text(row.icon),
            2 => text(&row.name),
            3 => text(&row.marks),
            4 => text(&row.detail),
            5 => text(row.keys),
            6 => QVariant::from(&row.available),
            7 => text(&row.spoken_name),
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
            i32::try_from(self.rows.len()).unwrap_or(i32::MAX)
        }
    }
}
