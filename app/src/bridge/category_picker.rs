//! `CategoryPicker`: the QML singleton list model of the categories (ARCHITECTURE §9.6, DESIGN
//! §3.13). What it lists and does is worked out in `category_picker_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{
    QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant, QVector,
};
use my_mail_core::CategoryProblem;

use super::acting::{self, Acting};
use super::actions_text::act;
use super::category_picker_view::{CategoryPickerView, Face, Line};
use super::commands::act_on;
use super::folder_picker_view::Does;
use super::hub;
use super::label_rows::label_values;
use super::sign_in::send;
use super::values::{list, object, text};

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
        #[qproperty(bool, labels, READ, NOTIFY)]
        #[qproperty(bool, outlook, READ, NOTIFY)]
        #[qproperty(QString, manage_title, READ, NOTIFY)]
        #[qproperty(QString, new_name, READ, NOTIFY)]
        #[qproperty(QString, new_colour, READ, NOTIFY)]
        #[qproperty(QString, colour_text, READ, NOTIFY)]
        #[qproperty(QString, problem, READ, NOTIFY)]
        #[qproperty(QString, empty_text, READ, NOTIFY)]
        #[qproperty(QString, create_text, READ, NOTIFY)]
        #[qproperty(QString, create_action_text, READ, NOTIFY)]
        #[qproperty(i32, marked_row, READ, NOTIFY)]
        #[qproperty(QString, marked_text, READ, NOTIFY)]
        #[qproperty(QString, page, READ, NOTIFY)]
        #[qproperty(QVariant, colours, READ, CONSTANT)]
        #[qproperty(QString, new_place, READ, NOTIFY)]
        #[qproperty(QVariant, places, READ, NOTIFY)]
        #[qproperty(QString, places_empty, READ, NOTIFY)]
        type CategoryPicker = super::CategoryPickerRust;

        /// Starts for the selected messages.
        #[qinvokable]
        fn open(self: Pin<&mut CategoryPicker>);

        /// Starts for the list itself.
        #[qinvokable]
        fn manage(self: Pin<&mut CategoryPicker>);

        /// It is not shown any more.
        #[qinvokable]
        fn close(self: Pin<&mut CategoryPicker>);

        /// Shows the categories that fit what is typed.
        #[qinvokable]
        fn search(self: Pin<&mut CategoryPicker>, text: &QString);

        /// Moves the mark; two lines come after the last row.
        #[qinvokable]
        fn move_mark(self: Pin<&mut CategoryPicker>, step: i32);

        /// Puts a category on the messages, or takes it from them.
        #[qinvokable]
        fn toggle(self: Pin<&mut CategoryPicker>, row: i32);

        /// The step that names a new one.
        #[qinvokable]
        fn start_create(self: Pin<&mut CategoryPicker>);

        /// One step back.
        #[qinvokable]
        fn back(self: Pin<&mut CategoryPicker>);

        /// The colour of the new one.
        #[qinvokable]
        fn choose_colour(self: Pin<&mut CategoryPicker>, colour: &QString);

        /// Shows the labels a new one can go in that fit what is typed.
        #[qinvokable]
        fn find_place(self: Pin<&mut CategoryPicker>, text: &QString);

        /// The new label goes into this row of `places`.
        #[qinvokable]
        fn choose_place(self: Pin<&mut CategoryPicker>, row: i32);

        /// Makes the category.
        #[qinvokable]
        fn create(self: Pin<&mut CategoryPicker>, name: &QString);

        /// Another colour for a category.
        #[qinvokable]
        fn recolour(self: Pin<&mut CategoryPicker>, row: i32, colour: &QString);

        /// What is asked before the row's label is deleted, and what becomes of its messages: two lines. Empty for a category.
        #[qinvokable]
        fn delete_question(self: &CategoryPicker, row: i32) -> QString;

        /// Deletes a category; it can be undone.
        #[qinvokable]
        fn delete_category(self: Pin<&mut CategoryPicker>, row: i32);

        /// It was made: the picker closes.
        #[qsignal]
        fn finished(self: Pin<&mut CategoryPicker>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginResetModel"]
        unsafe fn begin_reset_model(self: Pin<&mut CategoryPicker>);
        #[inherit]
        #[cxx_name = "endResetModel"]
        unsafe fn end_reset_model(self: Pin<&mut CategoryPicker>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut CategoryPicker>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &CategoryPicker, row: i32, column: i32, parent: &QModelIndex)
        -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &CategoryPicker, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &CategoryPicker) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &CategoryPicker, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for CategoryPicker {}
    impl cxx_qt::Initialize for CategoryPicker {}
}

const ROLES: [&str; 8] = [
    "name",
    "colour",
    "box",
    "countText",
    "marks",
    "messagesText",
    "spokenName",
    "note",
];
const FIRST_ROLE: i32 = 256;

/// The Rust side of `CategoryPicker`.
pub struct CategoryPickerRust {
    labels: bool,
    outlook: bool,
    manage_title: QString,
    new_name: QString,
    new_colour: QString,
    colour_text: QString,
    problem: QString,
    empty_text: QString,
    create_text: QString,
    create_action_text: QString,
    marked_row: i32,
    marked_text: QString,
    page: QString,
    colours: QVariant,
    new_place: QString,
    places: QVariant,
    places_empty: QString,
    rows: Vec<Line>,
    face: Face,
    view: CategoryPickerView,
}

impl Default for CategoryPickerRust {
    fn default() -> Self {
        let colours = my_mail_core::CATEGORY_COLOURS
            .iter()
            .map(|(id, name, _)| object([("colour", text(id)), ("name", text(name))]));
        Self {
            labels: false,
            outlook: false,
            manage_title: QString::default(),
            new_name: QString::default(),
            new_colour: QString::default(),
            colour_text: QString::default(),
            problem: QString::default(),
            empty_text: QString::default(),
            create_text: QString::default(),
            create_action_text: QString::default(),
            marked_row: 0,
            marked_text: QString::default(),
            page: QString::default(),
            colours: list(colours),
            new_place: QString::default(),
            places: list([]),
            places_empty: QString::default(),
            rows: Vec::new(),
            face: Face::default(),
            view: CategoryPickerView::default(),
        }
    }
}

impl cxx_qt::Initialize for qobject::CategoryPicker {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_category_picker(self.qt_thread());
    }
}

impl qobject::CategoryPicker {
    fn with<R>(
        mut self: Pin<&mut Self>,
        call: impl FnOnce(&mut CategoryPickerView, &Acting) -> R,
    ) -> R {
        let result = acting::with(|acting| call(&mut self.as_mut().rust_mut().view, acting));
        self.as_mut().show_rows();
        let face = acting::with(|acting| self.view.face(acting));
        self.show_face(&face);
        result
    }

    /// The selection or the categories are others now.
    pub(crate) fn refresh(self: Pin<&mut Self>) {
        self.with(CategoryPickerView::fill);
    }

    fn open(self: Pin<&mut Self>) {
        self.with(|view, acting| view.open(false, acting));
    }

    fn manage(self: Pin<&mut Self>) {
        self.with(|view, acting| view.open(true, acting));
    }

    fn close(self: Pin<&mut Self>) {
        self.with(|view, _| *view = CategoryPickerView::default());
    }

    fn search(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.with(|view, acting| view.search(&text, acting));
    }

    fn move_mark(self: Pin<&mut Self>, step: i32) {
        self.with(|view, _| view.move_mark(step));
    }

    fn toggle(mut self: Pin<&mut Self>, row: i32) {
        let Ok(row) = usize::try_from(row) else {
            return;
        };
        if let Some(action) = self.as_mut().with(|view, _| view.toggle(row)) {
            act_on(None, action);
            self.refresh();
        }
    }

    fn start_create(self: Pin<&mut Self>) {
        self.with(CategoryPickerView::start_create);
    }

    fn back(self: Pin<&mut Self>) {
        self.with(CategoryPickerView::back);
    }

    fn choose_colour(self: Pin<&mut Self>, colour: &QString) {
        let colour = colour.to_string();
        self.with(|view, _| view.choose_colour(&colour));
    }

    fn find_place(self: Pin<&mut Self>, typed: &QString) {
        let typed = typed.to_string();
        self.with(|view, _| view.find_place(&typed));
    }

    fn choose_place(self: Pin<&mut Self>, row: i32) {
        if let Ok(row) = usize::try_from(row) {
            self.with(|view, acting| view.choose_place(row, acting));
        }
    }

    fn create(self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string();
        let request = acting::with(Acting::ask);
        // It closes when the core has made it.
        if let Some(Does::Send(command)) =
            self.with(|view, acting| view.create(&name, request, acting))
        {
            send(act(command));
        }
    }

    fn recolour(self: Pin<&mut Self>, row: i32, colour: &QString) {
        let row = usize::try_from(row).ok();
        if let Some(command) = row.and_then(|row| self.view.recolour(row, &colour.to_string())) {
            send(act(command));
        }
    }

    fn delete_category(self: Pin<&mut Self>, row: i32) {
        let row = usize::try_from(row).ok();
        if let Some(command) = row.and_then(|row| self.view.delete(row)) {
            send(act(command));
        }
    }

    fn delete_question(&self, row: i32) -> QString {
        let row = usize::try_from(row).ok();
        let words = row.and_then(|row| self.view.delete_question(row));
        QString::from(&*words.unwrap_or_default())
    }

    /// The core made the category, or says why not.
    pub(crate) fn answered(
        mut self: Pin<&mut Self>,
        request: u64,
        result: &Result<(), CategoryProblem>,
    ) {
        if self.as_mut().with(|view, _| view.answered(request, result)) {
            self.finished();
        }
    }

    /// Copies the view's words into the properties and tells of those that changed.
    fn show_face(mut self: Pin<&mut Self>, next: &Face) {
        let before = std::mem::replace(&mut self.as_mut().rust_mut().face, next.clone());
        if before == *next {
            return;
        }
        if before.labels != next.labels {
            self.as_mut().rust_mut().labels = next.labels;
            self.as_mut().labels_changed();
        }
        if before.outlook != next.outlook {
            self.as_mut().rust_mut().outlook = next.outlook;
            self.as_mut().outlook_changed();
        }
        if before.manage_title != next.manage_title {
            self.as_mut().rust_mut().manage_title = QString::from(&*next.manage_title);
            self.as_mut().manage_title_changed();
        }
        if before.new_name != next.new_name {
            self.as_mut().rust_mut().new_name = QString::from(&*next.new_name);
            self.as_mut().new_name_changed();
        }
        if before.new_colour != next.new_colour {
            self.as_mut().rust_mut().new_colour = QString::from(next.new_colour);
            self.as_mut().new_colour_changed();
        }
        if before.colour_text != next.colour_text {
            self.as_mut().rust_mut().colour_text = QString::from(&*next.colour_text);
            self.as_mut().colour_text_changed();
        }
        if before.problem != next.problem {
            self.as_mut().rust_mut().problem = QString::from(&*next.problem);
            self.as_mut().problem_changed();
        }
        if before.new_place != next.new_place {
            self.as_mut().rust_mut().new_place = QString::from(&*next.new_place);
            self.as_mut().new_place_changed();
        }
        if before.places != next.places {
            self.as_mut().rust_mut().places = label_values(&next.places);
            self.as_mut().places_changed();
        }
        if before.places_empty != next.places_empty {
            self.as_mut().rust_mut().places_empty = QString::from(&*next.places_empty);
            self.as_mut().places_empty_changed();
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
            0 => text(&row.name),
            1 => text(row.colour),
            2 => text(row.box_state),
            3 => text(&row.count_text),
            4 => text(&row.marks),
            5 => text(&row.messages_text),
            6 => text(&row.spoken_name),
            7 => text(row.note),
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
