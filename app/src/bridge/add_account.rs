//! `AddAccount`: the QML singleton for adding an account by its address, for a new password and for changing servers
//! (DESIGN §3.32 to §3.35). Its properties are the parts of one card; which card, and what a button sends, is worked out in
//! `adding_view.rs`. An address at Microsoft goes on in `SignIn`: `state` is then `microsoft`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::{
    AccountSummary, Command, Encryption, Event, Leaving, ServerFields, Timestamp, TypedPassword,
    TypedServers,
};

use super::acting;
use super::adding_card::{Boxed, Button, Choice, Fields, Form, Line, Step, Word};
use super::adding_view::{AddingView, Effect, KINDS};
use super::consent::Press;
use super::desktop::ffi::copy_to_clipboard;
use super::desktop::parent_window;
use super::hub;
use super::reading_view::Notice;
use super::sign_in::send;
use super::values::{ToQt, list, object, show_face, text};
use super::when::Calendar;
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
        include!("cxx-qt-lib/qmap.h");
        /// A JavaScript object.
        type QMap_QString_QVariant = cxx_qt_lib::QMap<cxx_qt_lib::QMapPair_QString_QVariant>;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        #[qproperty(QString, state, READ, NOTIFY)]
        #[qproperty(QString, sign, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, text, READ, NOTIFY)]
        #[qproperty(QVariant, words, READ, NOTIFY)]
        #[qproperty(QString, note, READ, NOTIFY)]
        #[qproperty(QString, busy_text, READ, NOTIFY)]
        #[qproperty(QString, copy_text, READ, NOTIFY)]
        #[qproperty(QString, details, READ, NOTIFY)]
        #[qproperty(QVariant, account, READ, NOTIFY)]
        #[qproperty(QVariant, steps, READ, NOTIFY)]
        #[qproperty(QVariant, lines, READ, NOTIFY)]
        #[qproperty(QVariant, choices, READ, NOTIFY)]
        #[qproperty(i32, choice, READ, NOTIFY)]
        #[qproperty(QVariant, buttons, READ, NOTIFY)]
        #[qproperty(QVariant, links, READ, NOTIFY)]
        #[qproperty(bool, has_primary, READ, NOTIFY)]
        #[qproperty(bool, can_go_back, READ, NOTIFY)]
        #[qproperty(QString, field_label, READ, NOTIFY)]
        #[qproperty(QString, field_hint, READ, NOTIFY)]
        #[qproperty(QString, field_problem, READ, NOTIFY)]
        #[qproperty(QVariant, form, READ, NOTIFY)]
        #[qproperty(QString, wrong_field, READ, NOTIFY)]
        #[qproperty(QString, address, READ, NOTIFY)]
        #[qproperty(QString, address_label, READ, NOTIFY)]
        #[qproperty(QString, address_problem, READ, NOTIFY)]
        #[qproperty(QVariant, kinds, READ, CONSTANT)]
        type AddAccount = super::AddAccountRust;

        /// The card is done with: the account to show, or "" for none.
        #[qsignal]
        fn finished(self: Pin<&mut AddAccount>, account_id: QString);

        /// Words for screen readers ("Incoming mail, signed in").
        #[qsignal]
        fn announcement(self: Pin<&mut AddAccount>, text: QString);

        /// A card for an account that is here opens: the window shows the dialog.
        #[qsignal]
        fn opened(self: Pin<&mut AddAccount>);

        /// The first card, empty.
        #[qinvokable]
        fn open(self: Pin<&mut AddAccount>);

        /// "Continue" under the address.
        #[qinvokable]
        fn start(self: Pin<&mut AddAccount>, address: &QString);

        /// One of `kinds`, with what stands in the address field.
        #[qinvokable]
        fn choose_kind(self: Pin<&mut AddAccount>, kind: &QString, address: &QString);

        /// The choice of a card that has some.
        #[qinvokable]
        fn choose(self: Pin<&mut AddAccount>, choice: i32);

        /// A button or a link of the card, with what stands in its password field.
        #[qinvokable]
        fn press(self: Pin<&mut AddAccount>, action: &QString, password: &QString);

        /// The servers as typed: `host`, `port`, `startTls`, `user` and `password` of each. With `same` the outgoing ones
        /// have the user name and the password of the incoming ones.
        #[qinvokable]
        fn use_servers(
            self: Pin<&mut AddAccount>,
            incoming: &QMap_QString_QVariant,
            outgoing: &QMap_QString_QVariant,
            same: bool,
        );

        /// The client's id and secret, as pasted.
        #[qinvokable]
        fn use_client(self: Pin<&mut AddAccount>, id: &QString, secret: &QString);

        /// The client's file, as dropped on the card.
        #[qinvokable]
        fn use_file(self: Pin<&mut AddAccount>, url: &QString);

        /// "Open" beside a step.
        #[qinvokable]
        fn open_step(self: &AddAccount, step: i32);

        /// Back, and `Esc`.
        #[qinvokable]
        fn back(self: Pin<&mut AddAccount>);

        /// The dialog was closed.
        #[qinvokable]
        fn cancel(self: Pin<&mut AddAccount>);

        /// The words of the button that signs this account in again: "Enter password", or "Sign in again".
        #[qinvokable]
        fn sign_in_word(self: &AddAccount, account_id: &QString) -> QString;

        /// "Server settings" over the list: `opened` follows.
        #[qinvokable]
        fn change_servers_of(self: Pin<&mut AddAccount>, account_id: &QString);

        /// Copies `copyText`.
        #[qinvokable]
        fn copy(self: &AddAccount);

        /// Copies `details`.
        #[qinvokable]
        fn copy_details(self: &AddAccount);
    }

    impl cxx_qt::Threading for AddAccount {}
    impl cxx_qt::Initialize for AddAccount {}
}

use qobject::QMap_QString_QVariant as Values;

/// Everything the properties show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // The QML properties.
struct Face {
    state: &'static str,
    sign: &'static str,
    title: String,
    text: String,
    words: Vec<Word>,
    note: String,
    busy_text: String,
    copy_text: String,
    details: String,
    account: Option<Boxed>,
    steps: Vec<Step>,
    lines: Vec<Line>,
    choices: Vec<Choice>,
    choice: i32,
    buttons: Buttons,
    links: Buttons,
    has_primary: bool,
    can_go_back: bool,
    field_label: String,
    field_hint: String,
    field_problem: String,
    form: Form,
    wrong_field: &'static str,
    address: String,
    address_label: String,
    address_problem: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Buttons(pub(crate) Vec<Button>);

impl ToQt for Buttons {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(
            self.0
                .iter()
                .map(|(action, words)| object([("action", text(action)), ("text", text(words))])),
        )
    }
}

impl ToQt for Option<Boxed> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        self.as_ref().map_or_else(QVariant::default, |account| {
            object([
                ("name", text(&account.name)),
                ("line", text(&account.line)),
                ("initials", text(&account.initials)),
            ])
        })
    }
}

impl ToQt for Vec<Step> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.iter().map(|step| {
            object([
                ("text", text(&step.text)),
                (
                    "words",
                    list(step.words().into_iter().map(|(word, is_strong)| {
                        object([("text", text(word)), ("strong", QVariant::from(&is_strong))])
                    })),
                ),
                ("more", text(&step.more)),
                ("opens", QVariant::from(&!step.page.is_empty())),
            ])
        }))
    }
}

impl ToQt for Vec<Word> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.iter().map(|word| {
            object([
                ("text", text(&word.text)),
                ("strong", QVariant::from(&word.strong)),
                ("after", text(word.after)),
            ])
        }))
    }
}

impl ToQt for Vec<Line> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.iter().map(|line| {
            object([
                ("label", text(&line.label)),
                ("before", text(&line.before)),
                ("strong", text(&line.strong)),
                ("state", text(line.state)),
                ("word", text(&line.word)),
            ])
        }))
    }
}

impl ToQt for Vec<Choice> {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(
            self.iter().map(|choice| {
                object([("title", text(choice.title)), ("text", text(&choice.text))])
            }),
        )
    }
}

fn fields(fields: &Fields) -> QVariant {
    object([
        ("host", text(&fields.host)),
        ("port", text(&fields.port)),
        ("startTls", QVariant::from(&fields.start_tls)),
        ("user", text(&fields.user)),
        ("hostProblem", text(&fields.host_problem)),
        ("portProblem", text(&fields.port_problem)),
        ("userProblem", text(&fields.user_problem)),
        ("passwordProblem", text(&fields.password_problem)),
    ])
}

impl ToQt for Form {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        object([
            ("incoming", fields(&self.incoming)),
            ("outgoing", fields(&self.outgoing)),
            ("same", QVariant::from(&self.same)),
            ("passwordHint", text(self.password_hint)),
        ])
    }
}

/// The Rust side of `AddAccount`.
#[derive(Default)]
pub struct AddAccountRust {
    state: QString,
    sign: QString,
    title: QString,
    text: QString,
    words: QVariant,
    note: QString,
    busy_text: QString,
    copy_text: QString,
    details: QString,
    account: QVariant,
    steps: QVariant,
    lines: QVariant,
    choices: QVariant,
    choice: i32,
    buttons: QVariant,
    links: QVariant,
    has_primary: bool,
    can_go_back: bool,
    field_label: QString,
    field_hint: QString,
    field_problem: QString,
    form: QVariant,
    wrong_field: QString,
    address: QString,
    address_label: QString,
    address_problem: QString,
    kinds: QVariant,
    face: Face,
    view: AddingView,
}

impl cxx_qt::Initialize for qobject::AddAccount {
    fn initialize(mut self: Pin<&mut Self>) {
        self.as_mut().rust_mut().kinds = list(KINDS.iter().map(|(id, name, line)| {
            object([
                ("kind", text(id)),
                ("name", text(name)),
                ("line", text(line)),
            ])
        }));
        // What the first card doesn't have is empty, not undefined: only what differs is given to Qt after this.
        let face = Face::default();
        let mut object = self.as_mut().rust_mut();
        object.words = face.words.to_qt();
        object.steps = face.steps.to_qt();
        object.lines = face.lines.to_qt();
        object.choices = face.choices.to_qt();
        object.buttons = face.buttons.to_qt();
        object.links = face.links.to_qt();
        object.form = face.form.to_qt();
        self.as_mut().show();
        let thread = self.qt_thread();
        hub::attach_add_account(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!(
                "AddAccount created without an application context: nothing can be added"
            );
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Adding(_) | Event::SignIn { .. } | Event::FileChosen { .. }
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |add| add.told(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

fn typed(text: &QString) -> TypedPassword {
    TypedPassword::new(text.to_string())
}

/// One server as QML gives it, with its password.
fn typed_server(values: &Values) -> (ServerFields, TypedPassword) {
    let value = |name: &str| values.get(&QString::from(name));
    let word = |name: &str| {
        let text = value(name).and_then(|value| value.value::<QString>());
        text.map(|text| text.to_string()).unwrap_or_default()
    };
    let start_tls = value("startTls").and_then(|value| value.value::<bool>());
    let fields = ServerFields {
        host: word("host"),
        port: word("port"),
        encryption: if start_tls == Some(true) {
            Encryption::StartTls
        } else {
            Encryption::Tls
        },
        user: word("user"),
    };
    (fields, TypedPassword::new(word("password")))
}

impl qobject::AddAccount {
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut AddingView) -> Vec<Effect>) {
        let effects = call(&mut self.as_mut().rust_mut().view);
        self.as_mut().show();
        for effect in effects {
            self.as_mut().carry_out(effect);
        }
    }

    fn told(self: Pin<&mut Self>, event: &Event) {
        self.with(|view| match event {
            Event::Adding(state) => {
                let calendar = Calendar::system(Timestamp::now());
                view.told(state, &|at| calendar.time_of_day(at))
            }
            Event::SignIn { attempt, state } => {
                if hub::read(|shared| shared.is_latest(*attempt)) {
                    view.sign_in_told(state);
                }
                Vec::new()
            }
            Event::FileChosen { request, chosen } => view.file_chosen(*request, chosen),
            _ => Vec::new(),
        });
    }

    fn carry_out(self: Pin<&mut Self>, effect: Effect) {
        match effect {
            Effect::Send(command) => send(command),
            Effect::Started(attempt, start) => {
                hub::change(|shared| shared.started(attempt, start));
            }
            Effect::CancelSignIn => send(Command::CancelSignIn {
                attempt: hub::read(hub::Shared::attempt),
            }),
            Effect::Open(page) => hub::open_web_link(page),
            Effect::Copy(text) => copy_to_clipboard(&QString::from(&text)),
            Effect::Announce(text) => self.announcement(QString::from(&text)),
            Effect::AskFolders(account) => hub::folder_roles(move |roles| roles.ask(account)),
            Effect::Finished(account) => {
                tracing::debug!(
                    with_account = account.is_some(),
                    "the account's card is over"
                );
                hub::change(hub::Shared::sign_in_over);
                self.finished(account.map_or_else(QString::default, |account| {
                    QString::from(&account.to_string())
                }));
            }
            Effect::Tell(text) => hub::tell(Notice::error(text)),
        }
    }

    fn show(mut self: Pin<&mut Self>) {
        let view = &self.view;
        let card = view.card().clone();
        let next = Face {
            state: card.state,
            sign: card.sign,
            title: card.title,
            text: card.text,
            words: card.words,
            note: card.note,
            busy_text: card.busy,
            copy_text: card.copy_text,
            details: card.details,
            account: card.account,
            steps: card.steps,
            lines: card.lines,
            choices: card.choices,
            choice: i32::try_from(view.choice()).unwrap_or(0),
            has_primary: !card.no_primary && !card.buttons.is_empty(),
            buttons: Buttons(card.buttons),
            links: Buttons(card.links),
            can_go_back: view.can_go_back(),
            field_label: card.field_label,
            field_hint: card.field_hint,
            field_problem: card.field_problem,
            form: card.form,
            wrong_field: card.wrong_field,
            address: view.address().to_owned(),
            address_label: view.address_label(),
            address_problem: view.address_problem().to_owned(),
        };
        if self.face.state != next.state {
            tracing::debug!(state = next.state, "adding an account");
        }
        // The state last, so that a view that redraws on it is told of everything else before.
        show_face!(self, next, {
            sign => sign_changed,
            title => title_changed,
            text => text_changed,
            words => words_changed,
            note => note_changed,
            busy_text => busy_text_changed,
            copy_text => copy_text_changed,
            details => details_changed,
            account => account_changed,
            steps => steps_changed,
            lines => lines_changed,
            choices => choices_changed,
            choice => choice_changed,
            buttons => buttons_changed,
            links => links_changed,
            has_primary => has_primary_changed,
            can_go_back => can_go_back_changed,
            field_label => field_label_changed,
            field_hint => field_hint_changed,
            field_problem => field_problem_changed,
            form => form_changed,
            address => address_changed,
            address_label => address_label_changed,
            address_problem => address_problem_changed,
            wrong_field => wrong_field_changed,
            state => state_changed,
        });
    }

    /// The card of an account that has no sign-in at Microsoft: its new password, or Google again.
    pub(crate) fn renew(mut self: Pin<&mut Self>, account: &AccountSummary) {
        self.as_mut()
            .with(|view| view.renew(account, parent_window()));
        self.opened();
    }

    /// "Set it up…" on the page of an account with an app password at Gmail.
    pub(crate) fn set_up_own_client(
        mut self: Pin<&mut Self>,
        account: &AccountSummary,
        agreed: Leaving,
    ) {
        self.as_mut()
            .with(|view| view.set_up_own_client(account, agreed));
        self.opened();
    }

    /// Its servers.
    pub(crate) fn change_servers(mut self: Pin<&mut Self>, account: &AccountSummary) {
        self.as_mut().with(|view| view.change_servers(account));
        self.opened();
    }

    fn open(self: Pin<&mut Self>) {
        self.with(AddingView::open);
    }

    fn start(self: Pin<&mut Self>, address: &QString) {
        self.with(|view| view.start(&address.to_string(), parent_window()));
    }

    fn choose_kind(self: Pin<&mut Self>, kind: &QString, address: &QString) {
        self.with(|view| {
            view.choose_kind(&kind.to_string(), &address.to_string(), parent_window())
        });
    }

    fn choose(self: Pin<&mut Self>, choice: i32) {
        self.with(|view| {
            if let Ok(choice) = usize::try_from(choice) {
                view.choose(choice);
            }
            Vec::new()
        });
    }

    fn press(self: Pin<&mut Self>, action: &QString, password: &QString) {
        self.with(|view| {
            view.press(
                &action.to_string(),
                typed(password),
                parent_window(),
                Press::now(),
            )
        });
    }

    fn use_servers(self: Pin<&mut Self>, incoming: &Values, outgoing: &Values, same: bool) {
        let (incoming, password) = typed_server(incoming);
        let (outgoing, outgoing_password) = typed_server(outgoing);
        self.with(|view| {
            view.use_servers(TypedServers {
                incoming,
                password,
                outgoing,
                outgoing_password: (!same).then_some(outgoing_password),
            })
        });
    }

    fn use_client(self: Pin<&mut Self>, id: &QString, secret: &QString) {
        self.with(|view| view.use_client(&id.to_string(), typed(secret)));
    }

    fn use_file(self: Pin<&mut Self>, url: &QString) {
        let file = cxx_qt_lib::QUrl::from(url).to_local_file();
        self.with(|view| file.map_or_else(Vec::new, |file| view.use_file(file.to_string().into())));
    }

    fn open_step(&self, step: i32) {
        let step = usize::try_from(step).ok();
        run(step.map_or_else(Vec::new, |step| self.view.open_step(step)));
    }

    fn back(self: Pin<&mut Self>) {
        self.with(AddingView::back);
    }

    fn cancel(self: Pin<&mut Self>) {
        self.with(AddingView::cancel);
    }

    fn change_servers_of(self: Pin<&mut Self>, account_id: &QString) {
        let account = account_id
            .to_string()
            .parse()
            .ok()
            .and_then(|id| acting::with(|acting| acting.data.account(id).cloned()));
        if let Some(account) = account {
            self.change_servers(&account);
        } else {
            tracing::debug!("the servers of an account that is not here");
        }
    }

    fn sign_in_word(&self, account_id: &QString) -> QString {
        let word = account_id
            .to_string()
            .parse()
            .map_or("Sign in again", |account| {
                acting::with(|acting| acting.data.sign_in_word(account))
            });
        QString::from(word)
    }

    fn copy(&self) {
        run(self.view.copy());
    }

    fn copy_details(&self) {
        run(self.view.copy_details());
    }
}

/// What needs nothing of the object.
fn run(effects: Vec<Effect>) {
    for effect in effects {
        match effect {
            Effect::Open(page) => hub::open_web_link(page),
            Effect::Copy(text) => copy_to_clipboard(&QString::from(&text)),
            _ => {}
        }
    }
}
