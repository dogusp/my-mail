//! `Draft`: the QML object of one mail being written (ARCHITECTURE §9.7). What it shows and does is in
//! `writing_desk.rs`; the texts themselves are the editors', and pass through here as they are.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QString, QStringList, QVariant};
use my_mail_core::Timestamp;
use my_mail_core::writing::ComposeId;

use super::compose::{draft_of, run};
use super::desktop::parent_window;
use super::editor::{clipboard_picture, files_on_clipboard};
use super::hub;
use super::values::{ToQt, list, object, show_face, text};
use super::when::Calendar;
use super::writing_desk::{self as desk, Desk, Face, HiddenAct, HiddenNames, Part, Signal};
use super::writing_text::{HiddenBar, field};

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qbytearray.h");
        /// The bytes of a picture.
        type QByteArray = cxx_qt_lib::QByteArray;
        include!("cxx-qt-lib/qstring.h");
        /// Qt's string type.
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qstringlist.h");
        /// Qt's list of strings.
        type QStringList = cxx_qt_lib::QStringList;
        include!("cxx-qt-lib/qvariant.h");
        /// Any value.
        type QVariant = cxx_qt_lib::QVariant;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(QString, draft_id, READ, WRITE = put_draft_id, NOTIFY)]
        #[qproperty(QString, kind, READ, NOTIFY)]
        #[qproperty(QString, subject, READ, NOTIFY)]
        #[qproperty(QStringList, account_names, READ, NOTIFY)]
        #[qproperty(QStringList, account_addresses, READ, NOTIFY)]
        #[qproperty(i32, account, READ, NOTIFY)]
        #[qproperty(QStringList, signature_names, READ, NOTIFY)]
        #[qproperty(i32, signature, READ, NOTIFY)]
        #[qproperty(bool, cc_shown, READ, NOTIFY)]
        #[qproperty(bool, bcc_shown, READ, NOTIFY)]
        #[qproperty(bool, has_signature, READ, NOTIFY)]
        #[qproperty(bool, has_quote, READ, NOTIFY)]
        #[qproperty(bool, quote_shown, READ, NOTIFY)]
        #[qproperty(QString, quote_intro, READ, NOTIFY)]
        #[qproperty(QString, text_missing, READ, NOTIFY)]
        #[qproperty(QString, quote_missing, READ, NOTIFY)]
        #[qproperty(QString, body_html, READ = body_html, NOTIFY)]
        #[qproperty(QString, signature_html, READ = signature_html, NOTIFY)]
        #[qproperty(QString, quote_html, READ = quote_html, NOTIFY)]
        #[qproperty(bool, held, READ, NOTIFY)]
        #[qproperty(QString, save_state, READ, NOTIFY)]
        #[qproperty(QString, save_text, READ, NOTIFY)]
        #[qproperty(QString, save_short, READ, NOTIFY)]
        #[qproperty(QString, problem_field, READ, NOTIFY)]
        #[qproperty(QString, problem_text, READ, NOTIFY)]
        #[qproperty(QString, ask_kind, READ, NOTIFY)]
        #[qproperty(QString, ask_text, READ, NOTIFY)]
        #[qproperty(QString, ask_action, READ, NOTIFY)]
        #[qproperty(QString, close_question, READ, NOTIFY)]
        #[qproperty(QVariant, hidden_bar, READ, NOTIFY)]
        #[qproperty(QVariant, hidden_people, READ, NOTIFY)]
        type Draft = super::DraftRust;

        /// Which draft it is.
        fn put_draft_id(self: Pin<&mut Draft>, id: QString);

        /// What the editor of the text starts with.
        fn body_html(self: &Draft) -> QString;

        /// What the editor of the signature starts with.
        fn signature_html(self: &Draft) -> QString;

        /// What the editor of the quote starts with.
        fn quote_html(self: &Draft) -> QString;

        /// `body`, `signature` or `quote` is to be read again.
        #[qsignal]
        fn content_replaced(self: Pin<&mut Draft>, part: QString);

        /// The texts are wanted: the view answers with `setContent`.
        #[qsignal]
        fn content_wanted(self: Pin<&mut Draft>);

        /// The mail is about to leave the screen: what is still in its fields counts, and its texts
        /// are wanted.
        #[qsignal]
        fn settle_wanted(self: Pin<&mut Draft>);

        /// The words that speak of a file, to be marked; empty for none.
        #[qsignal]
        fn mention_found(self: Pin<&mut Draft>, words: QString);

        /// A picture of the texts, by name; `place` puts it at the cursor.
        #[qsignal]
        fn picture_ready(self: Pin<&mut Draft>, name: QString, bytes: QByteArray, place: bool);

        /// Send stopped at what the bar above the text says already: it gets the keyboard.
        #[qsignal]
        fn ask_wanted(self: Pin<&mut Draft>);

        /// Send stopped: the bar about people in the Bcc of a file has to be answered first.
        #[qsignal]
        fn hidden_wanted(self: Pin<&mut Draft>);

        /// Who they are is in `hidden_people` now, as was asked.
        #[qsignal]
        fn hidden_people_wanted(self: Pin<&mut Draft>);

        /// What the bar about them can do: `take`, `leave`, `remove`, or `show` who they are.
        #[qinvokable]
        fn act_on_hidden(self: Pin<&mut Draft>, act: &QString);

        /// The subject was typed.
        #[qinvokable]
        fn set_subject(self: Pin<&mut Draft>, text: &QString);

        /// It is from this account now.
        #[qinvokable]
        fn set_account(self: Pin<&mut Draft>, index: i32);

        /// It ends with this signature now; -1 for none.
        #[qinvokable]
        fn set_signature(self: Pin<&mut Draft>, index: i32);

        /// Shows Cc or Bcc.
        #[qinvokable]
        fn show_field(self: Pin<&mut Draft>, field: &QString);

        /// Unfolds or folds the quote.
        #[qinvokable]
        fn set_quote_shown(self: Pin<&mut Draft>, shown: bool);

        /// The user changed `body`, `signature` or `quote`.
        #[qinvokable]
        fn edited(self: Pin<&mut Draft>, part: &QString);

        /// Of what was pasted into `body`, `signature` or `quote` only the words came.
        #[qinvokable]
        fn pasted_in_part(self: Pin<&mut Draft>, part: &QString);

        /// The three texts, as the editors have them.
        #[qinvokable]
        fn set_content(self: Pin<&mut Draft>, body: &QString, signature: &QString, quote: &QString);

        /// Answers the question above the text.
        #[qinvokable]
        fn answer_ask(self: Pin<&mut Draft>, anyway: bool);

        /// Lets the user choose files.
        #[qinvokable]
        fn attach_files(self: Pin<&mut Draft>);

        /// Lets the user choose a picture for the text.
        #[qinvokable]
        fn choose_picture(self: Pin<&mut Draft>);

        /// Takes files that were dropped.
        #[qinvokable]
        fn attach_urls(self: Pin<&mut Draft>, urls: &QStringList, in_text: bool);

        /// Takes the files or the picture on the clipboard.
        #[qinvokable]
        fn take_clipboard(self: Pin<&mut Draft>, primary: bool);

        /// A picture taken out of the text goes as a file.
        #[qinvokable]
        fn attach_picture(self: Pin<&mut Draft>, name: &QString);

        /// Opens a link of the text in the browser.
        #[qinvokable]
        fn open_link(self: Pin<&mut Draft>, target: &QString);

        /// Sends it.
        #[qinvokable]
        fn send(self: Pin<&mut Draft>);

        /// Saves it now.
        #[qinvokable]
        fn save(self: Pin<&mut Draft>);

        /// Throws it away; the toast can bring it back.
        #[qinvokable]
        fn discard(self: Pin<&mut Draft>);

        /// Gives the reply a window of its own.
        #[qinvokable]
        fn pop_out(self: Pin<&mut Draft>);

        /// Keeps it and closes it.
        #[qinvokable]
        fn close(self: Pin<&mut Draft>);

        /// Closes it although it is lost then, or goes on.
        #[qinvokable]
        fn answer_close(self: Pin<&mut Draft>, lose: bool);
    }

    impl cxx_qt::Threading for Draft {}
    impl cxx_qt::Initialize for Draft {}
}

/// The Rust side of `Draft`.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // one field for each QML property
pub struct DraftRust {
    draft_id: QString,
    kind: QString,
    subject: QString,
    account_names: QStringList,
    account_addresses: QStringList,
    account: i32,
    signature_names: QStringList,
    signature: i32,
    cc_shown: bool,
    bcc_shown: bool,
    has_signature: bool,
    has_quote: bool,
    quote_shown: bool,
    quote_intro: QString,
    text_missing: QString,
    quote_missing: QString,
    held: bool,
    save_state: QString,
    save_text: QString,
    save_short: QString,
    problem_field: QString,
    problem_text: QString,
    ask_kind: QString,
    ask_text: QString,
    ask_action: QString,
    close_question: QString,
    hidden_bar: QVariant,
    hidden_people: QVariant,
    of: Option<ComposeId>,
    face: Face,
}

impl ToQt for HiddenBar {
    type Qt = QVariant;

    /// Every part is there always.
    fn to_qt(&self) -> QVariant {
        object([
            ("lead", text(self.lead)),
            ("before", text(&self.before)),
            ("who", text(&self.who)),
            ("after", text(self.after)),
            ("text", text(self.text)),
            ("take", text(self.take)),
            ("leave", text(self.leave)),
            ("remove", text(self.remove)),
        ])
    }
}

impl ToQt for HiddenNames {
    type Qt = QVariant;

    /// `[{title, people: [{name, address}]}]`.
    fn to_qt(&self) -> QVariant {
        list(self.0.iter().map(|(title, people)| {
            let people = people
                .iter()
                .map(|(name, address)| object([("name", text(name)), ("address", text(address))]));
            object([("title", text(title)), ("people", list(people))])
        }))
    }
}

impl cxx_qt::Initialize for qobject::Draft {
    fn initialize(self: Pin<&mut Self>) {
        hub::attach_draft(self.qt_thread());
    }
}

/// The local files among `urls`.
fn local_files(urls: &QStringList) -> Vec<std::path::PathBuf> {
    urls.iter()
        .filter_map(|url| cxx_qt_lib::QUrl::from(url).to_local_file())
        .map(|path| path.to_string().into())
        .collect()
}

impl qobject::Draft {
    fn put_draft_id(mut self: Pin<&mut Self>, id: QString) {
        if self.draft_id == id {
            return;
        }
        self.as_mut().rust_mut().of = draft_of(&id);
        self.as_mut().rust_mut().draft_id = id;
        self.as_mut().draft_id_changed();
        self.as_mut().refresh();
        // The editors are made after this object: the pictures of their texts come after them.
        if let Some(id) = self.of {
            run(|desk| desk.greet(id));
        }
    }

    fn html(&self, part: Part) -> QString {
        let html = self.of.map(|id| desk::with(|desk| desk.html(id, part)));
        QString::from(&html.unwrap_or_default())
    }

    fn body_html(&self) -> QString {
        self.html(Part::Body)
    }

    fn signature_html(&self) -> QString {
        self.html(Part::Signature)
    }

    fn quote_html(&self) -> QString {
        self.html(Part::Quote)
    }

    /// Shows the draft as it is on the desk now.
    pub(crate) fn refresh(mut self: Pin<&mut Self>) {
        let calendar = Calendar::system(Timestamp::now());
        let next = self
            .of
            .and_then(|id| desk::with(|desk| desk.face(id, &calendar)));
        let Some(next) = next else {
            return;
        };
        if self.face == next {
            return;
        }
        let before = self.face.clone();
        show_face!(self, next.clone(), {
            kind => kind_changed,
            subject => subject_changed,
            account_names => account_names_changed,
            account_addresses => account_addresses_changed,
            account => account_changed,
            signature_names => signature_names_changed,
            signature => signature_changed,
            cc_shown => cc_shown_changed,
            bcc_shown => bcc_shown_changed,
            has_signature => has_signature_changed,
            has_quote => has_quote_changed,
            quote_shown => quote_shown_changed,
            quote_intro => quote_intro_changed,
            text_missing => text_missing_changed,
            quote_missing => quote_missing_changed,
            held => held_changed,
            save_state => save_state_changed,
            save_text => save_text_changed,
            save_short => save_short_changed,
            problem_field => problem_field_changed,
            problem_text => problem_text_changed,
            ask_text => ask_text_changed,
            ask_action => ask_action_changed,
            ask_kind => ask_kind_changed,
            close_question => close_question_changed,
            hidden_bar => hidden_bar_changed,
            hidden_people => hidden_people_changed,
        });
        if before.save_state != next.save_state {
            tracing::debug!(state = next.save_state, "draft state shown");
        }
        if before.ask_kind != next.ask_kind || before.problem_field != next.problem_field {
            tracing::debug!(
                ask = next.ask_kind,
                field = next.problem_field,
                "draft question shown"
            );
        }
        if (before.account, before.signature) != (next.account, next.signature) {
            tracing::debug!(
                account = next.account,
                signature = next.signature,
                "draft sender shown"
            );
        }
        if before.close_question.is_empty() && !next.close_question.is_empty() {
            tracing::debug!("draft that cannot be kept");
        }
    }

    /// Something for one draft: is it this one?
    pub(crate) fn hear(mut self: Pin<&mut Self>, id: ComposeId, signal: &Signal) {
        if self.of != Some(id) {
            return;
        }
        match signal {
            Signal::Replaced(part) => {
                match part {
                    Part::Body => self.as_mut().body_html_changed(),
                    Part::Signature => self.as_mut().signature_html_changed(),
                    Part::Quote => self.as_mut().quote_html_changed(),
                }
                self.content_replaced(QString::from(part.name()));
            }
            Signal::Wanted => self.content_wanted(),
            // For `DraftProtection`.
            Signal::Bar => {}
            Signal::Address => self.ask_wanted(),
            Signal::Hidden => self.hidden_wanted(),
            Signal::HiddenPeople => {
                // The signal may come before what it speaks of was shown.
                self.as_mut().refresh();
                self.hidden_people_wanted();
            }
            Signal::Mention(words) => self.mention_found(QString::from(words)),
            Signal::Picture(name, bytes, place) => {
                self.picture_ready(QString::from(name), QByteArray::from(&**bytes), *place);
            }
        }
    }

    /// The mail leaves the screen.
    pub(crate) fn settle(self: Pin<&mut Self>, id: ComposeId) {
        if self.of == Some(id) {
            self.settle_wanted();
        }
    }

    /// Lets the desk do something with this draft, and shows it here at once.
    fn change<R: Default>(self: Pin<&mut Self>, call: impl FnOnce(&mut Desk, ComposeId) -> R) -> R {
        let Some(id) = self.of else {
            return R::default();
        };
        let result = run(|desk| call(desk, id));
        self.refresh();
        result
    }

    fn set_subject(self: Pin<&mut Self>, text: &QString) {
        let text = text.to_string();
        self.change(|desk, id| desk.set_subject(id, text));
    }

    fn set_account(self: Pin<&mut Self>, index: i32) {
        if let Ok(index) = usize::try_from(index) {
            self.change(|desk, id| desk.set_account(id, index));
        }
    }

    fn set_signature(self: Pin<&mut Self>, index: i32) {
        self.change(|desk, id| desk.set_signature(id, usize::try_from(index).ok()));
    }

    fn show_field(self: Pin<&mut Self>, name: &QString) {
        if let Some(field) = field(&name.to_string()) {
            self.change(|desk, id| desk.show_field(id, field));
        }
    }

    fn set_quote_shown(self: Pin<&mut Self>, shown: bool) {
        self.change(|desk, id| desk.show_quote(id, shown));
    }

    fn edited(self: Pin<&mut Self>, part: &QString) {
        if let Some(part) = Part::of(&part.to_string()) {
            self.change(|desk, id| desk.edited(id, part));
        }
    }

    fn pasted_in_part(self: Pin<&mut Self>, part: &QString) {
        if let Some(part) = Part::of(&part.to_string()) {
            self.change(|desk, id| desk.pasted_in_part(id, part));
        }
    }

    fn set_content(self: Pin<&mut Self>, body: &QString, signature: &QString, quote: &QString) {
        let texts = [body, signature, quote].map(ToString::to_string);
        self.change(|desk, id| desk.content(id, texts));
    }

    fn answer_ask(mut self: Pin<&mut Self>, anyway: bool) {
        if self.as_mut().change(|desk, id| desk.answer_ask(id, anyway)) {
            self.attach_files();
        }
    }

    fn act_on_hidden(self: Pin<&mut Self>, act: &QString) {
        if let Some(act) = HiddenAct::of(&act.to_string()) {
            self.change(|desk, id| desk.act_on_hidden(id, act));
        }
    }

    fn attach_files(self: Pin<&mut Self>) {
        self.change(|desk, id| desk.choose(id, false, parent_window()));
    }

    fn choose_picture(self: Pin<&mut Self>) {
        self.change(|desk, id| desk.choose(id, true, parent_window()));
    }

    fn attach_urls(self: Pin<&mut Self>, urls: &QStringList, in_text: bool) {
        let files = local_files(urls);
        self.change(|desk, id| desk.attach(id, files, in_text));
    }

    fn take_clipboard(self: Pin<&mut Self>, primary: bool) {
        let files = files_on_clipboard(primary);
        if !files.is_empty() {
            self.change(|desk, id| desk.attach(id, files, false));
        } else if let Some(bytes) = clipboard_picture(primary) {
            self.change(|desk, id| desk.attach_bytes(id, bytes));
        }
    }

    fn attach_picture(self: Pin<&mut Self>, name: &QString) {
        let name = name.to_string();
        self.change(|desk, id| desk.picture_as_file(id, &name));
    }

    fn open_link(self: Pin<&mut Self>, target: &QString) {
        hub::open_web_link(target.to_string());
    }

    fn send(self: Pin<&mut Self>) {
        self.change(|desk, id| desk.send_mail(id, false));
    }

    fn save(self: Pin<&mut Self>) {
        self.change(Desk::save);
    }

    fn discard(mut self: Pin<&mut Self>) {
        // It is kept as it is now, so that "Undo" brings all of it back.
        self.as_mut().settle_wanted();
        self.change(Desk::discard);
    }

    fn pop_out(self: Pin<&mut Self>) {
        self.change(Desk::pop_out);
    }

    fn close(self: Pin<&mut Self>) {
        self.change(|desk, id| desk.close(id, false));
    }

    fn answer_close(self: Pin<&mut Self>, lose: bool) {
        self.change(|desk, id| {
            if lose {
                desk.close(id, true);
            } else {
                desk.keep_writing(id);
            }
        });
    }
}
