//! `Recipients`: the QML list model of one field of a draft: To, Cc or Bcc (ARCHITECTURE §9.7).

use core::pin::Pin;
use std::fmt::Write as _;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use my_mail_core::contacts::ContactGroupId;
use my_mail_core::writing::{ComposeId, Field, RecipientEntry};

use super::compose::{draft_of, run};
use super::draft_protection_view::Mark;
use super::hub;
use super::reading_text::clean;
use super::row_steps::{FIRST_ROLE, qt_index, replay, role_names, steps};
use super::values::{ToQt, text};
use super::writing_desk::{self as desk, Desk};
use super::writing_text::{entry_label, entry_text, field, spoken_entry};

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
        #[qproperty(QString, draft_id, READ, WRITE = put_draft_id, NOTIFY)]
        #[qproperty(QString, field, READ, WRITE = put_field, NOTIFY)]
        #[qproperty(i32, count, READ, NOTIFY)]
        #[qproperty(QVariant, menu, READ, NOTIFY)]
        type Recipients = super::RecipientsRust;

        /// Which draft it is.
        fn put_draft_id(self: Pin<&mut Recipients>, id: QString);

        /// Which field: `to`, `cc` or `bcc`.
        fn put_field(self: Pin<&mut Recipients>, field: QString);

        /// Takes the whole entries out of what is typed or pasted, and gives back the rest.
        #[qinvokable]
        fn typed(self: Pin<&mut Recipients>, text: &QString) -> QString;

        /// Takes all of what is typed.
        #[qinvokable]
        fn commit(self: Pin<&mut Recipients>, text: &QString);

        /// Removes a recipient.
        #[qinvokable]
        fn remove_row(self: Pin<&mut Recipients>, row: i32);

        /// Removes a recipient and gives it as text, to be edited.
        #[qinvokable]
        fn take_back(self: Pin<&mut Recipients>, row: i32) -> QString;

        /// Makes `menu` say what can be done with the group of a row.
        #[qinvokable]
        fn open_menu(self: Pin<&mut Recipients>, row: i32);

        /// Does one of these with it.
        #[qinvokable]
        fn run_menu(self: Pin<&mut Recipients>, command: &QString);

        /// The people of that group are to be shown under its chip: the draft's `ChipPeople` has them.
        #[qsignal]
        fn people_requested(self: Pin<&mut Recipients>);
    }

    unsafe extern "RustQt" {
        #[inherit]
        #[cxx_name = "beginInsertRows"]
        unsafe fn begin_insert_rows(
            self: Pin<&mut Recipients>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endInsertRows"]
        unsafe fn end_insert_rows(self: Pin<&mut Recipients>);
        #[inherit]
        #[cxx_name = "beginRemoveRows"]
        unsafe fn begin_remove_rows(
            self: Pin<&mut Recipients>,
            parent: &QModelIndex,
            first: i32,
            last: i32,
        );
        #[inherit]
        #[cxx_name = "endRemoveRows"]
        unsafe fn end_remove_rows(self: Pin<&mut Recipients>);
        #[inherit]
        #[qsignal]
        #[cxx_name = "dataChanged"]
        fn data_changed(
            self: Pin<&mut Recipients>,
            top_left: &QModelIndex,
            bottom_right: &QModelIndex,
            roles: &QVector_i32,
        );
        #[inherit]
        fn index(self: &Recipients, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
    }

    unsafe extern "RustQt" {
        #[qinvokable]
        #[cxx_override]
        fn data(self: &Recipients, index: &QModelIndex, role: i32) -> QVariant;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "roleNames"]
        fn role_names(self: &Recipients) -> QHash_i32_QByteArray;

        #[qinvokable]
        #[cxx_override]
        #[cxx_name = "rowCount"]
        fn row_count(self: &Recipients, parent: &QModelIndex) -> i32;
    }

    impl cxx_qt::Threading for Recipients {}
    impl cxx_qt::Initialize for Recipients {}
}

const ROLES: [&str; 6] = [
    "name",
    "address",
    "invalid",
    "spokenName",
    "readable",
    "isGroup",
];

/// A chip.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Chip {
    entry: RecipientEntry,
    mark: Mark,
    /// Of a group: which of how many chips it is, which is said with it.
    place: Option<(usize, usize)>,
}

impl Chip {
    /// All of a field.
    fn all(entries: Vec<(RecipientEntry, Mark)>) -> Vec<Self> {
        let count = entries.len();
        let chip = |(at, (entry, mark)): (usize, (RecipientEntry, Mark))| Self {
            place: matches!(entry, RecipientEntry::Group(_)).then_some((at + 1, count)),
            entry,
            mark,
        };
        entries.into_iter().enumerate().map(chip).collect()
    }

    /// Which one it is, however it changes.
    fn key(&self) -> String {
        match &self.entry {
            RecipientEntry::Group(group) => format!("group {}", group.id()),
            entry => entry_text(entry),
        }
    }

    fn spoken(&self) -> String {
        let mut said = spoken_entry(&self.entry);
        if let Some((at, count)) = self.place {
            let _ = write!(said, ", chip {at} of {count}");
        }
        said.push_str(match &self.entry {
            RecipientEntry::Group(_) => self.mark.spoken_of_all(),
            _ => self.mark.spoken(),
        });
        said
    }
}

/// The Rust side of `Recipients`.
#[derive(Default)]
pub struct RecipientsRust {
    draft_id: QString,
    field: QString,
    count: i32,
    of: Option<(ComposeId, Field)>,
    rows: Vec<Chip>,
    menu: QVariant,
    /// Whose menu it is.
    chosen: Option<ContactGroupId>,
}

impl cxx_qt::Initialize for qobject::Recipients {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_recipients(self.qt_thread());
    }
}

impl qobject::Recipients {
    fn put_draft_id(mut self: Pin<&mut Self>, id: QString) {
        if self.draft_id != id {
            self.as_mut().rust_mut().draft_id = id;
            self.as_mut().draft_id_changed();
            self.find();
        }
    }

    fn put_field(mut self: Pin<&mut Self>, field: QString) {
        if self.field != field {
            self.as_mut().rust_mut().field = field;
            self.as_mut().field_changed();
            self.find();
        }
    }

    fn find(mut self: Pin<&mut Self>) {
        let of = draft_of(&self.draft_id).zip(field(&self.field.to_string()));
        self.as_mut().rust_mut().of = of;
        self.refresh();
    }

    /// Shows the people the desk has now; those of a closed draft stay as they are.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let next = self
            .of
            .and_then(|(id, field)| desk::with(|desk| desk.entries(id, field)));
        if let Some(next) = next {
            let next = Chip::all(next);
            let steps = steps(&self.rows, &next, Chip::key);
            replay!(self, steps);
            let count = qt_index(self.rows.len());
            if self.count != count {
                self.as_mut().rust_mut().count = count;
                self.as_mut().count_changed();
            }
        }
    }

    /// Lets the desk do something with the field, and shows it here at once: the keys go on from it.
    fn change<R: Default>(
        self: Pin<&mut Self>,
        call: impl FnOnce(&mut Desk, ComposeId, Field) -> R,
    ) -> R {
        let Some((id, field)) = self.of else {
            return R::default();
        };
        let result = run(|desk| call(desk, id, field));
        self.refresh();
        result
    }

    fn typed(self: Pin<&mut Self>, text: &QString) -> QString {
        let text = text.to_string();
        QString::from(&self.change(|desk, id, field| desk.typed(id, field, &text)))
    }

    fn commit(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.change(|desk, id, field| desk.add(id, field, &text));
    }

    fn remove_row(self: Pin<&mut Self>, row: i32) {
        self.take_back(row);
    }

    fn take_back(self: Pin<&mut Self>, row: i32) -> QString {
        let Ok(row) = usize::try_from(row) else {
            return QString::default();
        };
        QString::from(&self.change(|desk, id, field| desk.remove(id, field, row)))
    }

    fn open_menu(mut self: Pin<&mut Self>, row: i32) {
        let found = self.of.zip(usize::try_from(row).ok());
        let found =
            found.and_then(|((id, field), row)| desk::with(|desk| desk.group_menu(id, field, row)));
        let (chosen, menu) = found.unzip();
        self.as_mut().rust_mut().chosen = chosen;
        self.as_mut().rust_mut().menu = menu.unwrap_or_default().to_qt();
        self.menu_changed();
    }

    fn run_menu(self: Pin<&mut Self>, command: &QString) {
        let Some(group) = self.chosen else {
            return;
        };
        let command = command.to_string();
        let thread = self.qt_thread();
        if self.change(|desk, id, field| desk.run_group(id, field, group, &command)) {
            // Once `ChipPeople` has them, which hears of it after this call.
            let shown = thread.queue(Self::people_requested);
            if shown.is_err() {
                tracing::debug!("the window is closing");
            }
        }
    }

    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let row = usize::try_from(index.row()).ok();
        let Some(chip) = row.and_then(|row| self.rows.get(row)) else {
            return QVariant::default();
        };
        let person = chip.entry.recipient();
        match role - FIRST_ROLE {
            0 => text(&entry_label(&chip.entry)),
            1 => text(&person.map_or_else(String::new, |person| clean(person.address().as_str()))),
            2 => QVariant::from(&matches!(chip.entry, RecipientEntry::Invalid(_))),
            3 => text(&chip.spoken()),
            4 => text(chip.mark.icon()),
            5 => QVariant::from(&matches!(chip.entry, RecipientEntry::Group(_))),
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

#[cfg(test)]
mod tests {
    use my_mail_core::writing::{RecipientGroup, RecipientList};

    use super::*;

    #[test]
    fn a_group_says_which_chip_it_is() {
        let id = ContactGroupId::from_raw(4).expect("a number");
        let mut list = RecipientList::new();
        list.add_text("ann@example.com, ben@example.com, nobody");
        let people: Vec<my_mail_core::Recipient> = list.recipients().cloned().collect();
        let group = RecipientGroup::new(id, "Platform team", people, Vec::new());
        list.push(group);
        let entries = list.entries().iter().cloned();
        let chips = Chip::all(entries.map(|entry| (entry, Mark::CanRead)).collect());
        let said: Vec<String> = chips.iter().map(Chip::spoken).collect();
        assert_eq!(
            said[0],
            format!("ann@example.com{}", Mark::CanRead.spoken())
        );
        assert_eq!(
            said[3],
            "Platform team, group of 2, chip 4 of 4, everybody can read this encrypted"
        );
        assert_eq!(entry_label(&chips[3].entry), "Platform team · 2");
        assert_eq!(chips[3].key(), "group 4");
        assert_eq!(chips[0].key(), "ann@example.com");
    }
}
