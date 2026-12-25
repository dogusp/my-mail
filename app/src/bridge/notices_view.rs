//! What the main window reminds of (ARCHITECTURE §9.13; DESIGN §3.23, §3.24): automatic replies that go
//! out, a keyring that is not open (§3.48), mail links, the keys of the first days, and what was open when my-mail stopped. Plain Rust, tested
//! without Qt.

use my_mail_core::commands::{CommandId, command};
use my_mail_core::keys::{KeyReminder, KeysCommand, KeysEvent, KeysTask};
use my_mail_core::writing::{DraftId, WritingCommand, WritingEvent};
use my_mail_core::{
    AccountId, AppCommand, AppEvent, Command, Event, ImportCommand, KeyringState, MailLink,
    MessageId, ReadingCommand, ReadingEvent, Recipient, ReminderOf, RepliesCommand, RepliesEvent,
    Started, Stopped, Task, TaughtKey, Timestamp,
};

use super::acting::OpenFile;
use super::keys_view::reminder_words;
use super::mail_data::MailData;
use super::reading_view::{Notice, Offer};
use super::replies_text::reminder;
use super::when::Calendar;

/// Has the desktop open mail links in my-mail; for a terminal.
pub(crate) const LINK_COMMAND: &str =
    "xdg-settings set default-url-scheme-handler mailto io.github.dogusp.my-mail.desktop";

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(Command),
    Tell(Notice),
    /// The main window comes to the front, with the desktop's permission for that.
    Raise(String),
    /// The step about this key opens over the window.
    ShowKey(KeyReminder),
    /// The window opens Settings → Automatic replies.
    ShowReplies,
    /// A mail to what a link asks for, with the desktop's permission to put it in front.
    Write(Box<MailLink>, String),
    /// A new mail, with the same permission.
    New(String),
    /// The main window does this command.
    Run(CommandId),
    /// These were open when my-mail stopped, then.
    Drafts(Vec<DraftId>, Timestamp),
    Messages(Vec<MessageId>),
    /// A message that is a file gets a window, with the desktop's permission to put it in front.
    File(OpenFile, String),
}

/// What the object shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub(crate) struct Face {
    pub(crate) main_window: bool,
    pub(crate) keyring_text: &'static str,
    pub(crate) keyring_action: &'static str,
    /// The card "macOS will ask for your password" is wanted.
    pub(crate) warns_of_question: bool,
    pub(crate) replies_text: String,
    pub(crate) replies_action: &'static str,
    pub(crate) key_text: String,
    pub(crate) key_action: &'static str,
    pub(crate) key_can_wait: bool,
    pub(crate) ask_mail_links: bool,
    pub(crate) waiting_text: String,
    pub(crate) teach_keys: bool,
}

#[derive(Debug, Default)]
#[allow(clippy::struct_excessive_bools)] // each is asked on its own
pub(crate) struct NoticesView {
    data: MailData,
    /// Whether the sign-ins can be read.
    keyring: KeyringState,
    /// The user has said on the card what they want, and the core answers next.
    card_answered: bool,
    /// Whose automatic replies go out now.
    on: Vec<ReminderOf>,
    /// What is to be said of a key.
    key: Option<KeyReminder>,
    /// The main window is wanted: not when a mail link started my-mail.
    main_window: bool,
    ask_mail_links: bool,
    /// Whom the link that waits for an account is to.
    waiting: Option<Vec<Recipient>>,
    teach_keys: bool,
    /// my-mail stopped unexpectedly, and it is not known yet whether mail waits to be sent.
    look_for_unsent: bool,
}

/// The keys of the first days, as drawn: what they do, and which.
pub(crate) fn taught() -> [(&'static str, Vec<&'static str>); 5] {
    let first = |id| {
        command(id)
            .own_keys()
            .first()
            .copied()
            .into_iter()
            .collect()
    };
    TaughtKey::ALL.map(|key| match key {
        // The list's own keys: a list is walked through with them everywhere.
        TaughtKey::Move => ("Next and previous message", vec!["Up", "Down"]),
        TaughtKey::Archive => ("Archive", first(CommandId::Archive)),
        TaughtKey::Reply => ("Reply", first(CommandId::Reply)),
        TaughtKey::Search => ("Search", first(CommandId::Search)),
        TaughtKey::Palette => ("Do anything, by name", first(CommandId::CommandPalette)),
    })
}

/// The one of them a command's key is.
fn taught_by(id: CommandId) -> Option<TaughtKey> {
    match id {
        CommandId::NextMessage | CommandId::PreviousMessage => Some(TaughtKey::Move),
        CommandId::Archive => Some(TaughtKey::Archive),
        CommandId::Reply => Some(TaughtKey::Reply),
        CommandId::Search => Some(TaughtKey::Search),
        CommandId::CommandPalette => Some(TaughtKey::Palette),
        _ => None,
    }
}

/// What the bar about the keyring says, and its button; nothing while it is open.
const fn keyring(state: KeyringState) -> (&'static str, &'static str) {
    match state {
        // The card says it.
        KeyringState::Open | KeyringState::NewVersion => ("", ""),
        KeyringState::Locked => (
            "Your system's keyring is locked, so my-mail can't sign in. What is on this computer can be read; changes are kept.",
            "Unlock…",
        ),
        KeyringState::StillLocked => (
            "Still locked. Unlock the keyring when it suits you; until then no new mail comes.",
            "Unlock…",
        ),
        KeyringState::Missing => (
            "No keyring is running on this computer, so my-mail can't sign in. Start GNOME Keyring, KWallet or KeePassXC.",
            "Try again",
        ),
    }
}

fn app(command: AppCommand) -> Effect {
    Effect::Send(Command::App(command))
}

fn replies(command: RepliesCommand) -> Effect {
    Effect::Send(Command::Replies(command))
}

fn error(text: &str) -> Effect {
    Effect::Tell(Notice {
        text: text.to_owned(),
        offer: None,
        error: true,
        undoable: false,
    })
}

/// "Your message to sam@example.org and 2 others opens when an account is added."
fn waiting(to: &[Recipient]) -> String {
    let whom = match to {
        [] => String::new(),
        [one] => format!(" to {}", one.label()),
        [first, rest @ ..] => {
            let others = if rest.len() == 1 { "other" } else { "others" };
            format!(" to {} and {} {others}", first.label(), rest.len())
        }
    };
    format!("Your message{whom} opens when an account is added.")
}

impl NoticesView {
    /// `by_link`: a mail link started my-mail, and it is not known yet whether only that is wanted.
    pub(crate) fn new(by_link: bool) -> Self {
        Self {
            main_window: !by_link,
            ..Self::default()
        }
    }

    /// What is asked at the start.
    pub(crate) fn start() -> [Effect; 3] {
        [
            app(AppCommand::Ready),
            replies(RepliesCommand::Query),
            Effect::Send(Command::Keys(KeysTask::next(), KeysCommand::AskReminder)),
        ]
    }

    /// What an event changes; `None` when it is not about this.
    pub(crate) fn apply(&mut self, event: &Event) -> Option<Vec<Effect>> {
        match event {
            Event::Accounts(_) => {
                self.data.apply(event);
                // Their answers may still be on their way.
                self.on
                    .retain(|of| self.data.accounts().iter().any(|own| own.id == of.account));
                Some(Vec::new())
            }
            Event::Keyring(state) => {
                // Told again to whoever asks: the card doesn't come back with that.
                if self.keyring != *state {
                    self.keyring = *state;
                    self.card_answered = false;
                }
                Some(Vec::new())
            }
            Event::Replies(event) => self.of_replies(event),
            Event::App(event) => self.of_app(event),
            Event::Keys(KeysEvent::Reminder(reminder)) => {
                self.key = *reminder;
                Some(Vec::new())
            }
            Event::Reading(ReadingEvent::FromFile {
                message,
                path,
                name,
                activation,
            }) => Some(vec![Effect::File(
                OpenFile {
                    message: *message,
                    path: path.clone(),
                    name: name.as_str().to_owned(),
                },
                activation.clone().unwrap_or_default(),
            )]),
            // The dialog for old mail says what is wrong with it.
            Event::Reading(ReadingEvent::NoMessage { path, activation }) => {
                self.main_window = true;
                Some(vec![
                    Effect::Raise(activation.clone().unwrap_or_default()),
                    Effect::Send(Command::Import(ImportCommand::Take {
                        paths: vec![path.clone()],
                        into: None,
                    })),
                ])
            }
            Event::Writing(WritingEvent::Outbox(messages)) => {
                let looking = std::mem::take(&mut self.look_for_unsent);
                let first = messages.first().filter(|_| looking)?;
                let text = match messages.len() {
                    1 => "1 message is still waiting to send".to_owned(),
                    count => format!("{count} messages are still waiting to send"),
                };
                Some(vec![Effect::Tell(Notice {
                    text,
                    offer: Some(("Show", Offer::Outbox(first.draft))),
                    error: false,
                    undoable: false,
                })])
            }
            _ => None,
        }
    }

    fn of_replies(&mut self, event: &RepliesEvent) -> Option<Vec<Effect>> {
        Some(match event {
            RepliesEvent::On(on) => {
                self.on.clone_from(on);
                Vec::new()
            }
            RepliesEvent::TurnedOff { account } => {
                let undo = RepliesCommand::UndoTurnOff { account: *account };
                vec![Effect::Tell(Notice {
                    text: format!("Automatic replies are off in {}", self.data.name(*account)),
                    offer: Some(("Undo", Offer::Send(Command::Replies(undo)))),
                    error: false,
                    undoable: true,
                })]
            }
            RepliesEvent::TurnOffFailed { .. } => vec![error(
                "Couldn't turn off the automatic replies. They are still on.",
            )],
            RepliesEvent::UndoFailed { .. } => vec![error(
                "Couldn't turn the automatic replies on again. They are still off.",
            )],
            // What became of it is told when it is known.
            RepliesEvent::Unsure { off: true, .. } => {
                vec![error("my-mail isn't sure the automatic replies are off.")]
            }
            RepliesEvent::Unsure { off: false, .. } => vec![error(
                "my-mail isn't sure the automatic replies are on again.",
            )],
            _ => return None,
        })
    }

    fn of_app(&mut self, event: &AppEvent) -> Option<Vec<Effect>> {
        let raise = |view: &mut Self, activation: &Option<String>| {
            view.main_window = true;
            vec![Effect::Raise(activation.clone().unwrap_or_default())]
        };
        Some(match event {
            AppEvent::Started(started) => self.started(started),
            AppEvent::Write { link, activation } => {
                self.waiting = None;
                let activation = activation.clone().unwrap_or_default();
                vec![Effect::Write(link.clone(), activation)]
            }
            AppEvent::OpenFile { path, activation } => {
                vec![Effect::Send(Command::Reading(ReadingCommand::TakeFile {
                    path: path.clone(),
                    activation: activation.clone(),
                }))]
            }
            AppEvent::Task { task, activation } => match task {
                Task::NewMail => {
                    self.waiting = None;
                    vec![Effect::New(activation.clone().unwrap_or_default())]
                }
                Task::Search => {
                    let mut effects = raise(self, activation);
                    effects.push(Effect::Run(CommandId::Search));
                    effects
                }
            },
            AppEvent::LinkWaits { to } => {
                self.waiting = Some(to.clone());
                self.main_window = true;
                Vec::new()
            }
            AppEvent::BadLink { activation } | AppEvent::Raise { activation } => {
                raise(self, activation)
            }
            AppEvent::AskAboutMailLinks => {
                self.ask_mail_links = true;
                Vec::new()
            }
            AppEvent::TryMailLinkFailed => {
                vec![error("Couldn't ask the desktop to open a mail link.")]
            }
            AppEvent::KeysLearned => {
                self.teach_keys = false;
                Vec::new()
            }
            _ => return None,
        })
    }

    fn started(&mut self, started: &Started) -> Vec<Effect> {
        self.main_window |= !started.only_writing;
        self.teach_keys = started.teach_keys;
        let Some(Stopped {
            at,
            drafts,
            messages,
            ..
        }) = &started.stopped
        else {
            return Vec::new();
        };
        let mut effects = Vec::new();
        if !messages.is_empty() {
            effects.push(Effect::Messages(messages.clone()));
        }
        match &drafts[..] {
            [] => {}
            [_] => effects.push(Effect::Drafts(drafts.clone(), *at)),
            several => effects.push(Effect::Tell(Notice {
                text: format!(
                    "my-mail stopped unexpectedly. {} drafts were open.",
                    several.len()
                ),
                offer: Some(("Open them", Offer::OpenDrafts(drafts.clone(), *at))),
                error: false,
                undoable: false,
            })),
        }
        // One toast is enough: the drafts say that it stopped.
        if drafts.len() < 2 {
            self.look_for_unsent = true;
            effects.push(Effect::Send(Command::Writing(WritingCommand::QueryOutbox)));
        }
        effects
    }

    /// Something is said or asked there next.
    pub(crate) fn show_main_window(&mut self) -> Vec<Effect> {
        self.main_window = true;
        vec![Effect::Raise(String::new())]
    }

    /// The button of the bar about the keyring: the system's own window, or another look for one.
    pub(crate) fn act_on_keyring(&mut self) -> Vec<Effect> {
        if self.keyring == KeyringState::Open || self.card_answered {
            return Vec::new();
        }
        self.card_answered = self.warns();
        vec![Effect::Send(Command::UnlockKeyring)]
    }

    /// The card before macOS asks for the password is wanted.
    fn warns(&self) -> bool {
        self.keyring == KeyringState::NewVersion && !self.card_answered
    }

    /// "Not now" on that card.
    pub(crate) fn leave_keyring(&mut self) -> Vec<Effect> {
        if !self.warns() {
            return Vec::new();
        }
        self.card_answered = true;
        vec![Effect::Send(Command::LeaveKeyring)]
    }

    /// The button of the bar.
    pub(crate) fn act(&self) -> Vec<Effect> {
        match self.on[..] {
            [] => Vec::new(),
            [ReminderOf { account, .. }] => vec![replies(RepliesCommand::TurnOff { account })],
            _ => self.show(),
        }
    }

    /// The words of the bar.
    pub(crate) fn show(&self) -> Vec<Effect> {
        if self.on.is_empty() {
            return Vec::new();
        }
        vec![Effect::ShowReplies]
    }

    /// The button of the bar about a key.
    pub(crate) fn act_on_key(&self) -> Vec<Effect> {
        self.key.map(Effect::ShowKey).into_iter().collect()
    }

    /// "In a month".
    pub(crate) fn key_later(&mut self) -> Vec<Effect> {
        let Some(KeyReminder::NoBackup { key, .. }) = self.key else {
            return Vec::new();
        };
        vec![Effect::Send(Command::Keys(
            KeysTask::next(),
            KeysCommand::RemindLater { key },
        ))]
    }

    pub(crate) fn answer_links(&mut self) -> Vec<Effect> {
        if !std::mem::take(&mut self.ask_mail_links) {
            return Vec::new();
        }
        vec![app(AppCommand::MailLinksAnswered)]
    }

    /// The key of a command was pressed: what the core is told.
    pub(crate) fn key_used(&self, id: CommandId) -> Option<AppCommand> {
        let key = taught_by(id).filter(|_| self.teach_keys)?;
        Some(AppCommand::ShortcutUsed(key))
    }

    pub(crate) fn got_it(&mut self) -> Vec<Effect> {
        if !std::mem::take(&mut self.teach_keys) {
            return Vec::new();
        }
        vec![app(AppCommand::GotIt)]
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let name = |of: &ReminderOf| -> &str { self.name(of.account) };
        let (replies_text, replies_action) = reminder(calendar, &self.on, name);
        let (keyring_text, keyring_action) = keyring(self.keyring);
        let key = self
            .key
            .map(|key| reminder_words(key, &self.data, calendar));
        let (key_text, key_action, key_can_wait) = key.unwrap_or_default();
        Face {
            keyring_text,
            keyring_action,
            warns_of_question: self.warns(),
            key_text,
            key_action,
            key_can_wait,
            main_window: self.main_window,
            replies_text,
            replies_action,
            ask_mail_links: self.ask_mail_links,
            waiting_text: self.waiting.as_deref().map_or_else(String::new, waiting),
            teach_keys: self.teach_keys,
        }
    }

    fn name(&self, account: AccountId) -> &str {
        self.data.name(account)
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::{AccountKind, Problem, ProblemReason};

    use super::super::acting::tests::message;
    use super::super::mail_data::tests::account;
    use super::super::when::tests::{NOW, calendar};
    use super::*;

    fn at(hours: i64) -> Timestamp {
        Timestamp::from_unix_millis(NOW + hours * 3_600_000)
    }

    fn view() -> (NoticesView, AccountId, AccountId) {
        let work = account(AccountKind::WorkOrSchool, "alex@example.com");
        let own = account(AccountKind::Personal, "alex@example.org");
        let (work_id, own_id) = (work.id, own.id);
        let mut view = NoticesView::new(false);
        view.apply(&Event::Accounts(vec![work, own]));
        (view, work_id, own_id)
    }

    #[test]
    fn a_file_gets_a_window_or_the_dialog() {
        let (mut view, ..) = view();
        let path = std::path::PathBuf::from("/files/offer.eml");
        let activation = Some("token".to_owned());
        let open = AppEvent::OpenFile {
            path: path.clone(),
            activation: activation.clone(),
        };
        assert_eq!(
            told(&mut view, open),
            [Effect::Send(Command::Reading(ReadingCommand::TakeFile {
                path: path.clone(),
                activation: activation.clone(),
            }))]
        );
        let message = MessageId::from_raw(7).unwrap();
        let read = Event::Reading(ReadingEvent::FromFile {
            message,
            path: path.clone(),
            name: my_mail_core::SafeFileName::new("offer.eml"),
            activation: activation.clone(),
        });
        let file = OpenFile {
            message,
            path: path.clone(),
            name: "offer.eml".to_owned(),
        };
        assert_eq!(
            view.apply(&read),
            Some(vec![Effect::File(file, "token".to_owned())])
        );
        let none = Event::Reading(ReadingEvent::NoMessage {
            path: path.clone(),
            activation,
        });
        assert_eq!(
            view.apply(&none),
            Some(vec![
                Effect::Raise("token".to_owned()),
                Effect::Send(Command::Import(ImportCommand::Take {
                    paths: vec![path],
                    into: None,
                })),
            ])
        );
        assert!(view.face(&calendar(NOW)).main_window);
        assert_eq!(view.show_main_window(), [Effect::Raise(String::new())]);
    }

    fn told(view: &mut NoticesView, event: AppEvent) -> Vec<Effect> {
        view.apply(&Event::App(event)).expect("an event of this")
    }

    fn on(view: &mut NoticesView, accounts: &[AccountId]) {
        let on = accounts.iter().map(|account| ReminderOf {
            account: *account,
            until: Some(at(22)),
        });
        view.apply(&Event::Replies(RepliesEvent::On(on.collect())));
    }

    fn draft(number: usize) -> Option<DraftId> {
        DraftId::from_raw(i64::try_from(number).ok()?)
    }

    fn stopped(drafts: usize, messages: Vec<MessageId>) -> AppEvent {
        AppEvent::Started(Started {
            stopped: Some(Stopped {
                at: at(-1),
                signal: None,
                drafts: (1..=drafts).filter_map(draft).collect(),
                messages,
            }),
            ..Started::default()
        })
    }

    #[test]
    fn a_keyring_that_is_not_open_has_a_bar_until_it_is() {
        let (mut view, ..) = view();
        assert_eq!(view.act_on_keyring(), [] as [Effect; 0]);
        assert_eq!(view.face(&calendar(NOW)).keyring_text, "");
        for (state, words, action) in [
            (
                KeyringState::Locked,
                "Your system's keyring is locked, so my-mail can't sign in. What is on this computer can be read; changes are kept.",
                "Unlock…",
            ),
            (
                KeyringState::StillLocked,
                "Still locked. Unlock the keyring when it suits you; until then no new mail comes.",
                "Unlock…",
            ),
            (
                KeyringState::Missing,
                "No keyring is running on this computer, so my-mail can't sign in. Start GNOME Keyring, KWallet or KeePassXC.",
                "Try again",
            ),
        ] {
            assert_eq!(view.apply(&Event::Keyring(state)), Some(Vec::new()));
            let face = view.face(&calendar(NOW));
            assert_eq!((face.keyring_text, face.keyring_action), (words, action));
            // Every press is a new try.
            for _ in 0..2 {
                assert_eq!(
                    view.act_on_keyring(),
                    [Effect::Send(Command::UnlockKeyring)]
                );
            }
        }
        view.apply(&Event::Keyring(KeyringState::Open));
        let face = view.face(&calendar(NOW));
        assert_eq!((face.keyring_text, face.keyring_action), ("", ""));
    }

    #[test]
    fn the_card_comes_before_the_system_asks_and_once() {
        let new_version = Event::Keyring(KeyringState::NewVersion);
        for goes_on in [true, false] {
            let (mut view, ..) = view();
            assert_eq!(view.leave_keyring(), [] as [Effect; 0]);
            view.apply(&new_version);
            let face = view.face(&calendar(NOW));
            assert!(face.warns_of_question);
            assert_eq!(face.keyring_text, "", "the card says it");
            let (effects, command) = if goes_on {
                (view.act_on_keyring(), Command::UnlockKeyring)
            } else {
                (view.leave_keyring(), Command::LeaveKeyring)
            };
            assert_eq!(effects, [Effect::Send(command)]);
            // It is told again to whoever asks for the accounts meanwhile.
            view.apply(&new_version);
            assert!(!view.face(&calendar(NOW)).warns_of_question);
            assert_eq!(view.act_on_keyring(), [] as [Effect; 0]);
            assert_eq!(view.leave_keyring(), [] as [Effect; 0]);
            // The bar goes on from there.
            view.apply(&Event::Keyring(KeyringState::Locked));
            let face = view.face(&calendar(NOW));
            assert!(!face.warns_of_question && face.keyring_action == "Unlock…");
            assert_eq!(view.act_on_keyring().len(), 1);
        }
    }

    #[test]
    fn one_account_is_turned_off_in_the_bar_and_several_are_shown() {
        let (mut view, work, own) = view();
        assert!(view.act().is_empty() && view.show().is_empty());
        on(&mut view, &[work]);
        let face = view.face(&calendar(NOW));
        assert_eq!(face.replies_text, "Automatic replies on until Fri 08:00");
        assert_eq!(face.replies_action, "Turn off");
        assert_eq!(view.show(), [Effect::ShowReplies]);
        let off = RepliesCommand::TurnOff { account: work };
        assert_eq!(view.act(), [replies(off)]);

        on(&mut view, &[work, own]);
        let face = view.face(&calendar(NOW));
        assert_eq!(
            face.replies_text,
            "Automatic replies are on in Work and Personal."
        );
        assert_eq!(face.replies_action, "Show");
        assert_eq!(view.act(), [Effect::ShowReplies]);
        // One of them is removed.
        let left = my_mail_core::AccountSummary {
            id: own,
            ..account(AccountKind::Personal, "alex@example.org")
        };
        view.apply(&Event::Accounts(vec![left]));
        assert_eq!(view.face(&calendar(NOW)).replies_action, "Turn off");
        on(&mut view, &[]);
        assert_eq!(view.face(&calendar(NOW)).replies_text, "");
    }

    #[test]
    fn turning_off_can_be_taken_back() {
        let (mut view, account, _) = view();
        let effects = view.apply(&Event::Replies(RepliesEvent::TurnedOff { account }));
        let Some([Effect::Tell(notice)]) = effects.as_deref() else {
            panic!("a toast");
        };
        assert_eq!(notice.text, "Automatic replies are off in Work");
        let undo = Command::Replies(RepliesCommand::UndoTurnOff { account });
        assert_eq!(notice.offer, Some(("Undo", Offer::Send(undo))));
        assert!(notice.undoable && !notice.error);
        let problem = Problem {
            reason: ProblemReason::Offline,
            details: String::new(),
        };
        for (event, words) in [
            (
                RepliesEvent::TurnOffFailed {
                    account,
                    problem: problem.clone(),
                },
                "Couldn't turn off the automatic replies. They are still on.",
            ),
            (
                RepliesEvent::UndoFailed { account, problem },
                "Couldn't turn the automatic replies on again. They are still off.",
            ),
            (
                RepliesEvent::Unsure { account, off: true },
                "my-mail isn't sure the automatic replies are off.",
            ),
            (
                RepliesEvent::Unsure {
                    account,
                    off: false,
                },
                "my-mail isn't sure the automatic replies are on again.",
            ),
        ] {
            let effects = view.apply(&Event::Replies(event));
            assert_eq!(effects, Some(vec![error(words)]));
        }
        assert_eq!(
            view.apply(&Event::Replies(RepliesEvent::Zones(vec![]))),
            None
        );
    }

    #[test]
    fn a_link_opens_only_the_writing_window() {
        let mut view = NoticesView::new(true);
        assert!(!view.face(&calendar(NOW)).main_window, "until it is known");
        let started = Started {
            only_writing: true,
            ..Started::default()
        };
        assert_eq!(
            told(&mut view, AppEvent::Started(started)),
            [] as [Effect; 0]
        );
        assert!(!view.face(&calendar(NOW)).main_window);
        let link = Box::new(MailLink::parse("mailto:sam@example.org").expect("a link"));
        let write = AppEvent::Write {
            link: link.clone(),
            activation: Some("token".to_owned()),
        };
        assert_eq!(
            told(&mut view, write),
            [Effect::Write(link, "token".to_owned())]
        );
        let raise = AppEvent::Raise { activation: None };
        assert_eq!(told(&mut view, raise), [Effect::Raise(String::new())]);
        assert!(view.face(&calendar(NOW)).main_window, "started again");
    }

    #[test]
    fn without_an_account_a_link_waits() {
        let mut view = NoticesView::new(true);
        told(&mut view, AppEvent::Started(Started::default()));
        assert!(view.face(&calendar(NOW)).main_window);
        let link = |text| MailLink::parse(text).expect("a link");
        for (text, words) in [
            (
                "mailto:sam@example.org",
                "Your message to sam@example.org opens when an account is added.",
            ),
            (
                "mailto:sam@example.org,b@example.org",
                "Your message to sam@example.org and 1 other opens when an account is added.",
            ),
            (
                "mailto:sam@example.org,b@example.org,c@example.org",
                "Your message to sam@example.org and 2 others opens when an account is added.",
            ),
            (
                "mailto:?subject=x",
                "Your message opens when an account is added.",
            ),
        ] {
            let to = link(text).to;
            assert_eq!(
                told(&mut view, AppEvent::LinkWaits { to }),
                [] as [Effect; 0]
            );
            assert_eq!(view.face(&calendar(NOW)).waiting_text, words);
        }
        let write = AppEvent::Write {
            link: Box::new(link("mailto:sam@example.org")),
            activation: None,
        };
        assert_eq!(told(&mut view, write).len(), 1);
        assert_eq!(view.face(&calendar(NOW)).waiting_text, "");
        let bad = AppEvent::BadLink {
            activation: Some("token".to_owned()),
        };
        assert_eq!(told(&mut view, bad), [Effect::Raise("token".to_owned())]);
    }

    #[test]
    fn the_question_about_links_is_answered_once() {
        let (mut view, ..) = view();
        assert_eq!(view.answer_links(), [] as [Effect; 0]);
        let task = |task| AppEvent::Task {
            task,
            activation: Some("token".to_owned()),
        };
        let new = told(&mut view, task(Task::NewMail));
        assert_eq!(new, [Effect::New("token".to_owned())]);
        let search = told(&mut view, task(Task::Search));
        assert_eq!(
            search,
            [
                Effect::Raise("token".to_owned()),
                Effect::Run(CommandId::Search)
            ]
        );
        told(&mut view, AppEvent::AskAboutMailLinks);
        assert!(view.face(&calendar(NOW)).ask_mail_links);
        assert_eq!(view.answer_links(), [app(AppCommand::MailLinksAnswered)]);
        assert!(!view.face(&calendar(NOW)).ask_mail_links);
        assert_eq!(view.answer_links(), [] as [Effect; 0]);
        let failed = told(&mut view, AppEvent::TryMailLinkFailed);
        assert_eq!(
            failed,
            [error("Couldn't ask the desktop to open a mail link.")]
        );
    }

    #[test]
    fn the_keys_are_taught_until_they_are_known() {
        let names = taught().map(|(name, keys)| (name, keys.join(" ")));
        assert_eq!(
            names.each_ref().map(|(name, keys)| (*name, keys.as_str())),
            [
                ("Next and previous message", "Up Down"),
                ("Archive", command(CommandId::Archive).shown_keys()),
                ("Reply", "Ctrl+R"),
                ("Search", command(CommandId::Search).shown_keys()),
                ("Do anything, by name", "Ctrl+K"),
            ]
        );
        let (mut view, ..) = view();
        assert!(view.key_used(CommandId::Archive).is_none(), "not taught");
        assert_eq!(view.got_it(), [] as [Effect; 0]);
        let teach = || {
            AppEvent::Started(Started {
                teach_keys: true,
                ..Started::default()
            })
        };
        told(&mut view, teach());
        for (id, key) in [
            (CommandId::NextMessage, TaughtKey::Move),
            (CommandId::PreviousMessage, TaughtKey::Move),
            (CommandId::Archive, TaughtKey::Archive),
            (CommandId::Reply, TaughtKey::Reply),
            (CommandId::Search, TaughtKey::Search),
            (CommandId::CommandPalette, TaughtKey::Palette),
        ] {
            assert_eq!(view.key_used(id), Some(AppCommand::ShortcutUsed(key)));
        }
        assert!(view.key_used(CommandId::Delete).is_none());
        told(&mut view, AppEvent::KeysLearned);
        assert!(!view.face(&calendar(NOW)).teach_keys);
        told(&mut view, teach());
        assert_eq!(view.got_it(), [app(AppCommand::GotIt)]);
        assert!(!view.face(&calendar(NOW)).teach_keys);
    }

    #[test]
    fn what_was_open_comes_back_after_a_crash() {
        let (mut view, ..) = view();
        let query = Effect::Send(Command::Writing(WritingCommand::QueryOutbox));
        assert_eq!(told(&mut view, stopped(0, vec![])), [query]);
        let messages = vec![message(3), message(5)];
        let effects = told(&mut view, stopped(1, messages.clone()));
        assert_eq!(effects[0], Effect::Messages(messages));
        assert!(matches!(&effects[1], Effect::Drafts(drafts, when)
            if drafts.len() == 1 && *when == at(-1)));
        let effects = told(&mut view, stopped(3, vec![]));
        let [Effect::Tell(notice)] = &effects[..] else {
            panic!("a toast");
        };
        assert_eq!(
            notice.text,
            "my-mail stopped unexpectedly. 3 drafts were open."
        );
        assert!(
            matches!(&notice.offer, Some(("Open them", Offer::OpenDrafts(drafts, _)))
            if drafts.len() == 3)
        );
    }

    /// What is told when the outbox has `count` messages after this start.
    fn waiting_after(
        view: &mut NoticesView,
        stopped: AppEvent,
        count: usize,
    ) -> Option<Vec<Effect>> {
        told(view, stopped);
        let waiting = |number| my_mail_core::writing::OutboxMessage {
            draft: draft(number).unwrap(),
            account: AccountId::random(),
            people: Vec::new(),
            subject: String::new(),
            queued_at: at(-1),
            state: my_mail_core::writing::OutboxState::Waiting,
            is_about_meeting: false,
        };
        view.apply(&Event::Writing(WritingEvent::Outbox(
            (1..=count).map(waiting).collect(),
        )))
    }

    #[test]
    fn after_a_crash_it_tells_what_is_still_waiting_to_send() {
        for (drafts, count, words) in [
            (0, 1, Some("1 message is still waiting to send")),
            (1, 3, Some("3 messages are still waiting to send")),
            (0, 0, None),
            // The toast about the drafts is enough.
            (2, 1, None),
        ] {
            let (mut view, ..) = view();
            let effects = waiting_after(&mut view, stopped(drafts, vec![]), count);
            let told = effects.as_deref().map(|effects| match effects {
                [Effect::Tell(notice)] => {
                    assert!(matches!(notice.offer, Some(("Show", Offer::Outbox(_)))));
                    notice.text.as_str()
                }
                other => panic!("{other:?}"),
            });
            assert_eq!(told, words, "{drafts} drafts, {count} waiting");
            // Said once: what changes in the outbox later is no news of the crash.
            let later = view.apply(&Event::Writing(WritingEvent::Outbox(vec![])));
            assert_eq!(later, None);
        }
        // An ordinary start says nothing.
        let (mut view, ..) = view();
        let started = AppEvent::Started(Started::default());
        assert_eq!(waiting_after(&mut view, started, 2), None);
    }

    #[test]
    fn other_events_are_not_for_it() {
        let (mut view, ..) = view();
        assert_eq!(
            view.apply(&Event::App(AppEvent::Details(String::new()))),
            None
        );
        assert_eq!(
            view.apply(&Event::AccountRemoved(account(
                AccountKind::Personal,
                "alex@example.org"
            ))),
            None
        );
        assert_eq!(NoticesView::start()[0], app(AppCommand::Ready));
    }
}
