//! `RuleEditor`: the QML singleton of the rule editor and of its short form, "Mail like this one"
//! (ARCHITECTURE §9.13, DESIGN §3.42). What it shows and does is worked out in `rule_editor_view.rs`.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QString, QVariant};
use my_mail_core::{AccountId, Event, FolderId, MessageId, Rule, RuleFolder, RuleId};

use super::acting::{self, Acting};
use super::hub;
use super::rule_editor_view::{EditorView, Effect, Face, FoundLines, Group, LineFace, Lines};
use super::sign_in::send;
use super::values::{ToQt, list, object, show_face, text};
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
        #[qproperty(QString, page, READ, NOTIFY)]
        #[qproperty(QString, title, READ, NOTIFY)]
        #[qproperty(QString, name, READ, NOTIFY)]
        #[qproperty(QString, sentence, READ, NOTIFY)]
        #[qproperty(bool, one_is_enough, READ, NOTIFY)]
        #[qproperty(QVariant, tests, READ, NOTIFY)]
        #[qproperty(QVariant, exceptions, READ, NOTIFY)]
        #[qproperty(QVariant, actions, READ, NOTIFY)]
        #[qproperty(QString, every_message, READ, NOTIFY)]
        #[qproperty(QString, action_mistake, READ, NOTIFY)]
        #[qproperty(bool, stops, READ, NOTIFY)]
        #[qproperty(bool, can_stop, READ, NOTIFY)]
        #[qproperty(QString, notice, READ, NOTIFY)]
        #[qproperty(QString, notice_action, READ, NOTIFY)]
        #[qproperty(QString, runs_text, READ, NOTIFY)]
        #[qproperty(bool, runs_at_server, READ, NOTIFY)]
        #[qproperty(QString, also_text, READ, NOTIFY)]
        #[qproperty(bool, also, READ, NOTIFY)]
        #[qproperty(bool, can_show_found, READ, NOTIFY)]
        #[qproperty(bool, found_shown, READ, NOTIFY)]
        #[qproperty(QString, found_title, READ, NOTIFY)]
        #[qproperty(QVariant, found, READ, NOTIFY)]
        #[qproperty(QString, found_more, READ, NOTIFY)]
        #[qproperty(bool, can_save, READ, NOTIFY)]
        #[qproperty(QString, from_text, READ, NOTIFY)]
        #[qproperty(bool, from_on, READ, NOTIFY)]
        #[qproperty(QString, word_text, READ, NOTIFY)]
        #[qproperty(bool, word_on, READ, NOTIFY)]
        #[qproperty(QString, folder_text, READ, NOTIFY)]
        type RuleEditor = super::RuleEditorRust;

        /// What the rule is called.
        #[qinvokable]
        fn write_name(self: Pin<&mut RuleEditor>, name: &QString);

        /// "one of these" in place of "all of these".
        #[qinvokable]
        fn choose_one_is_enough(self: Pin<&mut RuleEditor>, is_enough: bool);

        /// "Then no other rule".
        #[qinvokable]
        fn choose_stops(self: Pin<&mut RuleEditor>, stops: bool);

        /// A line more in `group`: `test`, `exception` or `action`.
        #[qinvokable]
        fn add_line(self: Pin<&mut RuleEditor>, group: &QString);

        /// A line less.
        #[qinvokable]
        fn remove_line(self: Pin<&mut RuleEditor>, group: &QString, line: i32);

        /// What a line looks at, or does.
        #[qinvokable]
        fn choose_what(self: Pin<&mut RuleEditor>, group: &QString, line: i32, what: i32);

        /// How it looks at it.
        #[qinvokable]
        fn choose_how(self: Pin<&mut RuleEditor>, group: &QString, line: i32, how: i32);

        /// What was written in its field.
        #[qinvokable]
        fn write_text(self: Pin<&mut RuleEditor>, group: &QString, line: i32, text: &QString);

        /// What was chosen in it.
        #[qinvokable]
        fn choose(self: Pin<&mut RuleEditor>, group: &QString, line: i32, choice: i32);

        /// The folder picker is about to open for this action.
        #[qinvokable]
        fn choose_folder(self: Pin<&mut RuleEditor>, line: i32);

        /// Also for the messages in the Inbox.
        #[qinvokable]
        fn choose_also(self: Pin<&mut RuleEditor>, also: bool);

        /// "Show them".
        #[qinvokable]
        fn show_found(self: Pin<&mut RuleEditor>, shown: bool);

        /// A box of the short form: `from` or `word`.
        #[qinvokable]
        fn tick(self: Pin<&mut RuleEditor>, what: &QString, on: bool);

        /// The notice's button: the line that is in the way goes.
        #[qinvokable]
        fn settle(self: Pin<&mut RuleEditor>);

        /// "More…": the whole editor.
        #[qinvokable]
        fn more(self: Pin<&mut RuleEditor>);

        /// Save, or "Make the rule".
        #[qinvokable]
        fn save(self: Pin<&mut RuleEditor>);

        /// It was closed: what was written can be brought back.
        #[qinvokable]
        fn close(self: Pin<&mut RuleEditor>);

        /// It opens, as `page` says.
        #[qsignal]
        fn opened(self: Pin<&mut RuleEditor>);

        /// It is done.
        #[qsignal]
        fn finished(self: Pin<&mut RuleEditor>);

        /// Something is wrong: the keyboard goes there.
        #[qsignal]
        fn refused(self: Pin<&mut RuleEditor>);

        /// Something for screen readers to say.
        #[qsignal]
        fn announcement(self: Pin<&mut RuleEditor>, text: QString);
    }

    impl cxx_qt::Threading for RuleEditor {}
    impl cxx_qt::Initialize for RuleEditor {}
}

/// The Rust side of `RuleEditor`.
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub struct RuleEditorRust {
    page: QString,
    title: QString,
    name: QString,
    sentence: QString,
    one_is_enough: bool,
    tests: QVariant,
    exceptions: QVariant,
    actions: QVariant,
    every_message: QString,
    action_mistake: QString,
    stops: bool,
    can_stop: bool,
    notice: QString,
    notice_action: QString,
    runs_text: QString,
    runs_at_server: bool,
    also_text: QString,
    also: bool,
    can_show_found: bool,
    found_shown: bool,
    found_title: QString,
    found: QVariant,
    found_more: QString,
    can_save: bool,
    from_text: QString,
    from_on: bool,
    word_text: QString,
    word_on: bool,
    folder_text: QString,
    face: Face,
    view: EditorView,
}

impl Default for RuleEditorRust {
    fn default() -> Self {
        let face = Face::default();
        Self {
            page: face.page.to_qt(),
            title: face.title.to_qt(),
            name: face.name.to_qt(),
            sentence: face.sentence.to_qt(),
            one_is_enough: face.one_is_enough.to_qt(),
            tests: face.tests.to_qt(),
            exceptions: face.exceptions.to_qt(),
            actions: face.actions.to_qt(),
            every_message: face.every_message.to_qt(),
            action_mistake: face.action_mistake.to_qt(),
            stops: face.stops.to_qt(),
            can_stop: face.can_stop.to_qt(),
            notice: face.notice.to_qt(),
            notice_action: face.notice_action.to_qt(),
            runs_text: face.runs_text.to_qt(),
            runs_at_server: face.runs_at_server.to_qt(),
            also_text: face.also_text.to_qt(),
            also: face.also.to_qt(),
            can_show_found: face.can_show_found.to_qt(),
            found_shown: face.found_shown.to_qt(),
            found_title: face.found_title.to_qt(),
            found: face.found.to_qt(),
            found_more: face.found_more.to_qt(),
            can_save: face.can_save.to_qt(),
            from_text: face.from_text.to_qt(),
            from_on: face.from_on.to_qt(),
            word_text: face.word_text.to_qt(),
            word_on: face.word_on.to_qt(),
            folder_text: face.folder_text.to_qt(),
            face,
            view: EditorView::default(),
        }
    }
}

fn words(all: &[impl AsRef<str>]) -> QVariant {
    list(all.iter().map(|word| text(word.as_ref())))
}

fn line(line: &LineFace) -> QVariant {
    object([
        ("what", QVariant::from(&line.what)),
        ("whats", words(&line.whats)),
        ("how", QVariant::from(&line.how)),
        ("hows", words(&line.hows)),
        ("field", text(line.field)),
        ("text", text(&line.text)),
        ("placeholder", text(line.placeholder)),
        ("choice", QVariant::from(&line.choice)),
        ("choices", words(&line.choices)),
        ("mistake", text(line.mistake)),
        ("wrong", QVariant::from(&line.is_wrong)),
    ])
}

impl ToQt for Lines {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        list(self.0.iter().map(line))
    }
}

impl ToQt for FoundLines {
    type Qt = QVariant;

    fn to_qt(&self) -> QVariant {
        let row = |(from, subject): &(String, String)| {
            object([("from", text(from)), ("subject", text(subject))])
        };
        list(self.0.iter().map(row))
    }
}

impl cxx_qt::Initialize for qobject::RuleEditor {
    fn initialize(mut self: Pin<&mut Self>) {
        let separator = super::desktop::ffi::system_group_separator().to_string();
        self.as_mut().rust_mut().view.write_numbers_with(separator);
        let thread = self.qt_thread();
        hub::attach_rule_editor(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("RuleEditor created without an application context: it cannot open");
            return;
        };
        context.dispatcher.attach(Box::new(move |event: &Event| {
            if !matches!(event, Event::Accounts(_) | Event::Rules(_)) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |editor| editor.told(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        }));
    }
}

impl qobject::RuleEditor {
    fn told(self: Pin<&mut Self>, event: &Event) {
        self.with(|view, acting| view.apply(event, acting).unwrap_or_default());
    }

    /// Lets the view do something, shows what came of it, and does what it wants done.
    fn with(mut self: Pin<&mut Self>, call: impl FnOnce(&mut EditorView, &Acting) -> Vec<Effect>) {
        let effects = acting::with(|acting| call(&mut self.as_mut().rust_mut().view, acting));
        self.as_mut().refresh();
        for effect in effects {
            match effect {
                Effect::Send(command) => send(command),
                Effect::Change(command) => hub::rules(move |rules| rules.change(command)),
                Effect::Tell(notice) => hub::tell(notice),
                Effect::Announce(text) => self.as_mut().announcement(QString::from(&text)),
                Effect::Opened => self.as_mut().opened(),
                Effect::Finished => self.as_mut().finished(),
                Effect::Refused => self.as_mut().refused(),
            }
        }
    }

    /// Shows it as it is now: the folders or the categories may have changed.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let next = acting::with(|acting| self.view.face(acting));
        show_face!(self, next, {
            page => page_changed,
            title => title_changed,
            name => name_changed,
            sentence => sentence_changed,
            one_is_enough => one_is_enough_changed,
            tests => tests_changed,
            exceptions => exceptions_changed,
            actions => actions_changed,
            every_message => every_message_changed,
            action_mistake => action_mistake_changed,
            stops => stops_changed,
            can_stop => can_stop_changed,
            notice => notice_changed,
            notice_action => notice_action_changed,
            runs_text => runs_text_changed,
            runs_at_server => runs_at_server_changed,
            also_text => also_text_changed,
            also => also_changed,
            can_show_found => can_show_found_changed,
            found_shown => found_shown_changed,
            found_title => found_title_changed,
            found => found_changed,
            found_more => found_more_changed,
            can_save => can_save_changed,
            from_text => from_text_changed,
            from_on => from_on_changed,
            word_text => word_text_changed,
            word_on => word_on_changed,
            folder_text => folder_text_changed,
        });
    }

    fn of_group(
        self: Pin<&mut Self>,
        group: &QString,
        call: impl FnOnce(&mut EditorView, &Acting, Group) -> Vec<Effect>,
    ) {
        if let Some(group) = Group::of(&group.to_string()) {
            self.with(|view, acting| call(view, acting, group));
        }
    }

    // ----- From the bridge -----

    /// "New rule…".
    pub(crate) fn start(self: Pin<&mut Self>, account: AccountId) {
        self.with(|view, _| view.start(account));
    }

    pub(crate) fn edit(
        self: Pin<&mut Self>,
        account: AccountId,
        id: (RuleId, i64),
        rule: &Rule<RuleFolder>,
    ) {
        self.with(|view, _| view.edit(account, id, rule));
    }

    /// "Always do this with such mail…".
    pub(crate) fn like(self: Pin<&mut Self>, message: MessageId) {
        self.with(|view, _| view.ask_like(message));
    }

    /// "Undo" of the toast "Changes discarded".
    pub(crate) fn bring_back(self: Pin<&mut Self>) {
        self.with(|view, _| view.bring_back());
    }

    /// The change that waited was not sent.
    pub(crate) fn not_sent(self: Pin<&mut Self>) {
        self.with(|view, _| {
            view.not_sent();
            Vec::new()
        });
    }

    pub(crate) fn folder_chosen(self: Pin<&mut Self>, folder: FolderId, name: &str) {
        self.with(|view, _| view.folder_chosen(folder, name));
    }

    // ----- From the view -----

    fn write_name(self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string();
        self.with(|view, _| {
            view.set_name(&name);
            Vec::new()
        });
    }

    fn choose_one_is_enough(self: Pin<&mut Self>, is_enough: bool) {
        self.with(|view, _| view.set_one_is_enough(is_enough));
    }

    fn choose_stops(self: Pin<&mut Self>, stops: bool) {
        self.with(|view, _| view.set_stops(stops));
    }

    fn add_line(self: Pin<&mut Self>, group: &QString) {
        self.of_group(group, |view, _, group| view.add(group));
    }

    fn remove_line(self: Pin<&mut Self>, group: &QString, line: i32) {
        self.of_group(group, |view, _, group| view.remove(group, line));
    }

    fn choose_what(self: Pin<&mut Self>, group: &QString, line: i32, what: i32) {
        self.of_group(group, |view, _, group| view.set_what(group, line, what));
    }

    fn choose_how(self: Pin<&mut Self>, group: &QString, line: i32, how: i32) {
        self.of_group(group, |view, _, group| view.set_how(group, line, how));
    }

    fn write_text(self: Pin<&mut Self>, group: &QString, line: i32, text: &QString) {
        let text = text.to_string();
        self.of_group(group, |view, _, group| view.set_text(group, line, &text));
    }

    fn choose(self: Pin<&mut Self>, group: &QString, line: i32, choice: i32) {
        self.of_group(group, |view, acting, group| {
            view.set_choice(group, line, choice, acting)
        });
    }

    fn choose_folder(self: Pin<&mut Self>, line: i32) {
        let account = self.view.account();
        acting::with(|acting| acting.chooses_for = account);
        self.with(|view, _| {
            view.choose_folder(line);
            Vec::new()
        });
    }

    fn choose_also(self: Pin<&mut Self>, also: bool) {
        self.with(|view, _| {
            view.set_also(also);
            Vec::new()
        });
    }

    fn show_found(self: Pin<&mut Self>, shown: bool) {
        self.with(|view, _| {
            view.show_found(shown);
            Vec::new()
        });
    }

    fn tick(self: Pin<&mut Self>, what: &QString, on: bool) {
        let what = what.to_string();
        self.with(|view, _| view.tick(&what, on));
    }

    fn settle(self: Pin<&mut Self>) {
        self.with(|view, _| view.settle());
    }

    fn more(self: Pin<&mut Self>) {
        self.with(|view, _| view.more());
    }

    fn save(self: Pin<&mut Self>) {
        self.with(|view, _| view.save());
    }

    fn close(self: Pin<&mut Self>) {
        self.with(|view, _| view.close());
    }
}
