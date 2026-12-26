//! What Settings → Encryption shows and does (ARCHITECTURE §9.18; DESIGN §3.41): a row for each account, when the passphrase is
//! asked for, and the one step that is open over it: the first key, its backup, a file, one's own key, removing it. Plain Rust,
//! tested without Qt.
//!
//! **An answer belongs to one dialog.** Everything that is asked of the core has a number, and its answer changes the dialog that
//! waits for just that number. What comes for a dialog that was closed is told in a toast, if it has to be told, and touches no other.
//!
//! **What is secret goes with its dialog.** Passphrases are only in the [`Piece`] of work that is open. Every way out of a dialog and
//! into another goes through [`Piece::turn`], which drops all of it: what was typed is wiped, and a file chooser that is still open
//! answers nobody.

use std::collections::BTreeSet;
use std::path::PathBuf;

use my_mail_core::keys::{
    AskPassphrase, DamagedFile, KeyFacts, KeyKind, KeyReminder, KeyRow, KeyState, KeyTrouble,
    KeysCommand, KeysDone, KeysEvent, KeysPage, KeysTask, KeysWork, OwnKeyId, passphrase_trouble,
};
use my_mail_core::{
    AccountId, Chosen, Command, DisplayName, Event, FileChoice, InsideEncrypted, ParentWindow,
    SafeFileName, SearchCommand, SearchEvent, TypedPassword, address_key,
};

use super::keys_piece::{Choosing, Doing, From, Piece, Step, Then, WordsFor};
use super::keys_text::{
    Asked, BLOCKED, NO_DATA, NOT_HERE, PASSPHRASE_GONE, blocked, calendar_seconds, day, groups,
    left_out, lost_with_key, near_day, needed_by_messages, not_backed_up, not_deleted,
    spoken_groups, trouble, whose_made,
};
use super::mail_data::MailData;
use super::reading_view::Notice;
use super::when::Calendar;

/// The file chooser's requests of this object: no other uses these numbers.
const FIRST_REQUEST: u64 = 11 << 32;

const FINDS_OUTSIDE: &str = "Off: search finds encrypted messages by sender, date and subject.";
const FINDS_INSIDE: &str = "On: it finds them by their words too. Whoever can open your files on this computer could then read them. \
     Only messages you have opened since then are found by their words. Switching it off deletes the kept text at once.";

const KEY_IS_READY: &str = "Your key is ready. Save it now, on something other than this computer.";

/// How the lines of older keys are called, before their place.
const OLD: &str = "old-";

/// What the object does after a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    Send(Command),
    Tell(Notice),
}

/// An account and its key.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct AccountRow {
    /// "Work"; the address when the account has no other name.
    pub(crate) name: String,
    /// The address beside the name.
    pub(crate) address: String,
    pub(crate) icon: &'static str,
    pub(crate) text: String,
    pub(crate) warning: String,
    pub(crate) action: &'static str,
}

/// A line of one's own key: what it is, and what can be done.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Line {
    /// For what is pressed.
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) action: &'static str,
    /// The key itself, in groups of four, and how each line of them is read.
    pub(crate) groups: Vec<Vec<String>>,
    pub(crate) spoken: Vec<String>,
}

impl Line {
    fn new(id: &str, name: &str, text: String, action: &'static str) -> Self {
        Self {
            id: id.to_owned(),
            name: name.to_owned(),
            text,
            action,
            ..Self::default()
        }
    }
}

/// "Find encrypted mail by its text", with its price.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Inside {
    pub(crate) is_on: bool,
    /// It can be switched: how it stands is known, and nothing is under way.
    pub(crate) is_ready: bool,
    pub(crate) text: &'static str,
    /// What went wrong the last time.
    pub(crate) problem: &'static str,
}

impl Inside {
    /// `None` as long as the core has not said it, or has not answered to the last change yet.
    fn of(state: Option<InsideEncrypted>, is_wanted: bool) -> Self {
        let face = |is_on, problem| Self {
            is_on,
            is_ready: true,
            text: if is_on { FINDS_INSIDE } else { FINDS_OUTSIDE },
            problem,
        };
        match state {
            None => Self {
                is_ready: false,
                ..face(is_wanted, "")
            },
            Some(InsideEncrypted::Off) => face(false, ""),
            Some(InsideEncrypted::On) => face(true, ""),
            Some(InsideEncrypted::Leaving) => Self {
                is_ready: false,
                text: "Deleting the kept text…",
                ..face(false, "")
            },
            Some(InsideEncrypted::NotLeft) => face(
                true,
                "Not all of the kept text could be deleted, so this is still on. The disk may be full. Try again.",
            ),
            Some(InsideEncrypted::NotOn) => face(
                false,
                "Couldn't switch this on. The disk may be full. Try again.",
            ),
        }
    }
}

/// What the object shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // one flag per property
pub(crate) struct Face {
    pub(crate) rows: Vec<AccountRow>,
    pub(crate) ask_when: i32,
    pub(crate) people: String,
    /// How many damaged files with keys are kept.
    pub(crate) damaged_files: i32,
    pub(crate) can_work: bool,
    pub(crate) inside: Inside,
    pub(crate) failure: String,
    pub(crate) failure_details: String,
    pub(crate) step: &'static str,
    /// Another number each time what was typed has done its duty: every field for a passphrase empties itself then.
    pub(crate) piece: i32,
    /// Another number for each step that begins, of the same kind too.
    pub(crate) turns: i32,
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) busy: bool,
    pub(crate) busy_text: &'static str,
    pub(crate) problem: String,
    pub(crate) passphrase_problem: String,
    pub(crate) notice: String,
    pub(crate) file_name: String,
    pub(crate) file_note: &'static str,
    pub(crate) needs_password: bool,
    pub(crate) lines: Vec<Line>,
    pub(crate) first_key: bool,
    pub(crate) send_along: bool,
    pub(crate) can_publish: bool,
}

#[derive(Debug, Default)]
pub(crate) struct KeysView {
    data: MailData,
    page: Option<KeysPage>,
    /// Whether encrypted mail is found by its text; `None` until the core says so, and says so again after a change.
    inside: Option<InsideEncrypted>,
    /// What the user switched it to last.
    wants_inside: bool,
    /// Whether the user looks at the page now.
    is_shown: bool,
    /// What is open, and all that belongs to it.
    piece: Piece,
    /// What was asked when the question before a key is removed opened last, and how many messages were opened with the key, once that is
    /// known.
    counting: Option<(KeysTask, Option<u32>)>,
    /// The keys that are being made, whether their dialog is open or not: a key can't be half made, so closing the dialog doesn't call
    /// it off, and no second one is begun for the same account.
    making: Vec<(AccountId, KeysTask)>,
    requests: u64,
    effects: Vec<Effect>,
}

fn ended(facts: &KeyFacts, calendar: &Calendar) -> bool {
    facts
        .until
        .is_some_and(|until| until <= calendar_seconds(calendar))
}

/// The part that is kept elsewhere is why it can't.
fn lacks(facts: &KeyFacts, can: bool, calendar: &Calendar) -> bool {
    !can && !facts.missing.is_empty() && !facts.is_withdrawn && !ended(facts, calendar)
}

impl KeysView {
    pub(crate) fn take_effects(&mut self) -> Vec<Effect> {
        std::mem::take(&mut self.effects)
    }

    fn send(&mut self, command: KeysCommand) -> KeysTask {
        let task = KeysTask::next();
        self.effects
            .push(Effect::Send(Command::Keys(task, command)));
        task
    }

    fn tell(&mut self, text: String) {
        self.effects.push(Effect::Tell(Notice::error(text)));
    }

    /// Asks the core to do something the open step waits for.
    fn work(&mut self, what: KeysWork, command: KeysCommand) {
        self.work_again(what, command, None);
    }

    /// The same, for what may have to wait until a key is unlocked.
    fn work_again(&mut self, what: KeysWork, command: KeysCommand, again: Option<Then>) {
        let task = self.send(command);
        self.piece.begin(Doing { task, what, again });
    }

    // ----- What the core says -----

    pub(crate) fn apply(&mut self, event: &Event) {
        match event {
            Event::Accounts(_) => {
                self.data.apply(event);
                self.leave_a_removed_account();
            }
            Event::Keys(KeysEvent::Page(page)) => {
                // The page can come before the accounts do: a key that nobody writes with any more was one of a removed account.
                let had_one = self.is_step_of(|row| !row.accounts.is_empty());
                self.page = Some(page.clone());
                if had_one && self.is_step_of(|row| row.accounts.is_empty()) {
                    self.close();
                }
                self.leave_what_is_gone();
            }
            Event::Keys(KeysEvent::Done { task, done }) => self.done(*task, done),
            Event::Keys(KeysEvent::NotDone { task, what, why }) => {
                self.not_done(*task, *what, why);
            }
            Event::Keys(KeysEvent::Counted { task, messages }) => {
                if let Some((asked, count)) = &mut self.counting
                    && asked == task
                {
                    *count = Some(*messages);
                }
            }
            Event::FileChosen { request, chosen } => self.chosen(*request, chosen),
            Event::Search(SearchEvent::InsideEncrypted(state)) => self.inside = Some(*state),
            _ => {}
        }
    }

    /// A step about a key that another my-mail removed.
    fn leave_what_is_gone(&mut self) {
        let key = match self.piece.step() {
            Some(
                Step::Manage { key, .. }
                | Step::Remove(key)
                | Step::RemoveAnyway { key, .. }
                | Step::Blocked(key)
                | Step::Unlock { key, .. },
            ) => *key,
            Some(Step::Damaged(_)) => return self.ask_anew(),
            _ => return,
        };
        if self.piece.work().is_none() && self.row(key).is_none() {
            self.close();
        }
    }

    /// Whether the open dialog is about a key like this.
    fn is_step_of(&self, wanted: impl Fn(&KeyRow) -> bool) -> bool {
        let is_wanted = |key: &OwnKeyId| self.row(*key).is_some_and(&wanted);
        match self.piece.step() {
            Some(
                Step::Backup { key, .. }
                | Step::Manage { key, .. }
                | Step::Remove(key)
                | Step::RemoveAnyway { key, .. }
                | Step::Blocked(key)
                | Step::Unlock { key, .. },
            ) => is_wanted(key),
            Some(Step::Ready { keys, .. }) => keys.iter().any(is_wanted),
            _ => false,
        }
    }

    /// A dialog of an account that isn't here any more closes, and what was typed goes with it.
    fn leave_a_removed_account(&mut self) {
        let is_here = |account: &AccountId| self.data.account(*account).is_some();
        let is_over = match self.piece.step() {
            // A file may be being chosen without a dialog.
            None => self.piece.is_choosing() && self.data.accounts().is_empty(),
            Some(Step::Limits(account) | Step::Start(account)) => {
                account.is_some_and(|account| !is_here(&account))
            }
            Some(Step::Words(WordsFor::Make(account))) => !is_here(account),
            Some(Step::Words(WordsFor::BringIn | WordsFor::Asks(_)) | Step::File { .. }) => {
                self.data.accounts().is_empty()
            }
            // It is about no account.
            Some(Step::Damaged(_)) => false,
            Some(_) => {
                self.is_step_of(|row| !row.accounts.is_empty() && !row.accounts.iter().any(is_here))
            }
        };
        if is_over {
            self.close();
        }
    }

    fn done(&mut self, task: KeysTask, done: &KeysDone) {
        match done {
            KeysDone::Published { key, is_asked } => {
                if *is_asked {
                    let address = self.address_of(*key);
                    let text =
                        format!("Check your mail: keys.openpgp.org asks you to confirm {address}.");
                    self.effects.push(Effect::Tell(Notice {
                        error: false,
                        ..Notice::error(text)
                    }));
                }
                return;
            }
            KeysDone::Asks { asks, left } => return self.asks_now(task, *asks, left),
            KeysDone::Made { .. } => self.making.retain(|(_, made)| *made != task),
            _ => {}
        }
        let Some(doing) = self.piece.take_work(task) else {
            return self.done_unseen(done);
        };
        match done {
            KeysDone::Made { key, .. } => {
                self.piece.turn(Some(Step::Backup {
                    key: *key,
                    from: From::FirstKey,
                }));
            }
            KeysDone::BroughtIn {
                keys,
                before,
                not_taken,
                left_out: left,
            } => self.brought_in(keys, before, not_taken, left),
            KeysDone::BackedUp(key) => {
                let Some(Then::BackUp { to, from, .. }) = doing.again else {
                    return;
                };
                let name = to.file_name().unwrap_or_default().to_string_lossy();
                self.after_backup(*key, from, Some(&SafeFileName::new(&name)));
            }
            KeysDone::Unlocked(key) => {
                if let Some(Step::Unlock { then, .. }) = self.piece.step().cloned() {
                    self.go_on(*key, then);
                }
            }
            KeysDone::Removed(_) | KeysDone::DamagedDeleted => self.close(),
            // The page has the new end.
            _ => {}
        }
    }

    /// The dialog it was for was closed. The page shows what became of it, and what the user has to know besides is told.
    fn done_unseen(&mut self, done: &KeysDone) {
        match done {
            // Nobody has a key without having been told, and that it needs a backup. Where the user isn't at his keys, no dialog comes
            // over what he does.
            KeysDone::Made { key, .. } if self.is_shown && self.piece.step().is_none() => {
                self.piece.turn(Some(Step::Backup {
                    key: *key,
                    from: From::FirstKey,
                }));
            }
            KeysDone::Made { .. } => self.effects.push(Effect::Tell(Notice {
                error: false,
                ..Notice::error(KEY_IS_READY.to_owned())
            })),
            KeysDone::BroughtIn {
                keys,
                before,
                not_taken,
                ..
            } if keys.is_empty() && before.is_empty() => {
                if let Some(why) = not_taken.first() {
                    self.tell(trouble(why, Asked::File));
                }
            }
            _ => {}
        }
    }

    fn brought_in(
        &mut self,
        keys: &[OwnKeyId],
        before: &[OwnKeyId],
        not_taken: &[KeyTrouble],
        left: &[my_mail_core::keys::LeftOut],
    ) {
        let all: Vec<OwnKeyId> = keys.iter().chain(before).copied().collect();
        let mut said = left_out(left, !all.is_empty());
        if !not_taken.is_empty() {
            let title = match (all.len(), not_taken.len()) {
                (0, _) => "No key could be taken from this file".to_owned(),
                (_, 1) => "1 key was left out".to_owned(),
                (_, count) => format!("{count} keys were left out"),
            };
            let mut reasons: Vec<String> = not_taken
                .iter()
                .map(|why| trouble(why, Asked::File))
                .collect();
            reasons.dedup();
            said.push((title, reasons.join(" ")));
        }
        self.piece.turn(Some(Step::Ready {
            keys: all,
            saved_as: String::new(),
            left_out: said,
        }));
    }

    /// Where the way goes on after a backup, or without one.
    fn after_backup(&mut self, key: OwnKeyId, from: From, saved_as: Option<&SafeFileName>) {
        self.piece.turn(match from {
            From::FirstKey => Some(Step::Ready {
                keys: vec![key],
                saved_as: saved_as.map_or_else(String::new, |name| name.as_str().to_owned()),
                left_out: Vec::new(),
            }),
            From::Manage => Some(Step::managed(key)),
            From::Remove => Some(self.removal(key)),
            From::Reminder => None,
        });
        self.count_messages();
    }

    /// The setting is changed; keys that couldn't follow are asked for, one after the other.
    fn asks_now(&mut self, task: KeysTask, asks: AskPassphrase, left: &[(OwnKeyId, KeyTrouble)]) {
        let doing = self.piece.take_work(task);
        let was_shown = doing.is_some();
        // Without a dialog of its own it may open one, but not over another.
        let was_asked = self.piece.take_asking(task) && self.piece.step().is_none();
        let words = match doing.and_then(|doing| doing.again) {
            Some(Then::Asks { words, .. }) => words,
            _ => None,
        };
        if (was_shown || was_asked)
            && let Some((key, _)) = left.iter().find(|(_, why)| *why == KeyTrouble::Ask)
        {
            self.piece.turn(Some(Step::Unlock {
                key: *key,
                then: Then::Asks { asks, words },
            }));
            return;
        }
        if was_shown {
            self.close();
        }
        if let Some((_, why)) = left.first() {
            let why = trouble(why, Asked::Key);
            self.tell(why);
        }
    }

    fn not_done(&mut self, task: KeysTask, what: KeysWork, why: &KeyTrouble) {
        self.making.retain(|(_, made)| *made != task);
        self.piece.take_asking(task);
        let doing = self.piece.take_work(task);
        let is_waited_for = doing.is_some();
        // It holds a passphrase, and goes here unless the key only has to be unlocked.
        let again = doing.and_then(|doing| doing.again);
        match what {
            // Other objects look for keys, and have the page of others' keys.
            KeysWork::Look
            | KeysWork::AddFromFile
            | KeysWork::UseFound
            | KeysWork::AddPeople
            | KeysWork::SayOfKey
            | KeysWork::AlwaysEncrypt
            | KeysWork::SavePublic
            | KeysWork::RemovePerson
            | KeysWork::TrustCompany(_)
            | KeysWork::RemoveCompany(_)
            | KeysWork::UndoRemoval => {}
            KeysWork::Publish(_) | KeysWork::Choose(_) => {
                self.tell(trouble(why, Asked::Key));
            }
            // Nobody asked for it, so nobody can try it again: my-mail does.
            KeysWork::Upkeep => self.tell(match why {
                KeyTrouble::Failed => NOT_HERE.to_owned(),
                why => trouble(why, Asked::Key),
            }),
            KeysWork::BackUp(key) | KeysWork::Renew(key)
                if *why == KeyTrouble::Ask && again.is_some() =>
            {
                self.piece
                    .turn(again.map(|then| Step::Unlock { key, then }));
            }
            KeysWork::BackUp(_) => match why {
                KeyTrouble::Easy(_) | KeyTrouble::TooShort if is_waited_for => {
                    self.piece.passphrase_problem = Some(why.clone());
                }
                why => self.say(is_waited_for, not_backed_up(why)),
            },
            KeysWork::BringIn => {
                if let (
                    true,
                    Some(Step::File {
                        is_asked,
                        why: at,
                        mine,
                        ..
                    }),
                ) = (is_waited_for, self.piece.step_mut())
                {
                    // Every file is tried without a password first, so the first "no" is only a question.
                    let is_question = *why == KeyTrouble::WrongPassphrase && !*is_asked;
                    *at = (!is_question).then(|| why.clone());
                    *is_asked = *is_asked || *why == KeyTrouble::WrongPassphrase;
                    if *why != KeyTrouble::WrongPassphrase {
                        // Another file asks for it anew.
                        *mine = None;
                    }
                } else {
                    self.tell(trouble(why, Asked::File));
                }
            }
            KeysWork::AskWhen => {
                if *why == KeyTrouble::NoPassphrase {
                    return;
                }
                self.say(is_waited_for, trouble(why, Asked::Key));
            }
            // It was found just now, or the page didn't know of it yet.
            KeysWork::Remove(key) if is_waited_for => match why {
                KeyTrouble::InDamagedFile => self.piece.turn(Some(Step::Blocked(key))),
                // What the user doesn't know of would be lost with it: it is asked, or asked again.
                KeyTrouble::NeededByDrafts(lost) => {
                    let lost = lost.clone();
                    self.piece.turn(Some(Step::RemoveAnyway { key, lost }));
                }
                _ => self.say(true, trouble(why, Asked::Key)),
            },
            KeysWork::DeleteDamaged => {
                self.say(is_waited_for, not_deleted(why, self.damaged_files()));
                // The page can have come before the answer.
                self.ask_anew();
            }
            KeysWork::ShowDamaged => self.tell(trouble(why, Asked::File)),
            KeysWork::Make(_) | KeysWork::Unlock(_) | KeysWork::Renew(_) | KeysWork::Remove(_) => {
                self.say(is_waited_for, trouble(why, Asked::Key));
            }
        }
    }

    /// In the step that waited for it, or in a toast if that was closed.
    fn say(&mut self, is_waited_for: bool, text: String) {
        if is_waited_for && self.piece.step().is_some() {
            self.piece.problem = Some(text);
        } else {
            self.tell(text);
        }
    }

    // ----- What the user does on the page -----

    pub(crate) fn open(&mut self) {
        self.is_shown = true;
        self.send(KeysCommand::Open);
        self.search(SearchCommand::QueryInsideEncrypted);
    }

    fn search(&mut self, command: SearchCommand) {
        self.effects.push(Effect::Send(Command::Search(command)));
    }

    /// "Find encrypted mail by its text".
    pub(crate) fn find_inside(&mut self, is_on: bool) {
        if !Inside::of(self.inside, self.wants_inside).is_ready {
            return;
        }
        (self.inside, self.wants_inside) = (None, is_on);
        self.search(SearchCommand::FindInsideEncrypted(is_on));
    }

    pub(crate) fn leave(&mut self) {
        self.is_shown = false;
        self.close();
        self.send(KeysCommand::Close);
    }

    /// The button of a row.
    pub(crate) fn act(&mut self, row: usize, window: ParentWindow) {
        let Some((account, key)) = self.who().into_iter().nth(row) else {
            return;
        };
        self.piece.turn(None);
        let Some(key) = key else {
            if let Some(account) = account
                && let Some(task) = self.being_made(account)
            {
                // It is on its way: its dialog is open again and waits for it.
                self.piece.turn(Some(Step::Start(Some(account))));
                self.piece.begin(Doing {
                    task,
                    what: KeysWork::Make(account),
                    again: None,
                });
                return;
            }
            let is_first = self.page.as_ref().is_some_and(|page| page.keys.is_empty());
            self.piece.turn(Some(if is_first {
                Step::Limits(account)
            } else {
                Step::Start(account)
            }));
            return;
        };
        let is_lost = self
            .row(key)
            .is_some_and(|row| matches!(row.state, KeyState::PassphraseGone | KeyState::Damaged));
        if is_lost {
            self.choose_file(window);
        } else {
            self.piece.turn(Some(Step::managed(key)));
        }
    }

    pub(crate) fn set_ask_when(&mut self, index: usize) {
        let Some(asks) = AskPassphrase::ALL.get(index).copied() else {
            return;
        };
        let Some(now) = self.page.as_ref().map(|page| page.asks) else {
            return;
        };
        if asks == now {
            return;
        }
        self.piece.turn(None);
        // Only from "Never" on does the user need a passphrase of his own.
        if now == AskPassphrase::Never
            && self.page.as_ref().is_some_and(|page| !page.keys.is_empty())
        {
            self.piece.turn(Some(Step::Words(WordsFor::Asks(asks))));
            return;
        }
        self.ask_when(asks, None);
    }

    fn ask_when(&mut self, asks: AskPassphrase, words: Option<TypedPassword>) {
        let command = KeysCommand::AskWhen {
            asks,
            passphrase: words.clone(),
        };
        if self.piece.step().is_some() {
            let again = Some(Then::Asks { asks, words });
            self.work_again(KeysWork::AskWhen, command, again);
        } else {
            let task = self.send(command);
            self.piece.ask(task);
        }
    }

    /// "Bring in a key…" was pressed at a message that can't be read.
    pub(crate) fn bring_in_from_a_message(&mut self, window: ParentWindow) {
        self.piece.turn(None);
        self.send(KeysCommand::Open);
        self.choose_file(window);
    }

    /// What a press on the bar over the list opens.
    pub(crate) fn act_on_reminder(&mut self, reminder: KeyReminder, window: ParentWindow) {
        self.piece.turn(None);
        self.send(KeysCommand::Open);
        match reminder {
            KeyReminder::NoBackup { key, .. } => {
                self.piece.turn(Some(Step::Backup {
                    key,
                    from: From::Reminder,
                }));
            }
            KeyReminder::Ends {
                key,
                can_be_renewed: true,
                ..
            } => {
                self.piece.turn(Some(Step::managed(key)));
                self.renew(key);
            }
            _ => self.choose_file(window),
        }
    }

    // ----- What he does in the step -----

    /// "Continue" under what it can't do.
    pub(crate) fn go_on_from_limits(&mut self) {
        if let Some(Step::Limits(account)) = self.piece.step().cloned() {
            self.piece.turn(Some(Step::Start(account)));
        }
    }

    /// "Continue" under the two ways to start.
    pub(crate) fn begin(&mut self, makes: bool, window: ParentWindow) {
        let Some(Step::Start(account)) = self.piece.step().cloned() else {
            return;
        };
        if self.piece.work().is_some() {
            return;
        }
        if !makes {
            self.choose_file(window);
            return;
        }
        let Some(account) = account else {
            return;
        };
        if self.is_asked() {
            self.piece.turn(Some(Step::Words(WordsFor::Make(account))));
        } else {
            self.make(account, None);
        }
    }

    fn being_made(&self, account: AccountId) -> Option<KeysTask> {
        let made = self.making.iter().find(|(whose, _)| *whose == account);
        made.map(|(_, task)| *task)
    }

    fn make(&mut self, account: AccountId, passphrase: Option<TypedPassword>) {
        let command = KeysCommand::Make {
            account,
            passphrase,
        };
        self.work(KeysWork::Make(account), command);
        let task = self.piece.work().map(|doing| (account, doing.task));
        self.making.extend(task);
    }

    fn renew(&mut self, key: OwnKeyId) {
        let command = KeysCommand::Renew { key };
        self.work_again(KeysWork::Renew(key), command, Some(Then::Renew));
    }

    fn is_asked(&self) -> bool {
        self.page
            .as_ref()
            .is_some_and(|page| page.asks != AskPassphrase::Never)
    }

    /// What is wrong with a passphrase that is chosen, when its field is left.
    pub(crate) fn look_at_passphrase(&mut self, passphrase: &str) {
        self.piece.passphrase_problem = if passphrase.is_empty() {
            None
        } else {
            passphrase_trouble(passphrase, &self.own_names())
        };
    }

    /// It is typed on: a word about it that no longer holds goes.
    pub(crate) fn passphrase_changes(&mut self, passphrase: &str) {
        if self.piece.passphrase_problem.is_some() {
            self.look_at_passphrase(passphrase);
        }
    }

    /// The names a passphrase shouldn't be made of.
    fn own_names(&self) -> Vec<String> {
        let accounts = self.data.accounts().iter();
        accounts
            .flat_map(|one| [one.display_name.clone(), one.address.clone()])
            .collect()
    }

    /// The button under a passphrase that is chosen. False if it isn't good enough: the keyboard goes to its field.
    pub(crate) fn take_passphrase(
        &mut self,
        passphrase: &str,
        again: &str,
        window: ParentWindow,
    ) -> bool {
        self.piece.passphrase_problem = passphrase_trouble(passphrase, &self.own_names());
        if self.piece.passphrase_problem.is_some()
            || passphrase != again
            || self.piece.work().is_some()
        {
            return false;
        }
        let words = TypedPassword::new(passphrase.to_owned());
        match self.piece.step().cloned() {
            Some(Step::Words(WordsFor::Make(account))) => self.make(account, Some(words)),
            Some(Step::Words(WordsFor::BringIn)) => {
                let what = Choosing::KeyFile { mine: Some(words) };
                self.choose(what, FileChoice::Key { own: true }, window);
            }
            Some(Step::Words(WordsFor::Asks(asks))) => self.ask_when(asks, Some(words)),
            Some(Step::Backup { key, from }) => {
                let name = self.backup_name(key);
                let choosing = Choosing::Backup {
                    key,
                    password: words,
                    from,
                };
                self.choose(choosing, FileChoice::SaveAs(name), window);
            }
            _ => return false,
        }
        true
    }

    /// "alex-club-key.asc": whose it is, and which.
    fn backup_name(&self, key: OwnKeyId) -> SafeFileName {
        let row = self.row(key);
        let account = row.and_then(|row| row.accounts.first()).copied();
        let address = self.address_of(key);
        let local = address.split(['.', '@', '+']).next().unwrap_or_default();
        let name = account.map(|account| self.data.name(account).to_lowercase());
        // An account that is called by its address adds nothing.
        let name = name.filter(|name| !name.contains('@'));
        let parts = [local.to_owned(), name.unwrap_or_default(), "key".to_owned()];
        let parts: Vec<&str> = parts
            .iter()
            .filter(|one| !one.is_empty())
            .map(String::as_str)
            .collect();
        let ending = match row
            .and_then(|row| row.facts.as_ref())
            .map(|facts| facts.kind)
        {
            Some(KeyKind::Smime) => "p12",
            _ => "asc",
        };
        SafeFileName::new(&format!("{}.{ending}", parts.join("-")))
    }

    /// "Later", under the backup.
    pub(crate) fn later(&mut self) {
        if let Some(Step::Backup { key, from }) = self.piece.step().cloned()
            && self.piece.work().is_none()
        {
            self.after_backup(key, from, None);
        }
    }

    /// "I have a key or certificate", and "Bring in a key…" wherever it stands.
    pub(crate) fn choose_file(&mut self, window: ParentWindow) {
        if self.piece.work().is_some() {
            return;
        }
        // In place of a file that couldn't be opened: what the key gets here is still known.
        let mine = match self.piece.step() {
            Some(Step::File { mine, .. }) => mine.clone(),
            _ => None,
        };
        if self.is_asked() && mine.is_none() {
            self.piece.turn(Some(Step::Words(WordsFor::BringIn)));
            return;
        }
        let what = Choosing::KeyFile { mine };
        self.choose(what, FileChoice::Key { own: true }, window);
    }

    fn choose(&mut self, what: Choosing, choice: FileChoice, window: ParentWindow) {
        self.requests += 1;
        let request = FIRST_REQUEST + self.requests;
        self.piece.choose(request, what);
        self.effects.push(Effect::Send(Command::ChooseFile {
            request,
            choice,
            window,
        }));
    }

    fn chosen(&mut self, request: u64, chosen: &Chosen) {
        let Some(what) = self.piece.take_chosen(request) else {
            return;
        };
        let path = match chosen {
            Chosen::Path(path) => Some(path.clone()),
            Chosen::Files(files) => files.first().cloned(),
            Chosen::Cancelled => None,
            Chosen::Failed => {
                self.tell("Couldn't open the file chooser.".to_owned());
                None
            }
        };
        // What was typed for it goes here; the fields still have it, for the next press.
        let Some(path) = path else {
            return;
        };
        match what {
            Choosing::KeyFile { mine } => {
                self.piece.turn(Some(Step::File {
                    file: path,
                    is_asked: false,
                    why: None,
                    mine,
                }));
                self.bring_in(TypedPassword::new(String::new()));
            }
            Choosing::Backup {
                key,
                password,
                from,
            } => self.back_up(key, password, path, from),
        }
    }

    fn back_up(&mut self, key: OwnKeyId, password: TypedPassword, to: PathBuf, from: From) {
        let again = Then::BackUp {
            password: password.clone(),
            to: to.clone(),
            from,
        };
        self.piece.turn(Some(Step::Backup { key, from }));
        let command = KeysCommand::BackUp { key, password, to };
        self.work_again(KeysWork::BackUp(key), command, Some(again));
    }

    fn bring_in(&mut self, password: TypedPassword) {
        if let Some(Step::File { file, mine, .. }) = self.piece.step() {
            let command = KeysCommand::BringIn {
                file: file.clone(),
                password,
                passphrase: mine.clone(),
            };
            self.work(KeysWork::BringIn, command);
        }
    }

    /// "Open", under the password of a file.
    pub(crate) fn open_file(&mut self, password: &str) {
        if self.piece.work().is_none()
            && let Some(Step::File {
                why,
                is_asked: true,
                ..
            }) = self.piece.step_mut()
        {
            *why = None;
            self.bring_in(TypedPassword::new(password.to_owned()));
        }
    }

    /// "Send it along with my messages".
    pub(crate) fn set_send_along(&mut self, goes_along: bool) {
        if let Some(Step::Ready { keys, .. }) = self.piece.step()
            && let Some(key) = self.used(keys)
        {
            self.send(KeysCommand::SendAlong { key, goes_along });
        }
    }

    /// "Done", after the last step.
    pub(crate) fn finish(&mut self, publishes: bool) {
        if publishes
            && let Some(Step::Ready { keys, .. }) = self.piece.step()
            && let Some(key) = self.used(keys)
            && let Some(account) = self.row(key).and_then(|row| row.accounts.first().copied())
        {
            self.send(KeysCommand::Publish { key, account });
        }
        self.close();
    }

    /// A line of one's own key was pressed.
    pub(crate) fn press(&mut self, id: &str, window: ParentWindow) {
        if self.piece.work().is_some() {
            return;
        }
        if !matches!(self.piece.step(), Some(Step::Manage { .. })) {
            return;
        }
        self.piece.problem = None;
        let Some(Step::Manage {
            key,
            shows_key,
            shows_older,
        }) = self.piece.step_mut()
        else {
            return;
        };
        let key = *key;
        match id {
            "made" => *shows_key = !*shows_key,
            "older" => *shows_older = !*shows_older,
            "backup" => {
                self.piece.turn(Some(Step::Backup {
                    key,
                    from: From::Manage,
                }));
            }
            "ends" => self.renew(key),
            "part" => self.choose_file(window),
            id => {
                let at = id.strip_prefix(OLD).and_then(|at| at.parse().ok());
                if let Some(older) = at.and_then(|at: usize| self.older(key).get(at).copied()) {
                    self.piece.turn(Some(Step::managed(older)));
                }
            }
        }
    }

    /// "Remove…".
    pub(crate) fn ask_to_remove(&mut self) {
        if let Some(Step::Manage { key, .. }) = self.piece.step().cloned()
            && self.piece.work().is_none()
        {
            self.piece.turn(Some(self.removal(key)));
            self.count_messages();
        }
    }

    /// Asks how many messages need the key, if it is the question before one is removed that has opened. That is there at once.
    fn count_messages(&mut self) {
        self.counting = match self.piece.step() {
            Some(Step::Remove(key)) => {
                let key = *key;
                Some((self.send(KeysCommand::CountMessages { key }), None))
            }
            _ => None,
        };
    }

    /// The question before a key is removed, or why it can't be yet.
    fn removal(&self, key: OwnKeyId) -> Step {
        if self.damaged_files() > 0 {
            Step::Blocked(key)
        } else {
            Step::Remove(key)
        }
    }

    fn damaged_files(&self) -> usize {
        self.page
            .as_ref()
            .map_or(0, |page| page.damaged_files.len())
    }

    /// "Show the folder", at the damaged files that are kept.
    pub(crate) fn show_damaged(&mut self, window: ParentWindow) {
        self.send(KeysCommand::ShowDamaged { window });
    }

    /// "Delete the file…".
    pub(crate) fn ask_to_delete_damaged(&mut self) {
        if self.damaged_files() > 0 {
            let files = self.damaged();
            self.piece.turn(Some(Step::Damaged(files)));
        }
    }

    fn damaged(&self) -> Vec<DamagedFile> {
        let page = self.page.as_ref();
        page.map(|page| page.damaged_files.clone())
            .unwrap_or_default()
    }

    /// The question about the damaged files, when they aren't the ones any more that it is about: it closes when none is left, and else it
    /// is another question. Why the last answer wasn't followed stays on the screen.
    fn ask_anew(&mut self) {
        let Some(Step::Damaged(asked)) = self.piece.step() else {
            return;
        };
        // While they are being deleted the answer is waited for.
        if self.piece.work().is_some() {
            return;
        }
        let files = self.damaged();
        if files.is_empty() {
            self.close();
        } else if files != *asked {
            let problem = self.piece.problem.take();
            self.piece.turn(Some(Step::Damaged(files)));
            self.piece.problem = problem;
        }
    }

    /// "Delete it", after it was asked.
    pub(crate) fn delete_damaged(&mut self) {
        if let Some(Step::Damaged(files)) = self.piece.step().cloned()
            && self.piece.work().is_none()
        {
            self.work(
                KeysWork::DeleteDamaged,
                KeysCommand::DeleteDamaged { files },
            );
        }
    }

    /// "Remove", after it was asked, and "Remove anyway", with the drafts that were spoken of.
    pub(crate) fn remove(&mut self) {
        let (key, with_drafts) = match self.piece.step() {
            Some(Step::Remove(key)) => (*key, BTreeSet::new()),
            Some(Step::RemoveAnyway { key, lost }) => (*key, lost.clone()),
            _ => return,
        };
        if self.piece.work().is_none() {
            let command = KeysCommand::Remove { key, with_drafts };
            self.work(KeysWork::Remove(key), command);
        }
    }

    /// "Save a backup…", before it is removed.
    pub(crate) fn save_first(&mut self) {
        if let Some(Step::Remove(key)) = self.piece.step().cloned()
            && self.piece.work().is_none()
        {
            self.piece.turn(Some(Step::Backup {
                key,
                from: From::Remove,
            }));
        }
    }

    /// "Unlock".
    pub(crate) fn unlock(&mut self, passphrase: &str, until_closed: bool) {
        if let Some(Step::Unlock { key, .. }) = self.piece.step().cloned()
            && self.piece.work().is_none()
        {
            let command = KeysCommand::Unlock {
                key,
                passphrase: TypedPassword::new(passphrase.to_owned()),
                until_closed,
            };
            self.work(KeysWork::Unlock(key), command);
        }
    }

    /// What waited for the passphrase is asked for again.
    fn go_on(&mut self, key: OwnKeyId, then: Then) {
        match then {
            Then::BackUp { password, to, from } => self.back_up(key, password, to, from),
            Then::Renew => {
                self.piece.turn(Some(Step::managed(key)));
                self.renew(key);
            }
            Then::Asks { asks, words } => self.ask_when(asks, words),
        }
    }

    /// The step is closed, and everything secret in it is gone. What the core works on goes on, and is told when it is done.
    pub(crate) fn close(&mut self) {
        self.piece.turn(None);
    }

    // ----- What is shown -----

    fn row(&self, key: OwnKeyId) -> Option<&KeyRow> {
        let page = self.page.as_ref()?;
        page.keys.iter().find(|row| row.key == key)
    }

    /// The one of these that writes for an account.
    fn used(&self, keys: &[OwnKeyId]) -> Option<OwnKeyId> {
        let is_used = |key: &&OwnKeyId| self.row(**key).is_some_and(|row| !row.accounts.is_empty());
        keys.iter().find(is_used).copied()
    }

    /// Every account with the key it writes with, then keys that fit no account.
    fn who(&self) -> Vec<(Option<AccountId>, Option<OwnKeyId>)> {
        let Some(page) = &self.page else {
            return Vec::new();
        };
        let accounts = self.data.accounts().iter().map(|account| {
            // The newest, if there is one for each way.
            let mut of_it = page
                .keys
                .iter()
                .filter(|row| row.accounts.contains(&account.id));
            (Some(account.id), of_it.next_back().map(|row| row.key))
        });
        let is_alone =
            |row: &&KeyRow| row.accounts.is_empty() && self.accounts_named(row).next().is_none();
        let alone = page
            .keys
            .iter()
            .filter(is_alone)
            .map(|row| (None, Some(row.key)));
        accounts.chain(alone).collect()
    }

    /// The accounts whose address a key has, whether it writes for them or not.
    fn accounts_named(&self, row: &KeyRow) -> impl Iterator<Item = AccountId> {
        let addresses: Vec<String> = row
            .facts
            .iter()
            .flat_map(|facts| &facts.addresses)
            .map(|one| address_key(one.as_str()))
            .collect();
        let accounts = self.data.accounts().iter();
        let named = accounts.filter(move |one| addresses.contains(&address_key(&one.address)));
        named.map(|one| one.id)
    }

    /// The other keys of the account this one writes for: they only open old mail.
    fn older(&self, key: OwnKeyId) -> Vec<OwnKeyId> {
        let (Some(page), Some(row)) = (&self.page, self.row(key)) else {
            return Vec::new();
        };
        let is_older = |other: &&KeyRow| {
            other.key != key
                && other.accounts.is_empty()
                && self
                    .accounts_named(other)
                    .any(|one| row.accounts.contains(&one))
        };
        page.keys
            .iter()
            .filter(is_older)
            .map(|row| row.key)
            .collect()
    }

    fn address_of(&self, key: OwnKeyId) -> String {
        let Some(row) = self.row(key) else {
            return String::new();
        };
        let account = row.accounts.first().and_then(|one| self.data.account(*one));
        let named = || row.facts.as_ref()?.addresses.first();
        account.map_or_else(
            || {
                named()
                    .map(|one| one.as_str().to_owned())
                    .unwrap_or_default()
            },
            |account| account.address.clone(),
        )
    }

    /// "Personal"; the address for a key without an account.
    fn name_of(&self, key: OwnKeyId) -> String {
        let account = self.row(key).and_then(|row| row.accounts.first().copied());
        account.map_or_else(
            || self.address_of(key),
            |one| self.data.name(one).to_owned(),
        )
    }

    fn account_row(
        &self,
        account: Option<AccountId>,
        key: Option<OwnKeyId>,
        calendar: &Calendar,
    ) -> AccountRow {
        let address = match (account, key) {
            (Some(account), _) => self
                .data
                .account(account)
                .map(|one| one.address.clone())
                .unwrap_or_default(),
            (None, key) => key.map(|key| self.address_of(key)).unwrap_or_default(),
        };
        let name = account.map_or(address.as_str(), |account| self.data.name(account));
        let mut shown = AccountRow {
            name: name.to_owned(),
            address: if name == address {
                String::new()
            } else {
                address.clone()
            },
            icon: "minus",
            text: "No key yet: encrypted mail can't be written or read".to_owned(),
            warning: String::new(),
            action: "Set up…",
        };
        let Some(row) = key.and_then(|key| self.row(key)) else {
            return shown;
        };
        shown.action = "Manage";
        shown.icon = "key";
        shown.text = String::new();
        if let Some(facts) = &row.facts {
            if facts.kind == KeyKind::Smime {
                shown.icon = "lock";
            }
            shown.text = whose_made(
                facts.kind,
                facts.issuer.as_ref().map(DisplayName::as_str),
                facts.made,
                facts.until,
                row.backed_up_at.is_some(),
                calendar,
            );
            if ended(facts, calendar) {
                shown.warning = std::mem::take(&mut shown.text);
            } else if lacks(facts, facts.encrypts, calendar) {
                "Key without the part for reading mail".clone_into(&mut shown.warning);
            }
        }
        match row.state {
            KeyState::Good => {}
            KeyState::PassphraseGone => {
                PASSPHRASE_GONE.clone_into(&mut shown.warning);
                shown.action = "Bring in a key…";
            }
            KeyState::Damaged => {
                NO_DATA.clone_into(&mut shown.warning);
                shown.action = "Bring in a key…";
            }
            KeyState::Withdrawn => "Your key was withdrawn.".clone_into(&mut shown.warning),
        }
        shown
    }

    pub(crate) fn face(&self, calendar: &Calendar) -> Face {
        let inside = Inside::of(self.inside, self.wants_inside);
        let Some(page) = &self.page else {
            // The bar over the list can open a step before the page was ever seen.
            let face = Face {
                inside,
                ..Face::default()
            };
            return self.step_face(face, calendar);
        };
        let rows = self.who().into_iter();
        let rows = rows.map(|(account, key)| self.account_row(account, key, calendar));
        let (failure, details) = match &page.problem {
            None => (String::new(), String::new()),
            Some(KeyTrouble::NotHere(details)) => (
                "The part of my-mail that opens, signs and encrypts messages couldn't start. Your keys are still here. Other \
                 mail works as always, and nothing is sent readable in place of encrypted."
                    .to_owned(),
                details.clone(),
            ),
            Some(_) => (NO_DATA.to_owned(), String::new()),
        };
        let ask = AskPassphrase::ALL.iter().position(|one| *one == page.asks);
        let face = Face {
            rows: rows.collect(),
            ask_when: ask.and_then(|at| i32::try_from(at).ok()).unwrap_or(0),
            people: match self.page.as_ref().map(|page| page.people) {
                None => String::new(),
                Some(0) => "Nobody yet".to_owned(),
                Some(1) => "1 person".to_owned(),
                Some(count) => format!("{count} people"),
            },
            damaged_files: i32::try_from(page.damaged_files.len()).unwrap_or(i32::MAX),
            can_work: page.problem.is_none(),
            inside,
            failure,
            failure_details: details,
            ..Face::default()
        };
        self.step_face(face, calendar)
    }

    fn step_face(&self, mut face: Face, calendar: &Calendar) -> Face {
        face.piece = self.piece.number();
        face.turns = self.piece.turns();
        let Some(step) = self.piece.step() else {
            return face;
        };
        face.busy = self.piece.work().is_some();
        face.busy_text = match self.piece.work().map(|doing| doing.what) {
            Some(KeysWork::Make(_)) => "Making your key…",
            Some(KeysWork::Unlock(_)) => "Unlocking…",
            _ => "",
        };
        face.problem = self.piece.problem.clone().unwrap_or_default();
        let wrong = self.piece.passphrase_problem.as_ref();
        face.passphrase_problem = wrong
            .map(|why| trouble(why, Asked::Key))
            .unwrap_or_default();
        match step {
            Step::Limits(_) => {
                face.step = "limits";
                "What it can't do".clone_into(&mut face.title);
            }
            Step::Start(account) => {
                face.step = "start";
                let name = account.map(|one| self.data.name(one)).unwrap_or_default();
                face.title = format!("Encryption for {name}");
                "How do you want to start?".clone_into(&mut face.message);
            }
            Step::Words(what) => {
                face.step = "passphrase";
                face.title = match what {
                    WordsFor::Make(account) => {
                        format!("Encryption for {}", self.data.name(*account))
                    }
                    WordsFor::BringIn => "Bring in a key".to_owned(),
                    WordsFor::Asks(_) => "Ask for the passphrase".to_owned(),
                };
            }
            Step::File {
                file,
                is_asked,
                why,
                ..
            } => {
                Self::file_face(&mut face, file, *is_asked, why.as_ref());
            }
            Step::Backup { key, from } => self.backup_face(&mut face, *key, *from),
            Step::Ready {
                keys,
                saved_as,
                left_out,
            } => self.ready_face(&mut face, keys, saved_as, left_out),
            Step::Manage {
                key,
                shows_key,
                shows_older,
            } => self.manage_face(&mut face, *key, (*shows_key, *shows_older), calendar),
            Step::Remove(key) => self.remove_face(&mut face, *key, calendar),
            Step::RemoveAnyway { lost, .. } => {
                face.step = "remove-anyway";
                "Remove this key?".clone_into(&mut face.title);
                face.message = lost_with_key(lost.len());
            }
            Step::Blocked(_) => {
                face.step = "blocked";
                BLOCKED.clone_into(&mut face.title);
                face.message = blocked(self.damaged_files());
            }
            Step::Damaged(files) => {
                face.step = "damaged";
                let words = if files.len() > 1 {
                    face.title = format!("Delete the {} damaged files?", files.len());
                    "If a key was only in one of these files, nobody can bring it back, and mail for it stays closed. Look first \
                     whether all your keys are here."
                } else {
                    "Delete the damaged file?".clone_into(&mut face.title);
                    "If a key was only in this file, nobody can bring it back, and mail for it stays closed. Look first whether all \
                     your keys are here."
                };
                words.clone_into(&mut face.message);
            }
            Step::Unlock { key, .. } => {
                face.step = "unlock";
                face.title = format!("Key for {}", self.name_of(*key));
            }
        }
        face
    }

    fn file_face(
        face: &mut Face,
        file: &std::path::Path,
        is_asked: bool,
        why: Option<&KeyTrouble>,
    ) {
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        let ending = file.extension().unwrap_or_default().to_ascii_lowercase();
        let is_certificate = ending == "p12" || ending == "pfx";
        face.step = "file";
        face.title = if is_certificate {
            "Bring in a certificate".to_owned()
        } else {
            "Bring in a key".to_owned()
        };
        SafeFileName::new(&name)
            .as_str()
            .clone_into(&mut face.file_name);
        face.file_note = if is_certificate {
            "Certificate with its key"
        } else {
            ""
        };
        let is_wrong = matches!(why, Some(KeyTrouble::WrongPassphrase));
        face.needs_password = is_asked && (why.is_none() || is_wrong);
        let why = why.map(|why| trouble(why, Asked::File));
        if is_wrong {
            face.passphrase_problem = why.unwrap_or_default();
        } else if let Some(why) = why {
            face.problem = why;
        }
        if face.needs_password {
            "Your company, or the program that made the file, gave you the password."
                .clone_into(&mut face.message);
        }
    }

    fn backup_face(&self, face: &mut Face, key: OwnKeyId, from: From) {
        face.step = "backup";
        "Save the backup".clone_into(&mut face.title);
        face.first_key = from == From::FirstKey;
        face.message = if face.first_key {
            KEY_IS_READY.to_owned()
        } else {
            "Save it now, on something other than this computer.".to_owned()
        };
        "If this computer breaks and there is no backup, nobody can open your encrypted mail again.".clone_into(&mut face.notice);
        let facts = self.row(key).and_then(|row| row.facts.as_ref());
        if facts.is_some_and(|facts| !facts.missing.is_empty()) {
            face.message = format!(
                "{} Not the whole key: one part is kept somewhere else.",
                face.message
            );
        }
    }

    fn ready_face(
        &self,
        face: &mut Face,
        keys: &[OwnKeyId],
        saved_as: &str,
        left_out: &[(String, String)],
    ) {
        face.step = "ready";
        let used = self.used(keys);
        let row = used.and_then(|key| self.row(key));
        face.title = match (used, keys.is_empty()) {
            (Some(key), _) => format!("{} can use encryption", self.name_of(key)),
            // The page comes a moment after the key; and one may only be for old mail.
            (None, false) => "Your key is here".to_owned(),
            (None, true) => "Bring in a key".to_owned(),
        };
        if !saved_as.is_empty() {
            face.file_name = format!("Backup saved as {saved_as}");
        }
        let said = left_out.iter();
        face.lines = said
            .map(|(title, text)| Line::new("", title, text.clone(), ""))
            .collect();
        let is_pgp = |row: &&KeyRow| {
            row.facts
                .as_ref()
                .is_some_and(|facts| facts.kind == KeyKind::OpenPgp && facts.encrypts)
        };
        if let Some(row) = row.filter(is_pgp) {
            "Others need your public key to write to you encrypted. It is no secret."
                .clone_into(&mut face.message);
            face.can_publish = true;
            face.send_along = row.goes_along;
        }
    }

    fn manage_face(
        &self,
        face: &mut Face,
        key: OwnKeyId,
        (shows_key, shows_older): (bool, bool),
        calendar: &Calendar,
    ) {
        face.step = "manage";
        let Some(row) = self.row(key) else {
            return;
        };
        let name = self.name_of(key);
        let is_old = row.accounts.is_empty();
        let mut lines = Vec::new();
        let Some(facts) = &row.facts else {
            face.title = format!("Key for {name}");
            return;
        };
        let is_smime = facts.kind == KeyKind::Smime;
        face.title = if is_old {
            "Older key".to_owned()
        } else if is_smime {
            format!("Certificate for {name}")
        } else {
            format!("Key for {name}")
        };
        if is_smime {
            face.message = format!(
                "Certificate from {}",
                facts.issuer.as_ref().map_or("", DisplayName::as_str)
            );
        }
        let shows = if facts.fingerprint.is_empty() {
            ""
        } else {
            "Show the key"
        };
        let mut made = Line::new("made", "Made", day(calendar, facts.made), shows);
        if shows_key {
            made.groups = groups(&facts.fingerprint);
            made.spoken = spoken_groups(&made.groups);
        }
        lines.push(made);
        lines.push(match row.backed_up_at {
            Some(at) => {
                let at = day(calendar, at.unix_millis() / 1000);
                Line::new("backup", "Backup", format!("Saved on {at}"), "Save again…")
            }
            None if row.is_made_here => {
                let none = format!("There is no backup of your key for {name}.");
                Line::new("backup", "Backup", none, "Save the backup…")
            }
            // Nobody knows whether there is one of a key that came from elsewhere.
            None => Line::new("backup", "Backup", String::new(), "Save the backup…"),
        });
        lines.extend(Self::ends(facts, calendar));
        if lacks(facts, facts.encrypts, calendar) {
            let text = "The part that opens it is kept somewhere else, perhaps on a smart card. my-mail doesn't give this key to \
                        others and doesn't use it for mail to you.";
            let title = "Not all mail for this key can be read here";
            lines.push(Line::new(
                "part",
                title,
                text.to_owned(),
                "Bring in the whole key…",
            ));
        } else if lacks(facts, facts.signs, calendar) {
            let text =
                "This key can't sign here, because the part for that is kept somewhere else.";
            lines.push(Line::new(
                "part",
                "",
                text.to_owned(),
                "Bring in the whole key…",
            ));
        }
        let older = self.older(key);
        if !older.is_empty() {
            let text = format!("{}, for reading old mail", older.len());
            lines.push(Line::new("older", "Older keys", text, "Show"));
        }
        if shows_older {
            let older = older.into_iter().enumerate();
            lines.extend(older.map(|(at, key)| self.older_line(at, key, calendar)));
        }
        face.lines = lines;
    }

    fn ends(facts: &KeyFacts, calendar: &Calendar) -> Option<Line> {
        let until = facts.until?;
        let end = day(calendar, until);
        let is_smime = facts.kind == KeyKind::Smime;
        Some(if ended(facts, calendar) {
            let action = if facts.can_be_renewed { "Change" } else { "" };
            Line::new("ends", "Ends", format!("Ended on {end}"), action)
        } else if facts.can_be_renewed {
            let text = format!("{end}. my-mail renews it before.");
            Line::new("ends", "Ends", text, "Change")
        } else if is_smime || facts.is_withdrawn {
            Line::new("ends", "Ends", end, "")
        } else {
            let text = format!(
                "{end}. This key can't be renewed or withdrawn here, because the part for that is kept somewhere else. Do it there, \
                 then bring the key in again."
            );
            Line::new("ends", "Ends", text, "")
        })
    }

    fn older_line(&self, at: usize, key: OwnKeyId, calendar: &Calendar) -> Line {
        let facts = self.row(key).and_then(|row| row.facts.as_ref());
        let name = match facts.and_then(|facts| facts.until) {
            Some(until) => format!("Older key, until {}", day(calendar, until)),
            None => "Older key".to_owned(),
        };
        let made = facts.map(|facts| format!("Made on {}", day(calendar, facts.made)));
        Line::new(
            &format!("{OLD}{at}"),
            &name,
            made.unwrap_or_default(),
            "Show",
        )
    }

    fn remove_face(&self, face: &mut Face, key: OwnKeyId, calendar: &Calendar) {
        face.step = "remove";
        let name = self.name_of(key);
        face.title = format!("Remove the key for {name}?");
        face.message = match self.counting {
            Some((_, Some(count))) => needed_by_messages(count),
            // Not known yet, or nobody can say.
            _ => "Without its backup, encrypted mail stays closed, for my-mail too.".to_owned(),
        };
        let backup = self.row(key).and_then(|row| row.backed_up_at);
        face.notice = match backup {
            Some(at) => format!(
                "A backup was saved on {}. my-mail can't see whether you still have it.",
                near_day(calendar, at.unix_millis() / 1000)
            ),
            None => format!("There is no backup of your key for {name}."),
        };
    }
}

impl Step {
    const fn managed(key: OwnKeyId) -> Self {
        Self::Manage {
            key,
            shows_key: false,
            shows_older: false,
        }
    }
}

/// The bar over the list (DESIGN §3.41): its words, its button, and whether it can wait a month.
pub(crate) fn reminder_words(
    reminder: KeyReminder,
    data: &MailData,
    calendar: &Calendar,
) -> (String, &'static str, bool) {
    let name = |account: Option<AccountId>| {
        account
            .map(|one| data.name(one).to_owned())
            .unwrap_or_default()
    };
    match reminder {
        KeyReminder::NoBackup { account, .. } => (
            format!(
                "There is no backup of your key for {}. If this computer breaks, encrypted mail is lost.",
                name(account)
            ),
            "Save the backup…",
            true,
        ),
        KeyReminder::Ends {
            kind: KeyKind::OpenPgp,
            can_be_renewed: false,
            ..
        } => (
            "This key can't be renewed or withdrawn here, because the part for that is kept somewhere else. Do it there, then \
             bring the key in again."
                .to_owned(),
            "Bring in a key…",
            false,
        ),
        KeyReminder::Ends {
            account,
            until,
            kind,
            ..
        } => {
            let left = until.saturating_sub(calendar_seconds(calendar)) / (24 * 60 * 60);
            let ends = match left {
                ..=0 => format!("ended on {}", near_day(calendar, until)),
                1 => "ends in 1 day".to_owned(),
                days => format!("ends in {days} days"),
            };
            let name = name(account);
            if kind == KeyKind::OpenPgp {
                (format!("Your key for {name} {ends}."), "Change", false)
            } else {
                let advice = "Ask your company for a new one. The old one stays, for old mail.";
                (
                    format!("Your certificate for {name} {ends}. {advice}"),
                    "Bring in a certificate…",
                    false,
                )
            }
        }
        // One this version doesn't know yet has no words.
        _ => (String::new(), "", false),
    }
}

#[cfg(test)]
#[path = "keys_view_tests.rs"]
mod tests;
