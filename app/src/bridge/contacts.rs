//! `Contacts`: the QML singleton list model of the contacts in the middle (DESIGN §3.37). What it shows is worked out in
//! `contacts_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant, QVector};
use my_mail_core::contacts::{ContactId, ContactsEvent};

use super::acting;
use super::contacts_doing::{Does, carry_out, hear};
use super::contacts_rows::Rows;
use super::contacts_view::{ContactsView, Face, Line, Spot};
use super::hub;
use super::values::{FIRST_ROLE, role_names, show_face, text};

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
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, page_title, READ, NOTIFY)]
        #[qproperty(QString, page_text, READ, NOTIFY)]
        #[qproperty(QString, page_action, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, count_text, READ, NOTIFY)]
        #[qproperty(QVariant, sorts, READ, NOTIFY)]
        #[qproperty(i32, current_row, READ, NOTIFY)]
        #[qproperty(bool, selecting, READ, NOTIFY)]
        #[qproperty(i32, marked_count, READ, NOTIFY)]
        #[qproperty(QString, marked_text, READ, NOTIFY)]
        #[qproperty(bool, everything, READ, NOTIFY)]
        #[qproperty(QString, select_all_text, READ, NOTIFY)]
        #[qproperty(QString, search_text, READ, NOTIFY)]
        #[qproperty(QVariant, banner, READ, NOTIFY)]
        #[qproperty(QVariant, menu, READ, NOTIFY)]
        type Contacts = super::ContactsRust;

        /// The contacts are on the screen, or are not.
        #[qinvokable]
        fn set_shown(self: Pin<&mut Contacts>, shown: bool);

        /// These rows are in sight, or close to it.
        #[qinvokable]
        fn wants(self: Pin<&mut Contacts>, first: i32, last: i32);

        /// Chooses somebody, or a group a search found.
        #[qinvokable]
        fn choose(self: Pin<&mut Contacts>, row: i32);

        /// The next one, or the one before; headings are passed over.
        #[qinvokable]
        #[cxx_name = "move"]
        fn move_by(self: Pin<&mut Contacts>, step: i32);

        /// To the `first` or the `last` one.
        #[qinvokable]
        fn move_to(self: Pin<&mut Contacts>, what: &QString);

        /// Ticks one more, beside those before.
        #[qinvokable]
        fn extend(self: Pin<&mut Contacts>, step: i32);

        /// To the first one under a letter; `false` for what is none.
        #[qinvokable]
        fn go_to_letter(self: Pin<&mut Contacts>, text: &QString) -> bool;

        /// By first or by last name.
        #[qinvokable]
        fn set_sort(self: Pin<&mut Contacts>, id: &QString);

        /// Searches among all of them; an empty text ends it.
        #[qinvokable]
        fn search(self: Pin<&mut Contacts>, text: &QString);

        /// Asks the company's directory, which hears nothing before.
        #[qinvokable]
        fn ask_directory(self: Pin<&mut Contacts>, text: &QString);

        /// The star.
        #[qinvokable]
        fn toggle_favourite(self: Pin<&mut Contacts>, row: i32);

        /// Several are to be ticked, or no more.
        #[qinvokable]
        fn set_selecting(self: Pin<&mut Contacts>, on: bool);

        /// Ticks one, or takes the tick away.
        #[qinvokable]
        fn toggle(self: Pin<&mut Contacts>, row: i32);

        /// Ticks from where the last one was to this one.
        #[qinvokable]
        fn toggle_to(self: Pin<&mut Contacts>, row: i32);

        /// Ticks everybody, or nobody.
        #[qinvokable]
        fn toggle_all(self: Pin<&mut Contacts>);

        /// Fills the menu of a row; -1 is about those ticked.
        #[qinvokable]
        fn open_menu(self: Pin<&mut Contacts>, row: i32);

        /// Does what the menu offers.
        #[qinvokable]
        fn run_menu(self: Pin<&mut Contacts>, command: &QString);

        /// Deletes those ticked, or the chosen one.
        #[qinvokable]
        fn delete_chosen(self: Pin<&mut Contacts>);

        /// The button of the page that stands in the list's place.
        #[qinvokable]
        fn page_acted(self: Pin<&mut Contacts>);

        /// A button of the bar over the list.
        #[qinvokable]
        fn banner_acted(self: Pin<&mut Contacts>, id: &QString);

        /// This row is to come into sight.
        #[qsignal]
        fn reveal_requested(self: Pin<&mut Contacts>, row: i32);

        /// Words for screen readers.
        #[qsignal]
        fn announcement(self: Pin<&mut Contacts>, text: QString);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Contacts>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Contacts>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Contacts>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Contacts>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Contacts>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Contacts, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Contacts, index: &QModelIndex, role: i32) -> QVariant;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Contacts) -> QHash_i32_QByteArray;
        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Contacts, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Contacts {}
    impl cxx_qt::Initialize for Contacts {}
}

const ROLES: [&str; 16] = [
    "piece",
    "isHere",
    "letter",
    "contactKey",
    "initials",
    "name",
    "secondLine",
    "favourite",
    "starNote",
    "sign",
    "marked",
    "nameMarks",
    "secondMarks",
    "spokenName",
    "noticeText",
    "noticeIcon",
];

/// The Rust side of `Contacts`.
#[derive(Default)]
pub struct ContactsRust {
    state: QString,
    page_title: QString,
    page_text: QString,
    page_action: QString,
    title: QString,
    count_text: QString,
    sorts: QVariant,
    current_row: i32,
    selecting: bool,
    marked_count: i32,
    marked_text: QString,
    everything: bool,
    select_all_text: QString,
    search_text: QString,
    banner: QVariant,
    menu: QVariant,
    rows: Rows,
    face: Face,
    /// What the status bar was told last.
    status: Option<(String, u32)>,
    /// What the debug log was told last.
    told: (String, u32, usize, i32, i32),
    view: ContactsView,
}

impl cxx_qt::Initialize for qobject::Contacts {
    fn initialize(mut self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_contacts(thread.clone());
        hear(
            "Contacts",
            |event| {
                matches!(
                    event,
                    ContactsEvent::Pane(_)
                        | ContactsEvent::Listed(_)
                        | ContactsEvent::At { .. }
                        | ContactsEvent::Directory { .. }
                )
            },
            move |event| {
                thread
                    .queue(move |object| object.with(|view| view.apply(&event)))
                    .is_ok()
            },
        );
        // Empty, not undefined: only what differs is given to Qt after this.
        let mut object = self.as_mut().rust_mut();
        let first = Face::default();
        object.sorts = super::values::ToQt::to_qt(&first.sorts);
        object.banner = super::values::ToQt::to_qt(&first.banner);
        object.menu = super::values::ToQt::to_qt(&first.menu);
        self.refresh();
    }
}

/// What a row says of a role.
fn cell(row: &Line, role: &str) -> QVariant {
    match role {
        "piece" => text(row.piece),
        "isHere" => QVariant::from(&row.is_here),
        "letter" => text(&row.letter),
        "contactKey" => text(&row.key),
        "initials" => text(&row.initials),
        "name" => text(&row.name),
        "secondLine" => text(&row.second),
        "favourite" => QVariant::from(&row.favourite),
        "starNote" => text(row.star_note),
        "sign" => text(row.sign),
        "marked" => QVariant::from(&row.marked),
        "nameMarks" => text(&row.name_marks),
        "secondMarks" => text(&row.second_marks),
        "spokenName" => text(&row.spoken),
        "noticeText" => text(&row.notice),
        "noticeIcon" => text(row.notice_icon),
        _ => QVariant::default(),
    }
}

/// The model. `list_model!` holds every row in full, which is too much for a long list: here most rows are a number ([`Rows`]).
impl qobject::Contacts {
    /// Shows `next`: first who comes and goes, then what is said of them, so that a long list keeps its place.
    fn show_rows(mut self: Pin<&mut Self>, next: Rows) {
        let root = QModelIndex::default();
        let place = |row: u32| i32::try_from(row).unwrap_or(i32::MAX);
        let change = self.rows.change(&next);
        let last = |count: u32| place(change.at + count - 1);
        // As many go as come: they are other rows in the same places.
        if change.gone != change.come {
            if change.gone > 0 {
                let rows = self.rows.without(change);
                // SAFETY: the range is not empty, and exactly those rows go between the calls.
                unsafe {
                    self.as_mut()
                        .begin_remove_rows(&root, place(change.at), last(change.gone));
                    self.as_mut().rust_mut().rows = rows;
                    self.as_mut().end_remove_rows();
                }
            }
            if change.come > 0 {
                let rows = self.rows.with(change, &next);
                // SAFETY: the same, for the rows that come.
                unsafe {
                    self.as_mut()
                        .begin_insert_rows(&root, place(change.at), last(change.come));
                    self.as_mut().rust_mut().rows = rows;
                    self.as_mut().end_insert_rows();
                }
            }
        }
        let differing = self.rows.differing(&next, change);
        self.as_mut().rust_mut().rows = next;
        for (first, last) in differing {
            let first = self.index(place(first), 0, &root);
            let last = self.index(place(last), 0, &root);
            self.as_mut()
                .data_changed(&first, &last, &QVector::default());
        }
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = u32::try_from(index.row()).ok();
        let role = usize::try_from(role - FIRST_ROLE).ok();
        let role = role.and_then(|role| ROLES.get(role).copied());
        let read = |(row, role)| self.rows.read(row, |line| cell(line, role));
        row.zip(role).and_then(read).unwrap_or_default()
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        role_names(&ROLES)
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() {
            0
        } else {
            i32::try_from(self.rows.count()).unwrap_or(i32::MAX)
        }
    }
}

impl qobject::Contacts {
    /// Lets the view logic do something, then shows what came of it and does what follows.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut ContactsView)) {
        call(&mut self.as_mut().rust_mut().view);
        self.as_mut().refresh();
        let effects = self.as_mut().rust_mut().view.take_effects();
        for does in effects {
            match does {
                Does::Reveal(row) => self.as_mut().reveal_requested(row),
                Does::Announce(text) => self.as_mut().announcement(QString::from(&text)),
                does => carry_out(does),
            }
        }
    }

    /// Shows the view as it is now, its rows before its words.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let sort = hub::settings().contact_sort;
        let (rows, face) = acting::with(|acting| {
            (
                self.view.rows(&acting.data),
                self.view.face(&acting.data, sort),
            )
        });
        self.as_mut().show_rows(rows);
        show_face!(self, face, {
            state => state_changed,
            page_title => page_title_changed,
            page_text => page_text_changed,
            page_action => page_action_changed,
            title => title_changed,
            count_text => count_text_changed,
            sorts => sorts_changed,
            current_row => current_row_changed,
            selecting => selecting_changed,
            marked_count => marked_count_changed,
            marked_text => marked_text_changed,
            everything => everything_changed,
            select_all_text => select_all_text_changed,
            search_text => search_text_changed,
            banner => banner_changed,
            menu => menu_changed,
        });
        let status = acting::with(|acting| self.view.status(&acting.data));
        if self.status != status {
            self.as_mut().rust_mut().status.clone_from(&status);
            hub::status(move |bar| bar.show_contacts(status));
        }
        let told = (
            self.state.to_string(),
            self.rows.count(),
            self.rows.built(),
            self.current_row,
            self.marked_count,
        );
        if self.told != told {
            tracing::debug!(
                state = told.0,
                rows = told.1,
                written = told.2,
                current = told.3,
                marked = told.4,
                "contacts shown"
            );
            self.as_mut().rust_mut().told = told;
        }
    }

    fn set_shown(self: Pin<&mut Self>, shown: bool) {
        self.with(|view| view.set_shown(shown));
        hub::set_contacts_shown(shown);
    }

    fn wants(self: Pin<&mut Self>, first: i32, last: i32) {
        self.with(|view| view.wants(first, last));
    }

    fn choose(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.choose(row));
    }

    fn move_by(self: Pin<&mut Self>, step: i32) {
        self.with(|view| view.step(step));
    }

    fn move_to(self: Pin<&mut Self>, what: &QString) {
        let what = what.to_string();
        self.with(|view| view.step_to(&what));
    }

    fn extend(self: Pin<&mut Self>, step: i32) {
        self.with(|view| view.extend(step));
    }

    fn go_to_letter(self: Pin<&mut Self>, text: &QString) -> bool {
        let text = text.to_string();
        let mut answer = false;
        self.with(|view| answer = view.go_to_letter(&text));
        answer
    }

    fn set_sort(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|view| view.set_sort(&id));
    }

    fn search(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.with(|view| view.search(&text));
    }

    fn ask_directory(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.with(|view| view.ask_directory(&text));
    }

    fn toggle_favourite(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.toggle_favourite(row));
    }

    fn set_selecting(self: Pin<&mut Self>, on: bool) {
        self.with(|view| view.set_selecting(on));
    }

    fn toggle(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.toggle(row));
    }

    fn toggle_to(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.toggle_to(row));
    }

    fn toggle_all(self: Pin<&mut Self>) {
        self.with(ContactsView::toggle_all);
    }

    fn open_menu(self: Pin<&mut Self>, row: i32) {
        self.with(|view| view.open_menu(row));
    }

    fn run_menu(self: Pin<&mut Self>, command: &QString) {
        let command = command.to_string();
        self.with(|view| view.run_menu(&command));
    }

    fn delete_chosen(self: Pin<&mut Self>) {
        self.with(ContactsView::delete_chosen);
    }

    fn page_acted(self: Pin<&mut Self>) {
        self.with(ContactsView::page_acted);
    }

    fn banner_acted(self: Pin<&mut Self>, id: &QString) {
        let id = id.to_string();
        self.with(|view| view.banner_acted(&id));
    }

    /// `Ctrl+.` and `Ctrl+Shift+.`: the next one, or the one before.
    pub(crate) fn step(self: Pin<&mut Self>, step: isize) {
        self.move_by(if step < 0 { -1 } else { 1 });
    }

    /// The left pane chose something.
    pub(crate) fn go_to(self: Pin<&mut Self>, spot: Spot) {
        self.with(|view| view.go_to(spot));
    }

    /// Somebody is to be seen.
    pub(crate) fn go_to_person(self: Pin<&mut Self>, contact: ContactId) {
        self.with(|view| view.go_to_person(contact));
    }
}
