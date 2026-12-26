//! One piece of work at the keys (ARCHITECTURE §9.18): the step that is open, what the core or the file chooser does for it, and
//! every passphrase that was typed for it.
//!
//! **There is one way out of it, [`Piece::turn`]**, whatever led there: "Later", Esc, another dialog, an account that is gone. It
//! drops all of the piece at once, which wipes what is secret, and an answer that comes later finds nobody who waits for it. Nothing
//! here can be put into another place by itself: the fields are private to this file.

use std::collections::BTreeSet;
use std::path::PathBuf;

use my_mail_core::keys::{AskPassphrase, DamagedFile, KeyTrouble, KeysTask, KeysWork, OwnKeyId};
use my_mail_core::writing::DraftId;
use my_mail_core::{AccountId, TypedPassword};

/// What a chosen passphrase is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WordsFor {
    Make(AccountId),
    BringIn,
    Asks(AskPassphrase),
}

/// Where a backup was asked for, and where the way goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum From {
    FirstKey,
    Manage,
    Remove,
    Reminder,
}

/// What waits for the passphrase of a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Then {
    BackUp {
        password: TypedPassword,
        to: PathBuf,
        from: From,
    },
    Renew,
    Asks {
        asks: AskPassphrase,
        words: Option<TypedPassword>,
    },
}

/// The step that is open. What is typed is in it, or in what is begun from it, and nowhere else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Step {
    /// "What it can't do", once, before the first key.
    Limits(Option<AccountId>),
    Start(Option<AccountId>),
    Words(WordsFor),
    /// A file was chosen; `is_asked` once its password was asked for.
    File {
        file: PathBuf,
        is_asked: bool,
        why: Option<KeyTrouble>,
        /// The user's passphrase for the key here, if he is to be asked for it.
        mine: Option<TypedPassword>,
    },
    Backup {
        key: OwnKeyId,
        from: From,
    },
    /// "Club can use encryption", with what a file left out.
    Ready {
        keys: Vec<OwnKeyId>,
        saved_as: String,
        left_out: Vec<(String, String)>,
    },
    Manage {
        key: OwnKeyId,
        shows_key: bool,
        shows_older: bool,
    },
    Remove(OwnKeyId),
    /// "Remove this key?": these drafts and messages would be lost with it.
    RemoveAnyway {
        key: OwnKeyId,
        lost: BTreeSet<DraftId>,
    },
    /// "The key can't be removed yet": it may be in a damaged file too.
    Blocked(OwnKeyId),
    /// "Delete the damaged file?": these, as they were when the question came on the screen.
    Damaged(Vec<DamagedFile>),
    Unlock {
        key: OwnKeyId,
        then: Then,
    },
}

/// What the core does for the dialog that is open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Doing {
    pub(crate) task: KeysTask,
    pub(crate) what: KeysWork,
    /// What it needs again if the key has to be unlocked first.
    pub(crate) again: Option<Then>,
}

/// What a file chooser that is open is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Choosing {
    KeyFile {
        /// As in [`Step::File`].
        mine: Option<TypedPassword>,
    },
    Backup {
        key: OwnKeyId,
        password: TypedPassword,
        from: From,
    },
}

/// The piece of work that is open, if there is one.
#[derive(Debug, Default)]
pub(crate) struct Piece {
    number: i32,
    /// How many steps have begun or ended.
    turns: i32,
    step: Option<Step>,
    /// What the core works on, and the step waits for.
    work: Option<Doing>,
    /// The change of "Ask for the passphrase" that needs no dialog.
    asking: Option<KeysTask>,
    /// The file chooser that is open, by the number of its request.
    choosing: Option<(u64, Choosing)>,
    /// Why the last thing wasn't done.
    pub(crate) problem: Option<String>,
    /// The same, at the field for a passphrase.
    pub(crate) passphrase_problem: Option<KeyTrouble>,
}

impl Piece {
    /// Ends what was open and begins this, or nothing.
    pub(crate) fn turn(&mut self, step: Option<Step>) {
        *self = Self {
            number: self.number.wrapping_add(1),
            turns: self.turns.wrapping_add(1),
            step,
            ..Self::default()
        };
    }

    /// Another number each time what was typed has done its duty: with another step, and when the core begins to work with it.
    pub(crate) fn number(&self) -> i32 {
        self.number
    }

    /// Another number for each step that begins, of the same kind too.
    pub(crate) fn turns(&self) -> i32 {
        self.turns
    }

    pub(crate) fn step(&self) -> Option<&Step> {
        self.step.as_ref()
    }

    /// To change something in the step that is open.
    pub(crate) fn step_mut(&mut self) -> Option<&mut Step> {
        self.step.as_mut()
    }

    /// The core begins to work for the step. A file chooser that is still open was for something else.
    pub(crate) fn begin(&mut self, doing: Doing) {
        self.number = self.number.wrapping_add(1);
        self.problem = None;
        self.passphrase_problem = None;
        self.choosing = None;
        self.work = Some(doing);
    }

    /// What the core works on.
    pub(crate) fn work(&self) -> Option<&Doing> {
        self.work.as_ref()
    }

    /// What the step waits for, if this is its number. It waits no longer.
    pub(crate) fn take_work(&mut self, task: KeysTask) -> Option<Doing> {
        self.work.take_if(|doing| doing.task == task)
    }

    /// The setting is changed without a step.
    pub(crate) fn ask(&mut self, task: KeysTask) {
        self.asking = Some(task);
    }

    /// Whether this was the change of the setting that is waited for.
    pub(crate) fn take_asking(&mut self, task: KeysTask) -> bool {
        self.asking.take_if(|asked| *asked == task).is_some()
    }

    /// A file chooser is open for it.
    pub(crate) fn choose(&mut self, request: u64, what: Choosing) {
        self.choosing = Some((request, what));
    }

    /// Whether one is open.
    pub(crate) fn is_choosing(&self) -> bool {
        self.choosing.is_some()
    }

    /// What the file chooser with this number was for.
    pub(crate) fn take_chosen(&mut self, request: u64) -> Option<Choosing> {
        let (_, what) = self.choosing.take_if(|(asked, _)| *asked == request)?;
        Some(what)
    }

    /// Whether a passphrase is anywhere in it.
    #[cfg(test)]
    pub(crate) fn holds_a_secret(&self) -> bool {
        let of_then = |then: &Then| match then {
            Then::BackUp { .. } => true,
            Then::Renew => false,
            Then::Asks { words, .. } => words.is_some(),
        };
        let in_work = self.work.as_ref().and_then(|doing| doing.again.as_ref());
        let in_step = match &self.step {
            Some(Step::Unlock { then, .. }) => of_then(then),
            Some(Step::File { mine, .. }) => mine.is_some(),
            _ => false,
        };
        let in_chooser = match &self.choosing {
            Some((_, Choosing::Backup { .. })) => true,
            Some((_, Choosing::KeyFile { mine })) => mine.is_some(),
            None => false,
        };
        in_step || in_chooser || in_work.is_some_and(of_then)
    }
}
