//! What the stories need of a provider: its servers with what is on them, another device that is busy there, and what
//! goes wrong on the way. Each provider's fake is one: [`super::graph`], [`super::google`], and
//! [`super::office`] for servers of any provider (IMAP and SMTP).

use std::time::Duration;

use my_mail_model::{AccountId, MessageId, ServerId};
use my_mail_store::{DraftFile, DraftRow};

use super::support::{Act, Bench, Mail, Record, Tokens};

/// What my-mail asks a server to do, as far as a story tells one from another. A server that has no request of its own for
/// one does nothing at it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Moment {
    /// The draft there is written over.
    Write,
    /// A message is made there, or something is done with one.
    Make,
    Send,
    /// A draft is thrown away.
    Bin,
    /// Its files are asked for or changed.
    Files,
    /// A file goes there.
    Upload,
    /// A message is looked at.
    Look,
    /// A file is taken out.
    TakeOut,
    /// The copy of what was sent is put into Sent, where the server does not do it.
    Copy,
}

/// How that goes wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Wrong {
    /// It is done, and the answer does not say so.
    Lost,
    /// It is not done, and the answer does not say so either.
    NotDone,
    /// It is done, but only some time later, and the answer does not say so.
    Late,
    /// Not now: it is asked too much.
    Busy,
    /// Not now: something else is changing it.
    Conflict,
    /// The server does not want it.
    Refused,
}

pub(super) trait World: Sized {
    /// Whether the server gets what this computer cannot store any more, as Microsoft does.
    const SAVES_PAST_STORE: bool;

    /// The world, and a bench at it with one account.
    async fn open() -> (Self, Bench);

    /// What the account of `owner` signs in with. No owner finds what the other has.
    fn mailbox(&self, owner: u8) -> Tokens;

    /// Adds the other account, whose servers are there too.
    async fn second_account(&self, bench: &Bench) -> AccountId;

    /// The folders of the first are known here.
    async fn folders(&self, bench: &Bench);

    /// The message `id` of `account` is known here.
    async fn known(&self, bench: &Bench, account: AccountId, id: &str, is_draft: bool)
    -> MessageId;

    /// Whether the server has this file of a draft as far as it ever will, once the draft is saved.
    fn has(file: &DraftFile) -> bool;

    /// Whether a message there was made for this draft, whatever is in it.
    fn was_made_for(&self, mail: &Mail, row: &DraftRow) -> bool;

    /// The message in Sent for one that went.
    fn copy_of(&self, went: &Mail) -> Option<Mail>;

    /// From now on its servers put copies into Sent by themselves, some time later, or not, where that is not the same for all.
    fn keeps(&self, _how: u8) {}

    /// my-mail ended, or was killed. A request that was on its way then is still done, and nobody hears of it.
    fn ended(&self, _is_killed: bool) {}

    /// The first account leaves my-mail. What was on its way for it is given up, at once or a little later, and nobody hears of it either.
    fn account_left(&self) {}

    /// Whether nothing of ours lies at these servers that is not wanted any more. `rows` is what is here.
    fn is_tidy(&self, _rows: &[DraftRow]) -> bool {
        true
    }

    /// What holds at the end of every story at these servers besides, and is broken loudly. `is_doubled`: the user wanted a
    /// mail to go although it may have gone.
    fn check(&self, is_doubled: bool);

    /// A message from somebody else comes in. What the server calls it.
    fn put(&self, html: &str, files: &[(&str, &[u8])]) -> String;

    /// Every message, thrown away ones too.
    fn mails(&self) -> Vec<Mail>;

    /// The drafts where drafts are.
    fn drafts(&self) -> Vec<Mail>;

    /// What became of the messages.
    fn record(&self) -> Record;

    /// What was asked for and what another device did, line by line.
    fn log(&self) -> Vec<String>;

    /// Another device does this to the draft `id`.
    fn act(&self, id: &str, act: Act, word: &str);

    /// The same to the draft the next such moment is about: before it, or right after.
    fn act_around(&self, what: Moment, is_after: bool, act: Act, word: String);

    /// The next such moment goes wrong.
    fn fail(&self, what: Moment, how: Wrong);

    /// The next sending is cut off at one of the steps before the whole message is there. Nothing where a provider sends by itself.
    fn cut(&self, _at: u8) {}

    /// Once there was a moment like `first`, the next one like `what` goes wrong, however often it is tried.
    fn fail_after(&self, first: Moment, what: Moment, how: Wrong);

    /// Moments like this one take long, and no others.
    fn slow(&self, what: Moment, wait: Duration);

    /// Whatever is about this draft does.
    fn slow_draft(&self, id: &ServerId, wait: Duration);

    /// Nothing does any more.
    fn slow_no_more(&self);

    /// Nothing goes wrong or takes long any more, and what was late arrives.
    fn heal(&self);
}
