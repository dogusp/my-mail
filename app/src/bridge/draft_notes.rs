//! `DraftNotes`: the QML object of what is said over the text of one mail being written (ARCHITECTURE
//! §9.13). The words are worked out in `draft_notes_view.rs`; the notes are kept in `writing_desk.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use my_mail_core::Timestamp;
use my_mail_core::writing::ComposeId;

use super::compose::{draft_of, run};
use super::draft_notes_view::Face;
use super::hub;
use super::values::show_face;
use super::when::Calendar;
use super::writing_desk::{self as desk, Desk};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, draft_id, READ, WRITE = put_draft_id, NOTIFY)]
        #[qproperty(QString, recovered_text, READ, NOTIFY)]
        #[qproperty(QString, other_version_text, READ, NOTIFY)]
        #[qproperty(QString, link_text, READ, NOTIFY)]
        type DraftNotes = super::DraftNotesRust;

        /// Which draft it is about.
        fn put_draft_id(self: Pin<&mut DraftNotes>, id: QString);

        /// That the text is from before my-mail stopped was read.
        #[qinvokable]
        fn dismiss_recovered(self: &DraftNotes);

        /// Opens what another device made of the draft.
        #[qinvokable]
        fn show_other_version(self: &DraftNotes);

        /// Keeps the draft as it is here, and deletes the other one.
        #[qinvokable]
        fn keep_this_version(self: &DraftNotes);

        /// That the link wanted to attach a file was read.
        #[qinvokable]
        fn dismiss_link(self: &DraftNotes);
    }

    impl cxx_qt::Threading for DraftNotes {}
    impl cxx_qt::Initialize for DraftNotes {}
}

/// The Rust side of `DraftNotes`.
#[derive(Default)]
pub struct DraftNotesRust {
    draft_id: QString,
    recovered_text: QString,
    other_version_text: QString,
    link_text: QString,
    of: Option<ComposeId>,
    face: Face,
}

impl cxx_qt::Initialize for qobject::DraftNotes {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_draft_notes(self.qt_thread());
    }
}

impl qobject::DraftNotes {
    fn put_draft_id(mut self: Pin<&mut Self>, id: QString) {
        if self.draft_id == id {
            return;
        }
        self.as_mut().rust_mut().of = draft_of(&id);
        self.as_mut().rust_mut().draft_id = id;
        self.as_mut().draft_id_changed();
        self.refresh();
    }

    /// What is said about the mails changed.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let notes = self.of.map(|id| desk::with(|desk| desk.notes(id)));
        let calendar = Calendar::system(Timestamp::now());
        let notes = notes.unwrap_or_default();
        let next = notes.face(&calendar);
        if self.face != next {
            tracing::debug!(
                recovered = notes.recovered.is_some(),
                other = notes.other.is_some(),
                link = notes.link,
                "draft notes shown"
            );
        }
        show_face!(self, next, {
            recovered_text => recovered_text_changed,
            other_version_text => other_version_text_changed,
            link_text => link_text_changed,
        });
    }

    fn change(&self, call: impl FnOnce(&mut Desk, ComposeId)) {
        if let Some(id) = self.of {
            run(|desk| call(desk, id));
        }
    }

    fn dismiss_recovered(&self) {
        self.change(|desk, id| desk.change_notes(id, |notes| notes.recovered = None));
    }

    fn show_other_version(&self) {
        self.change(Desk::show_other_version);
    }

    fn keep_this_version(&self) {
        self.change(Desk::keep_this_version);
    }

    fn dismiss_link(&self) {
        self.change(|desk, id| desk.change_notes(id, |notes| notes.link = false));
    }
}
