//! `FolderPicker`: the QML singleton list model for choosing a folder (ARCHITECTURE §9.6, DESIGN
//! §3.13). What it lists and does is worked out in `folder_picker_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant, QVector,
};
use my_mail_core::{FolderId, FolderProblem};

use super::acting::{self, Acting};
use super::actions_text::act;
use super::commands::act_on;
use super::folder_picker_view::{Does, Face, FolderPickerView, Line, Purpose};
use super::hub;
use super::sign_in::send;
use super::values::text;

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
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, new_name, READ, NOTIFY)]
        #[qproperty(QString, new_place, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        #[qproperty(QString, empty_text, READ, NOTIFY)]
        #[qproperty(QString, create_text, READ, NOTIFY)]
        #[qproperty(QString, create_action_text, READ, NOTIFY)]
        #[qproperty(bool, create_marked, READ, NOTIFY)]
        #[qproperty(i32, marked_row, READ, NOTIFY)]
        #[qproperty(QString, marked_text, READ, NOTIFY)]
        #[qproperty(QString, page, READ, NOTIFY)]
        type FolderPicker = super::FolderPickerRust;

        /// Starts: `move`, `go-to`, or `choose` for the rule editor.
        #[qinvokable]
        fn open(self: Pin<&mut FolderPicker>, purpose: &QString);

        /// It is not shown any more.
        #[qinvokable]
        fn close(self: Pin<&mut FolderPicker>);

        /// Shows the folders that fit what is typed.
        #[qinvokable]
        fn search(self: Pin<&mut FolderPicker>, text: &QString);

        /// Moves the mark.
        #[qinvokable]
        fn move_mark(self: Pin<&mut FolderPicker>, step: i32);

        /// Takes a row.
        #[qinvokable]
        fn choose(self: Pin<&mut FolderPicker>, row: i32);

        /// The step that names a new folder.
        #[qinvokable]
        fn start_create(self: Pin<&mut FolderPicker>);

        /// The step that says where the new folder goes.
        #[qinvokable]
        fn choose_place(self: Pin<&mut FolderPicker>);

        /// Makes the folder.
        #[qinvokable]
        fn create(self: Pin<&mut FolderPicker>, name: &QString);

        /// One step back.
        #[qinvokable]
        fn back(self: Pin<&mut FolderPicker>);

        /// It is done: the picker closes.
        #[qsignal]
        fn finished(self: Pin<&mut FolderPicker>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut FolderPicker>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut FolderPicker>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut FolderPicker>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &FolderPicker, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &FolderPicker, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &FolderPicker) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &FolderPicker, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for FolderPicker {}
    impl cxx_qt::Initialize for FolderPicker {}
}

const ROLES: [&str; 8] = [
    "heading",
    "name",
    "marks",
    "place",
    "depth",
    "spokenName",
    "label",
    "colour",
];
const FIRST_ROLE: i32 = 256;

/// The Rust side of `FolderPicker`.
#[derive(Default)]
pub struct FolderPickerRust {
    title: QString,
    new_name: QString,
    new_place: QString,
    problem: QString,
    empty_text: QString,
    create_text: QString,
    create_action_text: QString,
    create_marked: bool,
    marked_row: i32,
    marked_text: QString,
    page: QString,
    rows: Vec<Line>,
    face: Face,
    view: FolderPickerView,
}

impl cxx_qt::Initialize for qobject::FolderPicker {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_folder_picker(self.qt_thread());
    }
}

impl qobject::FolderPicker {
    fn with<R>(
        mut self: Pin<&mut Self>,
        call: impl FnOnce(&mut FolderPickerView, &Acting) -> R,
    ) -> R {
        let result = acting::with(|acting| call(&mut self.as_mut().rust_mut().view, acting));
        self.as_mut().show_rows();
        let face = acting::with(|acting| self.view.face(acting));
        self.show_face(&face);
        result
    }

    fn open(self: Pin<&mut Self>, purpose: &QString) {
        let purpose = match purpose.to_string().as_str() {
            "go-to" => Purpose::GoTo,
            "choose" => Purpose::Choose,
            "copy" => Purpose::Copy,
            _ => Purpose::Move,
        };
        self.with(|view, acting| view.open(purpose, acting));
    }

    fn close(self: Pin<&mut Self>) {
        self.with(|view, _| *view = FolderPickerView::default());
    }

    fn search(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.with(|view, acting| view.search(&text, acting));
    }

    fn move_mark(self: Pin<&mut Self>, step: i32) {
        self.with(|view, _| view.move_mark(step));
    }

    fn choose(mut self: Pin<&mut Self>, row: i32) {
        let Ok(row) = usize::try_from(row) else {
            return;
        };
        let does = self.as_mut().with(|view, acting| view.choose(row, acting));
        self.carry_out(does);
    }

    fn start_create(self: Pin<&mut Self>) {
        self.with(|view, _| view.start_create());
    }

    fn choose_place(self: Pin<&mut Self>) {
        self.with(FolderPickerView::choose_place);
    }

    fn create(mut self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string();
        let request = acting::with(Acting::ask);
        let does = self
            .as_mut()
            .with(|view, acting| view.create(&name, request, acting));
        self.carry_out(does);
    }

    fn back(self: Pin<&mut Self>) {
        self.with(FolderPickerView::back);
    }

    fn carry_out(self: Pin<&mut Self>, does: Option<Does>) {
        match does {
            None => {}
            Some(Does::Act(action)) => {
                act_on(None, action);
                self.finished();
            }
            Some(Does::Open(folder)) => {
                hub::go_to_folder(folder);
                self.finished();
            }
            Some(Does::Chosen(folder, name)) => {
                hub::rule_editor(move |editor| editor.folder_chosen(folder, &name));
                self.finished();
            }
            Some(Does::OpenLabel(label)) => {
                hub::go_to_label(label);
                self.finished();
            }
            Some(Does::Copy(file, folder)) => {
                hub::mail_files(move |files| files.bring(file, folder));
                // What becomes of it is said there.
                hub::notices(super::notices::qobject::Notices::show_main_window);
                self.finished();
            }
            // It closes when the core has made it.
            Some(Does::Send(command)) => send(act(command)),
        }
    }

    /// The core made the folder, or says why not.
    pub(crate) fn answered(
        mut self: Pin<&mut Self>,
        request: u64,
        result: &Result<FolderId, FolderProblem>,
    ) {
        match self.as_mut().with(|view, _| view.answered(request, result)) {
            (true, None) => self.finished(),
            (_, chosen) => self.carry_out(chosen),
        }
    }

    /// Copies the view's words into the properties and tells of those that changed.
    fn show_face(mut self: Pin<&mut Self>, next: &Face) {
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        if before == *next {
            return;
        }
        if before.title != next.title {
            self.as_mut().rust_mut().title = QString::from(next.title);
            self.as_mut().title_changed();
        }
        if before.new_name != next.new_name {
            self.as_mut().rust_mut().new_name = QString::from(&*next.new_name);
            self.as_mut().new_name_changed();
        }
        if before.new_place != next.new_place {
            self.as_mut().rust_mut().new_place = QString::from(&*next.new_place);
            self.as_mut().new_place_changed();
        }
        if before.problem != next.problem {
            self.as_mut().rust_mut().problem = QString::from(&*next.problem);
            self.as_mut().problem_changed();
        }
        if before.empty_text != next.empty_text {
            self.as_mut().rust_mut().empty_text = QString::from(&*next.empty_text);
            self.as_mut().empty_text_changed();
        }
        if before.create_text != next.create_text {
            self.as_mut().rust_mut().create_text = QString::from(&*next.create_text);
            self.as_mut().create_text_changed();
        }
        if before.create_action_text != next.create_action_text {
            self.as_mut().rust_mut().create_action_text = QString::from(next.create_action_text);
            self.as_mut().create_action_text_changed();
        }
        if before.create_marked != next.create_marked {
            self.as_mut().rust_mut().create_marked = next.create_marked;
            self.as_mut().create_marked_changed();
        }
        if before.marked_row != next.marked_row {
            self.as_mut().rust_mut().marked_row = next.marked_row;
            self.as_mut().marked_row_changed();
        }
        if before.marked_text != next.marked_text {
            self.as_mut().rust_mut().marked_text = QString::from(&*next.marked_text);
            self.as_mut().marked_text_changed();
        }
        if before.page != next.page {
            self.as_mut().rust_mut().page = QString::from(next.page);
            self.as_mut().page_changed();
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
            1 => text(&row.name),
            2 => text(&row.marks),
            3 => text(&row.place),
            4 => QVariant::from(&row.depth),
            5 => text(&row.spoken_name),
            6 => QVariant::from(&row.colour.is_some()),
            7 => text(row.colour.unwrap_or_default()),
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
