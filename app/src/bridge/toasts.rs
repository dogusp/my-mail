//! `Toasts`: the QML singleton for the one toast showing (ARCHITECTURE §9.2, DESIGN §3.8).
//!
//! The core raises toasts through events (an account removed, an account action that failed);
//! the view keeps the time and reports what became of each toast, and [`Toasts`] turns that into
//! the core's commands: Undo brings a removed account back, anything else finishes its removal.

use core::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use my_mail_core::contacts::ContactsEvent;
use my_mail_core::writing::DraftId;
use my_mail_core::{AccountId, Command, Event, Timestamp};

use super::acting;
use super::calendar_change::Resolve;
use super::contacts_doing::{Does, carry_out};
use super::contacts_told::Told as ContactsTold;
use super::desktop::ffi::copy_to_clipboard;
use super::hub;
use super::import_text::stopped_with_account;
use super::mail_files::{being_saved, unfinished};
use super::reading_view::{Notice, Offer};
use super::sign_in::send;
use super::toast_view::{Outcome, ToastView, Toasts};
use super::when::Calendar;
use super::writing_desk::Told;
use crate::context;
use crate::dispatch::{Delivery, Once};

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
        #[qml_singleton]
        #[qproperty(QString, message, READ, NOTIFY)]
        #[qproperty(QString, action_text, READ, NOTIFY)]
        #[qproperty(QString, second_action_text, READ, NOTIFY)]
        #[qproperty(bool, error, READ, NOTIFY)]
        #[qproperty(bool, undoable, READ, NOTIFY)]
        #[qproperty(bool, showing, READ, NOTIFY)]
        #[qproperty(i32, serial, READ, NOTIFY)]
        #[qproperty(QString, kind, READ, NOTIFY)]
        #[qproperty(QString, spoken, READ, NOTIFY)]
        #[qproperty(bool, held, READ, NOTIFY)]
        type Toasts = super::ToastsRust;

        /// The toast's action was chosen (Undo).
        #[qinvokable]
        fn act(self: Pin<&mut Toasts>);

        /// The action before it was chosen.
        #[qinvokable]
        fn act_second(self: Pin<&mut Toasts>);

        /// The toast was dismissed.
        #[qinvokable]
        fn dismiss(self: Pin<&mut Toasts>);

        /// The toast's time ran out.
        #[qinvokable]
        fn expire(self: Pin<&mut Toasts>);
    }

    impl cxx_qt::Threading for Toasts {}
    impl cxx_qt::Initialize for Toasts {}
}

/// The Rust side of `Toasts`.
#[derive(Default)]
#[allow(clippy::struct_excessive_bools)] // The QML properties.
pub struct ToastsRust {
    message: QString,
    action_text: QString,
    second_action_text: QString,
    error: bool,
    undoable: bool,
    showing: bool,
    serial: i32,
    kind: QString,
    spoken: QString,
    held: bool,
    toasts: Toasts,
    /// The accounts in the core's last list, to word a failed removal.
    listed: Vec<AccountId>,
    /// What was done with contacts.
    contacts: ContactsTold,
}

impl cxx_qt::Initialize for qobject::Toasts {
    fn initialize(self: Pin<&mut Self>) {
        let thread = self.qt_thread();
        hub::attach_toasts(thread.clone());
        let Some(context) = context::get() else {
            tracing::error!("Toasts created without an application context; it stays empty");
            return;
        };
        // What came before this was there is said now.
        let of_contacts = thread.clone();
        let contacts = move |event: &Event| {
            let Event::Contacts(event) = event else {
                return Delivery::Delivered;
            };
            if !ContactsTold::is_told(event) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match of_contacts.queue(move |toasts| toasts.contacts_told(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        };
        let dispatcher = &context.dispatcher;
        dispatcher.attach_for(Once::Contacts, Box::new(contacts));
        let accounts = Box::new(move |event: &Event| {
            if !matches!(
                event,
                Event::Accounts(_) | Event::AccountRemoved(_) | Event::AccountsProblem(_)
            ) {
                return Delivery::Delivered;
            }
            let event = event.clone();
            match thread.queue(move |toasts| toasts.apply(&event)) {
                Ok(()) => Delivery::Delivered,
                Err(_) => Delivery::Gone,
            }
        });
        dispatcher.attach_for(Once::Accounts, accounts);
    }
}

impl qobject::Toasts {
    /// Something was done with contacts, or could not be.
    fn contacts_told(mut self: Pin<&mut Self>, event: &ContactsEvent) {
        let calendar = Calendar::system(Timestamp::now());
        let notice = acting::with(|acting| {
            let mut object = self.as_mut().rust_mut();
            object.contacts.apply(event, &acting.data, &calendar)
        });
        match notice {
            // Several can stop at once.
            Some(notice) if matches!(event, ContactsEvent::Ended(_)) => {
                self.tell_in_turn(notice, None);
            }
            Some(notice) => self.tell(notice),
            None => {}
        }
    }

    fn apply(mut self: Pin<&mut Self>, event: &Event) {
        let command = match event {
            Event::Accounts(list) => {
                let listed: Vec<AccountId> = list.iter().map(|account| account.id).collect();
                // Only an Undo's wait ends here; a removal's own flag is the Accounts model's
                // and the removal toast's. `Session` works the screen out after this event, from
                // the same list (ARCHITECTURE §9.1).
                if self.as_mut().rust_mut().toasts.listed() {
                    let pending = self.toasts.removal_pending();
                    hub::change(|shared| shared.set_removal_pending(pending));
                }
                self.as_mut().rust_mut().listed = listed;
                return;
            }
            Event::AccountRemoved(account) => {
                let stopped =
                    stopped_with_account(&unfinished(account.id), &being_saved(account.id));
                let command =
                    self.as_mut()
                        .rust_mut()
                        .toasts
                        .removed(account.id, &account.address, &stopped);
                hub::change(|shared| shared.set_removal_pending(true));
                command
            }
            Event::AccountsProblem(problem) => {
                let listed = self.listed.contains(&problem.account.id);
                let command = self.as_mut().rust_mut().toasts.problem(problem, listed);
                let pending = self.toasts.removal_pending();
                hub::change(|shared| shared.set_removal_pending(pending));
                command
            }
            _ => return,
        };
        self.as_mut().refresh();
        if let Some(command) = command {
            send(command);
        }
    }

    /// Something the reading pane has to say.
    pub(crate) fn tell(self: Pin<&mut Self>, notice: Notice) {
        self.tell_with(notice, None);
    }

    /// Something that nobody may miss, in its turn.
    pub(crate) fn tell_in_turn(mut self: Pin<&mut Self>, notice: Notice, seen: Option<Command>) {
        let command = self.as_mut().rust_mut().toasts.tell_in_turn(notice, seen);
        self.told(command);
    }

    /// The same, with a second button before its first.
    pub(crate) fn tell_both_in_turn(
        mut self: Pin<&mut Self>,
        notice: Notice,
        second: (&'static str, Offer),
    ) {
        let mut object = self.as_mut().rust_mut();
        let command = object.toasts.tell_both_in_turn(notice, second);
        self.told(command);
    }

    /// The same, with a second button.
    pub(crate) fn tell_with(
        mut self: Pin<&mut Self>,
        notice: Notice,
        second: Option<(&'static str, Offer)>,
    ) {
        let command = self.as_mut().rust_mut().toasts.tell_with(notice, second);
        self.told(command);
    }

    /// How far something is.
    pub(crate) fn tell_progress(mut self: Pin<&mut Self>, notice: Notice, begins: bool) {
        let command = self
            .as_mut()
            .rust_mut()
            .toasts
            .tell_progress(notice, begins);
        self.told(command);
    }

    /// It is over, and nothing is said about it.
    pub(crate) fn progress_over(mut self: Pin<&mut Self>) {
        if self.as_mut().rust_mut().toasts.progress_over() {
            self.told(None);
        }
    }

    /// Something about a mail that was written.
    pub(crate) fn tell_writing(mut self: Pin<&mut Self>, told: Told) {
        let command = self.as_mut().rust_mut().toasts.tell_writing(told);
        self.told(command);
    }

    /// A change in the calendar that can be taken back.
    pub(crate) fn tell_step(
        mut self: Pin<&mut Self>,
        step: i64,
        notice: Notice,
        second: Option<(&'static str, Offer)>,
        starts: bool,
    ) {
        let command = self
            .as_mut()
            .rust_mut()
            .toasts
            .tell_step(step, notice, second, starts);
        self.told(command);
    }

    /// It can't be taken back any more.
    pub(crate) fn step_over(mut self: Pin<&mut Self>, step: i64) {
        if self.as_mut().rust_mut().toasts.step_over(step) {
            self.told(None);
        }
    }

    /// The message is not being sent any more.
    pub(crate) fn sending_over(mut self: Pin<&mut Self>, draft: DraftId) {
        if self.as_mut().rust_mut().toasts.sending_over(draft) {
            self.told(None);
        }
    }

    /// Another toast shows, and `command` follows from the one before.
    fn told(mut self: Pin<&mut Self>, command: Option<Command>) {
        let seen = self.as_mut().rust_mut().toasts.go_on();
        let pending = self.toasts.removal_pending();
        hub::change(|shared| shared.set_removal_pending(pending));
        self.as_mut().refresh();
        command.into_iter().chain(seen).for_each(send);
    }

    pub(crate) fn act(self: Pin<&mut Self>) {
        self.finish(Outcome::Act);
    }

    fn act_second(self: Pin<&mut Self>) {
        self.finish(Outcome::ActSecond);
    }

    fn dismiss(self: Pin<&mut Self>) {
        self.finish(Outcome::Dismiss);
    }

    fn expire(self: Pin<&mut Self>) {
        self.finish(Outcome::Expire);
    }

    fn finish(mut self: Pin<&mut Self>, outcome: Outcome) {
        let offer = self.as_mut().rust_mut().toasts.outcome(outcome);
        // The next one takes its place at once.
        let seen = self.as_mut().rust_mut().toasts.go_on();
        let pending = self.toasts.removal_pending();
        hub::change(|shared| shared.set_removal_pending(pending));
        self.as_mut().refresh();
        if let Some(seen) = seen {
            send(seen);
        }
        match offer {
            Some(Offer::Send(command)) => send(command),
            Some(Offer::SendAll(commands)) => commands.into_iter().for_each(send),
            Some(Offer::RuleEditor) => {
                hub::rule_editor(super::rule_editor::qobject::RuleEditor::bring_back);
            }
            Some(Offer::Copy(text)) => copy_to_clipboard(&QString::from(&text)),
            Some(Offer::OpenDrafts(drafts, at)) => {
                super::compose::run(|desk| desk.open_again(drafts, at));
            }
            Some(Offer::AccountPage(account)) => {
                hub::account_page(move |page| page.show_in_settings(account));
            }
            Some(Offer::SaveSignatures) => hub::save_signatures_again(),
            Some(Offer::ContactForm(closed)) => {
                hub::contact_form(move |form| form.again(*closed));
                hub::contact_details(
                    super::contact_details::qobject::ContactDetails::edit_requested,
                );
            }
            Some(Offer::EditContact(contact)) => {
                carry_out(Does::Person(contact));
                carry_out(Does::Edit { contact, at: "" });
            }
            Some(Offer::ShowContact(contact)) => carry_out(Does::Person(contact)),
            Some(Offer::Outbox(draft)) => hub::open_outbox(Some(draft)),
            Some(Offer::ShowEvent(key, day)) => super::calendar::show_event(key, Some(day)),
            Some(Offer::WriteTo {
                account,
                to,
                subject,
            }) => super::compose::run(|desk| desk.write_to_people(account, to, &subject)),
            Some(Offer::EventWindow(key)) => super::event_windows::open(key),
            Some(Offer::GoOnWith(change)) => hub::calendar_question(move |question| {
                question.with(|logic| logic.resolve(&change, Resolve::GoOn, None));
            }),
            Some(Offer::CopyEvent { key, title }) => hub::calendar_question(move |question| {
                question.with(|logic| logic.copy(key, title));
            }),
            Some(Offer::EventForm(how)) => super::event_forms::open(how),
            Some(Offer::QuickEvent(thrown)) => super::quick_event::bring_back(thrown),
            None => {}
        }
    }

    /// Copies the toast into the properties and notifies those that changed; the serial last,
    /// so a view that restarts on it sees the new words.
    fn refresh(mut self: Pin<&mut Self>) {
        // `Ctrl+Z` takes back what only the toast can: a removed account, a message being sent.
        let undo = self.toasts.offers_own_undo();
        if acting::with(|acting| std::mem::replace(&mut acting.toast_undo, undo) != undo) {
            hub::acting_changed();
        }
        let ToastView {
            message,
            action_text,
            second_action_text,
            error,
            undoable,
            showing,
            serial,
            kind,
            spoken,
            held,
        } = self.toasts.view.clone();
        if self.message.to_string() != message {
            self.as_mut().rust_mut().message = QString::from(&message);
            self.as_mut().message_changed();
        }
        if self.action_text.to_string() != action_text {
            self.as_mut().rust_mut().action_text = QString::from(&action_text);
            self.as_mut().action_text_changed();
        }
        if self.second_action_text.to_string() != second_action_text {
            self.as_mut().rust_mut().second_action_text = QString::from(&second_action_text);
            self.as_mut().second_action_text_changed();
        }
        if self.error != error {
            self.as_mut().rust_mut().error = error;
            self.as_mut().error_changed();
        }
        if self.undoable != undoable {
            self.as_mut().rust_mut().undoable = undoable;
            self.as_mut().undoable_changed();
        }
        if self.kind.to_string() != kind {
            self.as_mut().rust_mut().kind = QString::from(kind);
            self.as_mut().kind_changed();
        }
        if self.spoken.to_string() != spoken {
            self.as_mut().rust_mut().spoken = QString::from(&spoken);
            self.as_mut().spoken_changed();
        }
        if self.held != held {
            self.as_mut().rust_mut().held = held;
            self.as_mut().held_changed();
        }
        if self.serial != serial {
            self.as_mut().rust_mut().serial = serial;
            self.as_mut().serial_changed();
            tracing::debug!(serial, error, undoable, kind, "toast shown");
        }
        if self.showing != showing {
            self.as_mut().rust_mut().showing = showing;
            self.as_mut().showing_changed();
            if !showing {
                tracing::debug!("toast gone");
            }
        }
    }
}
