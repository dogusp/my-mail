//! `DraftProtection`: the QML object of the encryption of one mail being written (ARCHITECTURE §9.13). The words are worked out in
//! `draft_protection_view.rs`; what is so is kept with the mail in `writing_desk.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::writing::{ComposeId, TypedPassphrase};
use my_mail_core::{Timestamp, TypedPassword};

use super::compose::{draft_of, run};
use super::draft_protection_view::{Act, Face, Said, mode_of};
use super::hub;
use super::values::{ToQt, list, object, show_face, text};
use super::when::Calendar;
use super::writing_desk::{self as desk, Desk};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, draft_id, READ, WRITE = put_draft_id, NOTIFY)]
        #[qproperty(bool, can, READ, NOTIFY)]
        #[qproperty(QString, mode, READ, NOTIFY)]
        #[qproperty(bool, signs, READ, NOTIFY)]
        #[qproperty(bool, always, READ, NOTIFY)]
        #[qproperty(bool, can_always, READ, NOTIFY)]
        #[qproperty(QVariant, bar, READ, NOTIFY)]
        #[qproperty(QVariant, quote, READ, NOTIFY)]
        type DraftProtection = super::DraftProtectionRust;

        /// Which draft it is about.
        fn put_draft_id(self: Pin<&mut DraftProtection>, id: QString);

        /// How it goes out from now on: `none`, `signed` or `encrypted`.
        #[qinvokable]
        fn set_mode(self: &DraftProtection, mode: &QString);

        /// "Always encrypt to these people".
        #[qinvokable]
        fn set_always(self: &DraftProtection, on: bool);

        /// A button of the bar, or of the notice above the quote.
        #[qinvokable]
        fn act(self: Pin<&mut DraftProtection>, action: &QString);

        /// The passphrase of our key; `kept` until my-mail closes.
        #[qinvokable]
        fn unlock(self: &DraftProtection, passphrase: &QString, kept: bool);

        /// Send stopped: what the bar says has to be answered first.
        #[qsignal]
        fn bar_wanted(self: Pin<&mut DraftProtection>);

        /// Another part of the window, or the main window, has to help: `files`, `settings`, `find` for the key of this person, or
        /// `compare` for the one that is called `key`.
        #[qsignal]
        fn help_wanted(
            self: Pin<&mut DraftProtection>,
            what: QString,
            address: QString,
            name: QString,
            key: QString,
        );
    }

    impl cxx_qt::Threading for DraftProtection {}
    impl cxx_qt::Initialize for DraftProtection {}
}

/// The Rust side of `DraftProtection`.
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub struct DraftProtectionRust {
    draft_id: QString,
    can: bool,
    mode: QString,
    signs: bool,
    always: bool,
    can_always: bool,
    bar: QVariant,
    quote: QVariant,
    of: Option<ComposeId>,
    face: Face,
}

impl Default for DraftProtectionRust {
    fn default() -> Self {
        let face = Face {
            mode: "none",
            ..Face::default()
        };
        Self {
            draft_id: QString::default(),
            can: false,
            mode: face.mode.to_qt(),
            signs: false,
            always: false,
            can_always: false,
            bar: face.bar.to_qt(),
            quote: face.quote.to_qt(),
            of: None,
            face,
        }
    }
}

impl ToQt for Said {
    type Qt = QVariant;

    /// Every part is there always, so what shows it keeps its place.
    fn to_qt(&self) -> QVariant {
        let actions = self
            .actions
            .iter()
            .map(|(act, words)| object([("action", text(act.name())), ("text", text(words))]));
        object([
            ("icon", text(self.icon)),
            (
                "tone",
                text(if self.icon == "warning" {
                    "warning"
                } else {
                    ""
                }),
            ),
            ("title", text(&self.title)),
            ("text", text(&self.text)),
            ("actions", list(actions)),
            ("dismiss", text(self.dismiss)),
            ("asks", QVariant::from(&self.asks)),
            ("busy", QVariant::from(&self.busy)),
            ("piece", text(&self.piece)),
            ("problem", text(self.problem)),
        ])
    }
}

impl cxx_qt::Initialize for qobject::DraftProtection {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_draft_protection(self.qt_thread());
    }
}

impl qobject::DraftProtection {
    fn put_draft_id(mut self: Pin<&mut Self>, id: QString) {
        if self.draft_id == id {
            return;
        }
        self.as_mut().rust_mut().of = draft_of(&id);
        self.as_mut().rust_mut().draft_id = id;
        self.as_mut().draft_id_changed();
        self.refresh();
    }

    /// What is written changed. That of a mail that is closed stays as it was.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let calendar = Calendar::system(Timestamp::now());
        let next = self
            .of
            .and_then(|id| desk::with(|desk| desk.protection(id, &calendar)));
        let Some(next) = next else {
            return;
        };
        show_face!(self, next, {
            can => can_changed,
            mode => mode_changed,
            signs => signs_changed,
            always => always_changed,
            can_always => can_always_changed,
            bar => bar_changed,
            quote => quote_changed,
        });
    }

    /// Send stopped at the bar of this mail.
    pub(crate) fn stopped(self: Pin<&mut Self>, id: ComposeId) {
        if self.of == Some(id) {
            self.bar_wanted();
        }
    }

    fn change<R: Default>(&self, call: impl FnOnce(&mut Desk, ComposeId) -> R) -> R {
        self.of
            .map_or_else(R::default, |id| run(|desk| call(desk, id)))
    }

    fn set_mode(&self, mode: &QString) {
        if let Some(mode) = mode_of(&mode.to_string()) {
            self.change(|desk, id| desk.protect(id, mode));
        }
    }

    fn set_always(&self, on: bool) {
        self.change(|desk, id| desk.always_encrypt(id, on));
    }

    fn act(self: Pin<&mut Self>, action: &QString) {
        let Some(act) = Act::of(&action.to_string()) else {
            return;
        };
        let help = self.change(|desk, id| desk.act(id, act));
        let (address, name, key) = help.map_or_else(Default::default, |help| {
            (
                QString::from(help.person.address().as_str()),
                QString::from(help.person.name().as_str()),
                QString::from(help.key.as_deref().unwrap_or_default()),
            )
        });
        if matches!(act, Act::Find | Act::Compare | Act::Files | Act::Settings) {
            self.help_wanted(QString::from(act.name()), address, name, key);
        }
    }

    fn unlock(&self, passphrase: &QString, kept: bool) {
        let words = TypedPassword::new(passphrase.to_string());
        if !words.is_empty() {
            let words = TypedPassphrase::new(words, kept);
            self.change(|desk, id| desk.unlock(id, Some(words)));
        }
    }
}
