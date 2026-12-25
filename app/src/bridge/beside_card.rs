//! `BesideCard`: the QML singleton behind the cards about the calendar and the contacts beside a mail server (DESIGN §3.35),
//! and the toast that leads to them. What it shows is worked out in `beside_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::{AccountSummary, Beside, BesideKind, Event};

use super::accounts_view::name_of;
use super::acting;
use super::add_account::Buttons;
use super::adding_card::{Line, Word};
use super::beside_view::{self as view, BesideView, Effect, Form, Typed};
use super::consent::Press;
use super::desktop::ffi::copy_to_clipboard;
use super::hub;
use super::reading_view::{Notice, Offer};
use super::sign_in::send;
use super::values::{ToQt, object, show_face, text};
use crate::context;
use crate::dispatch::Delivery;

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
        #[qml_singleton]
        #[qproperty(bool, shown, READ, NOTIFY)]
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, sign, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, text, READ, NOTIFY)]
        #[qproperty(QVariant, words, READ, NOTIFY)]
        #[qproperty(QString, note, READ, NOTIFY)]
        #[qproperty(QString, busy_text, READ, NOTIFY)]
        #[qproperty(QString, details, READ, NOTIFY)]
        #[qproperty(QVariant, lines, READ, NOTIFY)]
        #[qproperty(QVariant, buttons, READ, NOTIFY)]
        #[qproperty(QVariant, links, READ, NOTIFY)]
        #[qproperty(QString, field_label, READ, NOTIFY)]
        #[qproperty(QString, field_problem, READ, NOTIFY)]
        #[qproperty(QString, user, READ, NOTIFY)]
        #[qproperty(QVariant, form, READ, NOTIFY)]
        #[qproperty(bool, can_go_back, READ, NOTIFY)]
        type BesideCard = super::BesideCardRust;

        /// A button or a link of the card, but not "Connect".
        #[qinvokable]
        fn press(self: Pin<&mut BesideCard>, action: &QString);

        /// "Connect" under the password.
        #[qinvokable]
        fn sign_in(self: Pin<&mut BesideCard>, user: &QString, password: &QString);

        /// "Connect" under the servers, for one of the two or for both at one server.
        #[qinvokable]
        fn connect_to(
            self: Pin<&mut BesideCard>,
            address: &QString,
            user: &QString,
            password: &QString,
        );

        /// The same with a server of their own for the contacts.
        #[qinvokable]
        fn connect_apart(
            self: Pin<&mut BesideCard>,
            address: &QString,
            user: &QString,
            password: &QString,
            contacts_address: &QString,
            contacts_user: &QString,
            contacts_password: &QString,
        );

        /// Back, and `Esc`.
        #[qinvokable]
        fn back(self: Pin<&mut BesideCard>);

        /// The dialog was closed. What is being tried goes on.
        #[qinvokable]
        fn close(self: Pin<&mut BesideCard>);

        /// Copies `details`.
        #[qinvokable]
        fn copy_details(self: &BesideCard);
    }

    impl cxx_qt::Threading for BesideCard {}
    impl cxx_qt::Initialize for BesideCard {}
}

/// Everything the properties show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Face {
    shown: bool,
    state: &'static str,
    sign: &'static str,
    title: String,
    text: String,
    words: Vec<Word>,
    note: String,
    busy_text: String,
    details: String,
    lines: Vec<Line>,
    buttons: Buttons,
    links: Buttons,
    field_label: String,
    field_problem: String,
    user: String,
    form: Form,
    can_go_back: bool,
}

impl From<view::Face> for Face {
    fn from(face: view::Face) -> Self {
        let card = face.card;
        Self {
            shown: face.shown,
            state: card.state,
            sign: card.sign,
            title: card.title,
            text: card.text,
            words: card.words,
            note: card.note,
            busy_text: card.busy,
            details: card.details,
            lines: card.lines,
            buttons: Buttons(card.buttons),
            links: Buttons(card.links),
            field_label: card.field_label,
            field_problem: card.field_problem,
            user: face.user,
            form: face.form,
            can_go_back: face.can_go_back,
        }
    }
}

impl ToQt for Form {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        object([
            ("label", text(self.label)),
            ("hasBoth", QVariant::from(&self.has_both)),
            ("address", text(&self.address)),
            ("user", text(&self.user)),
            ("problem", text(&self.problem)),
            ("contactsProblem", text(&self.contacts_problem)),
        ])
    }
}

/// The Rust side of `BesideCard`.
#[derive(Default)]
pub struct BesideCardRust {
    shown: bool,
    state: QString,
    sign: QString,
    title: QString,
    text: QString,
    words: QVariant,
    note: QString,
    busy_text: QString,
    details: QString,
    lines: QVariant,
    buttons: QVariant,
    links: QVariant,
    field_label: QString,
    field_problem: QString,
    user: QString,
    form: QVariant,
    can_go_back: bool,
    face: Face,
    view: BesideView,
}

impl cxx_qt::Initialize for qobject::BesideCard {
    fn initialize(mut self: Pin<&mut Self>) {
        // Empty, not undefined, before there is a card.
        let face = Face::default();
        let mut object = self.as_mut().rust_mut();
        object.words = face.words.to_qt();
        object.lines = face.lines.to_qt();
        object.buttons = face.buttons.to_qt();
        object.links = face.links.to_qt();
        object.form = face.form.to_qt();
        let thread = self.qt_thread();
        hub::attach_beside_card(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("BesideCard created without an application context: it stays closed");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(event, Event::Accounts(_) | Event::Beside(_)) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |card| card.told(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

fn typed(address: &QString, user: &QString, password: &QString) -> Typed {
    Typed {
        address: address.to_string(),
        user: user.to_string(),
        password: password.to_string(),
    }
}

impl qobject::BesideCard {
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut BesideView) -> Vec<Effect>) {
        let effects = call(&mut self.as_mut().rust_mut().view);
        let next = Face::from(self.view.face());
        show_face!(self, next, {
            sign => sign_changed,
            title => title_changed,
            text => text_changed,
            words => words_changed,
            note => note_changed,
            busy_text => busy_text_changed,
            details => details_changed,
            lines => lines_changed,
            buttons => buttons_changed,
            links => links_changed,
            // The dialog fills its fields when what is asked for changes.
            user => user_changed,
            form => form_changed,
            field_label => field_label_changed,
            field_problem => field_problem_changed,
            can_go_back => can_go_back_changed,
            state => state_changed,
            shown => shown_changed,
        });
        for effect in effects {
            match effect {
                Effect::Send(command) => send(command),
                Effect::Toast(account, words) => hub::tell(Notice {
                    text: words,
                    offer: Some(("Show", Offer::AccountPage(account))),
                    error: false,
                    undoable: false,
                }),
            }
        }
    }

    fn told(self: Pin<&mut Self>, event: &Event) {
        self.with(|view| match event {
            Event::Accounts(accounts) => {
                view.accounts_told(accounts);
                Vec::new()
            }
            Event::Beside(beside) => {
                let name = acting::with(|acting| {
                    acting
                        .data
                        .account(beside.account)
                        .map(|account| name_of(account).to_owned())
                });
                view.told(beside, name.as_deref())
            }
            _ => Vec::new(),
        });
    }

    /// The card of a row on the account's page.
    pub(crate) fn open(
        self: Pin<&mut Self>,
        account: &AccountSummary,
        beside: &Beside,
        kind: BesideKind,
    ) {
        self.with(|view| {
            view.open(account, beside, kind);
            Vec::new()
        });
    }

    /// The account's page is on screen, which says the same as the toast.
    pub(crate) fn page_shown(self: Pin<&mut Self>, account: my_mail_core::AccountId) {
        self.with(|view| {
            view.page_shown(account);
            Vec::new()
        });
    }

    fn press(self: Pin<&mut Self>, action: &QString) {
        let action = action.to_string();
        self.with(|view| view.press(&action, Press::now()));
    }

    fn sign_in(self: Pin<&mut Self>, user: &QString, password: &QString) {
        self.with(|view| view.sign_in(&user.to_string(), &password.to_string()));
    }

    fn connect_to(self: Pin<&mut Self>, address: &QString, user: &QString, password: &QString) {
        self.with(|view| view.connect(&typed(address, user, password), None));
    }

    fn connect_apart(
        self: Pin<&mut Self>,
        address: &QString,
        user: &QString,
        password: &QString,
        contacts_address: &QString,
        contacts_user: &QString,
        contacts_password: &QString,
    ) {
        let contacts = typed(contacts_address, contacts_user, contacts_password);
        self.with(|view| view.connect(&typed(address, user, password), Some(&contacts)));
    }

    fn back(self: Pin<&mut Self>) {
        self.with(|view| {
            view.back();
            Vec::new()
        });
    }

    fn close(self: Pin<&mut Self>) {
        self.with(|view| {
            view.close();
            Vec::new()
        });
    }

    fn copy_details(&self) {
        copy_to_clipboard(&self.details);
    }
}
