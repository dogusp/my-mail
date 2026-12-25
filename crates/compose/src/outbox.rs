//! The states of a message on its way out, and what may happen in each of them.
//!
//! This is the rule book, without a clock, a file or a connection: the sync engine tells it what
//! happened and does what it allows. Its promise is that **no message is sent twice**. A request
//! whose answer never came may have reached the server, so such a message is
//! [`Unknown`](State::Unknown) until somebody looked for it there; only when it is proven not to
//! have been sent, or the user says "send it again" knowing that, does it go out once more.
//!
//! For the promise to hold, the engine
//! 1. writes the item down after [`begin`](OutboxItem::begin) and **before** it makes the request,
//! 2. reports an answer with the [`AttemptId`] it was for, however late it comes,
//! 3. passes every item through [`restored`](OutboxItem::restored) when the program starts, or through
//!    [`restored_unsent`](OutboxItem::restored_unsent) when it has written proof that the last attempt did not reach the
//!    point from which nobody knows.
//!
//! ```text
//!          hold over                begin                accepted
//! Held ───────────────► Queued ───────────────► Sending ──────────► Sent
//!  │ take back           │  ▲   not accepted,      │  │ no answer      ▲
//!  ▼                     │  │   worth a retry      │  ▼                │ found
//! TakenBack ◄────────────┤  ├─────────────────────┘ Unknown ──────────┘
//!  ▲                     │  │ proven not sent, or the user's word │
//!  │                     │  └─────────────────────────────────────┘
//!  └───────── Failed ◄───┴── refused, tried too often, or a file could not be uploaded
//! ```

use std::time::Duration;

use my_mail_model::Timestamp;

/// How often a message is tried without asking the user. Waiting for a connection does not count, nor does a server that ended
/// the conversation before it had the message.
pub const MAX_ATTEMPTS: u32 = 8;

/// How long "Undo" is offered after "Send" (DESIGN §3.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum UndoWindow {
    /// Not at all.
    Off,
    /// 5 seconds.
    Seconds5,
    /// 10 seconds.
    #[default]
    Seconds10,
    /// 20 seconds.
    Seconds20,
    /// 30 seconds.
    Seconds30,
}

impl UndoWindow {
    /// Every choice, in order.
    pub const ALL: [Self; 5] = [
        Self::Off,
        Self::Seconds5,
        Self::Seconds10,
        Self::Seconds20,
        Self::Seconds30,
    ];

    /// How long it is.
    #[must_use]
    pub const fn duration(self) -> Duration {
        Duration::from_secs(match self {
            Self::Off => 0,
            Self::Seconds5 => 5,
            Self::Seconds10 => 10,
            Self::Seconds20 => 20,
            Self::Seconds30 => 30,
        })
    }
}

/// One attempt to send a message: 1 for the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AttemptId(u32);

impl AttemptId {
    /// The attempt with this number, as it was written down.
    #[must_use]
    pub const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }

    /// Its number.
    #[must_use]
    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// What a queued message waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    /// Nothing: it is next.
    Nothing,
    /// A connection.
    Connection,
    /// The user has to sign in again.
    SignIn,
    /// The time the server asked for, or the pause before another attempt.
    Until(Timestamp),
    /// The same pause after the server was reached and ended the conversation before it had the message. That was no answer
    /// to the message, so it does not count as a try, however often it happens; the user sees that it waits, and for what.
    Reached(Timestamp),
}

/// Why a message was not sent and will not be without the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FailureReason {
    /// A recipient's address does not exist or may not be written to.
    #[error("the server refused a recipient")]
    RecipientRefused,
    /// The message or a file is larger than the server takes.
    #[error("the message is too large for the server")]
    TooLarge,
    /// The account may not send now: its daily limit is reached, its mailbox is full or it is
    /// blocked.
    #[error("the account may not send mail now")]
    SendingNotAllowed,
    /// The address in From is not one the account may use.
    #[error("the account may not send from this address")]
    FromRefused,
    /// An address has letters outside ASCII before the `@`, and the account's server cannot send to such ones.
    #[error("the server cannot send to an international address")]
    InternationalAddress,
    /// A file could not be read or uploaded.
    #[error("a file could not be uploaded")]
    AttachmentFailed,
    /// The copy of a file that was made when it was attached is gone, or has other bytes. It has to be attached again.
    #[error("the copy of a file is damaged or gone")]
    FileDamaged,
    /// The server refused it for another reason.
    #[error("the server refused the message")]
    Refused,
    /// It was tried [`MAX_ATTEMPTS`] times.
    #[error("it was tried too often")]
    TriedTooOften,
    /// It was sent from another device before this one came to it, perhaps with another text. It is
    /// not [sent again](OutboxItem::send_again): the recipients would have it twice.
    #[error("it was sent from another device")]
    SentElsewhere,
    /// It was thrown away on another device. Only the user can say that it goes all the same.
    #[error("it was deleted on another device")]
    DeletedElsewhere,
    /// Its draft is not at the server any more, which does not say whether another device sent or deleted it. Only the user can say that
    /// it goes all the same.
    #[error("its draft is no longer on the server")]
    GoneFromServer,
    /// What is there to be sent is not what the user agreed to. That is a fault of ours, and nothing goes.
    #[error("it is not what the user agreed to send")]
    NotAsAgreed,
    /// It is to be signed or encrypted, and the system's credential store with the passphrase of our key is locked. It goes by itself later.
    #[error("the credential store is locked")]
    KeyringLocked,
    /// The same, and there is no credential store.
    #[error("there is no credential store")]
    NoKeyring,
    /// The same, and the user keeps the passphrase of the key.
    #[error("the key is locked")]
    KeyLocked,
    /// Our key can't be unlocked at all, or there is none any more.
    #[error("the key can't be used")]
    KeyUnusable,
    /// Our key ended or was withdrawn.
    #[error("the key is over")]
    KeyOver,
    /// Somebody it goes to has no key any more that it could be encrypted with.
    #[error("somebody has no key")]
    RecipientKey,
    /// Encryption doesn't work on this computer.
    #[error("encryption doesn't work here")]
    NoEncryption,
}

/// Where a message is on its way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// "Undo" is offered; nothing is sent yet.
    Held {
        /// When that ends, for showing the seconds left. The engine's own timer decides, since a
        /// clock can be set.
        until: Timestamp,
    },
    /// It goes out as soon as what it waits for is there.
    Queued(Wait),
    /// The request is being made.
    Sending(AttemptId),
    /// The request was made and no answer came. It may have been sent.
    Unknown(AttemptId),
    /// It was not sent, and why.
    Failed(FailureReason),
    /// It was sent. Nothing changes that.
    Sent,
    /// It is a draft again.
    TakenBack,
}

/// What came of an attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The server took it.
    Accepted,
    /// It certainly did not reach the server or was turned away for now (no connection, "try again
    /// later"): worth another attempt after the wait.
    NotAccepted(Wait),
    /// It was not made, for a reason on this side: my-mail is ending, or the disk had no room for the note that has to come before
    /// it. Another goes after the wait, and it does not count as a try.
    NotMade(Wait),
    /// The server refused it for good.
    Refused(FailureReason),
    /// The connection ended after the request went out, or the answer makes no sense.
    NoAnswer,
}

/// What was found when somebody looked on the server for a message that may have been sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    /// It is among the sent messages.
    Sent,
    /// It was certainly not sent: the draft is still there, unsent, and the request cannot be under
    /// way any more. Not finding it among the sent messages is not enough.
    NotSent,
    /// It cannot be told, or not yet.
    Inconclusive,
}

/// Something that cannot happen in the state a message is in. Nothing changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("this cannot happen to a message that is {state:?}")]
pub struct NotNow {
    /// The state it is in.
    pub state: State,
}

/// A message on its way out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutboxItem {
    state: State,
    /// How many attempts were begun.
    attempts: u32,
    /// How many of them count towards [`MAX_ATTEMPTS`].
    counted: u32,
    unanswered: bool,
    uploads_pending: bool,
}

/// An item as it is written down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Record {
    /// Its state.
    pub state: State,
    /// How many attempts were begun.
    pub attempts: u32,
    /// How many of them count towards [`MAX_ATTEMPTS`].
    pub counted: u32,
    /// Whether one of them ended without an answer.
    pub unanswered: bool,
    /// Whether files are still being uploaded.
    pub uploads_pending: bool,
}

impl OutboxItem {
    /// A message the user just sent, at `now`.
    #[must_use]
    pub fn new(now: Timestamp, undo: UndoWindow, uploads_pending: bool) -> Self {
        let state = if undo == UndoWindow::Off {
            State::Queued(Wait::Nothing)
        } else {
            // At most 30 000.
            let window = i64::try_from(undo.duration().as_millis()).unwrap_or_default();
            State::Held {
                until: Timestamp::from_unix_millis(now.unix_millis().saturating_add(window)),
            }
        };
        Self {
            state,
            attempts: 0,
            counted: 0,
            unanswered: false,
            uploads_pending,
        }
    }

    /// An item written down before the program ended, by whatever way it did.
    ///
    /// One that was held goes out: the user asked for it, and the time to undo is over. One that
    /// was being sent may have been. What a queued one waited for is found out anew, but a pause
    /// the server asked for is kept.
    #[must_use]
    pub fn restored(record: Record) -> Self {
        let state = match record.state {
            State::Held { .. }
            | State::Queued(Wait::Connection | Wait::SignIn | Wait::Reached(_)) => {
                State::Queued(Wait::Nothing)
            }
            State::Sending(attempt) => State::Unknown(attempt),
            state => state,
        };
        // An attempt that is named was begun, whatever the count says.
        let begun = match state {
            State::Unknown(attempt) => attempt.raw(),
            _ => 0,
        };
        Self {
            state,
            attempts: record.attempts.max(begun),
            counted: record.counted,
            unanswered: record.unanswered || begun > 0,
            uploads_pending: record.uploads_pending,
        }
    }

    /// The same for an item whose last attempt certainly did not hand the message over: whoever makes the attempts writes down
    /// the moment from which nobody knows, and there is no such note. So one that was being sent goes by itself again.
    ///
    /// Only the last attempt is meant. One that is [`Unknown`](State::Unknown) stays so, and so does the doubt about an earlier
    /// one ([`was_unanswered`](Self::was_unanswered)).
    #[must_use]
    pub fn restored_unsent(record: Record) -> Self {
        let State::Sending(attempt) = record.state else {
            return Self::restored(record);
        };
        Self::restored(Record {
            state: State::Queued(Wait::Nothing),
            // It was begun, whatever the count says: its number is not given again.
            attempts: record.attempts.max(attempt.raw()),
            ..record
        })
    }

    /// The item for writing down.
    #[must_use]
    pub const fn record(&self) -> Record {
        Record {
            state: self.state,
            attempts: self.attempts,
            counted: self.counted,
            unanswered: self.unanswered,
            uploads_pending: self.uploads_pending,
        }
    }

    /// Whether an attempt ended without an answer, so that one of ours may be what sent the message
    /// when it turns out to be sent. An attempt that was turned away is no reason to think so.
    #[must_use]
    pub const fn was_unanswered(&self) -> bool {
        self.unanswered
    }

    /// Where it is.
    #[must_use]
    pub const fn state(&self) -> State {
        self.state
    }

    /// Whether files are still being uploaded. It waits for them in the queue.
    #[must_use]
    pub const fn uploads_pending(&self) -> bool {
        self.uploads_pending
    }

    /// Whether [`begin`](Self::begin) may be called at `now`.
    #[must_use]
    pub fn is_ready(&self, now: Timestamp) -> bool {
        !self.uploads_pending
            && match self.state {
                State::Queued(Wait::Nothing) => true,
                State::Queued(Wait::Until(time) | Wait::Reached(time)) => time <= now,
                _ => false,
            }
    }

    /// Whether the user can still take it back.
    #[must_use]
    pub const fn can_take_back(&self) -> bool {
        matches!(
            self.state,
            State::Held { .. } | State::Queued(_) | State::Failed(_)
        )
    }

    /// Whether it still has to be dealt with: the status bar counts these.
    #[must_use]
    pub const fn is_open(&self) -> bool {
        !matches!(self.state, State::Sent | State::TakenBack)
    }

    const fn not_now(&self) -> NotNow {
        NotNow { state: self.state }
    }

    /// The time to undo is over, or the program is about to end.
    ///
    /// # Errors
    /// When it was not held.
    pub fn end_hold(&mut self) -> Result<(), NotNow> {
        if !matches!(self.state, State::Held { .. }) {
            return Err(self.not_now());
        }
        self.state = State::Queued(Wait::Nothing);
        Ok(())
    }

    /// The user takes it back; it is a draft again.
    ///
    /// # Errors
    /// When it is being sent, may have been sent or was sent.
    pub fn take_back(&mut self) -> Result<(), NotNow> {
        if !self.can_take_back() {
            return Err(self.not_now());
        }
        self.state = State::TakenBack;
        Ok(())
    }

    /// The uploads of its files ended, or began again.
    pub fn set_uploads_pending(&mut self, pending: bool) {
        self.uploads_pending = pending;
    }

    /// Something that has to be done before it can be sent failed for good, such as the upload of a
    /// file. (For one that may work later, see [`wait_for`](Self::wait_for).) When the user
    /// [sends it again](Self::send_again) it has to be done again.
    ///
    /// # Errors
    /// When it is neither held nor queued: an attempt has its own [outcome](Self::finish).
    pub fn fail(&mut self, reason: FailureReason) -> Result<(), NotNow> {
        if !matches!(self.state, State::Held { .. } | State::Queued(_)) {
            return Err(self.not_now());
        }
        self.state = State::Failed(reason);
        Ok(())
    }

    /// Something it needs is not there: the connection, or the user's sign-in.
    ///
    /// # Errors
    /// When it is not queued.
    pub fn wait_for(&mut self, wait: Wait) -> Result<(), NotNow> {
        if !matches!(self.state, State::Queued(_)) {
            return Err(self.not_now());
        }
        self.state = State::Queued(wait);
        Ok(())
    }

    /// An attempt begins. Write the item down before making the request.
    ///
    /// # Errors
    /// When it is not [ready](Self::is_ready).
    pub fn begin(&mut self, now: Timestamp) -> Result<AttemptId, NotNow> {
        if !self.is_ready(now) {
            return Err(self.not_now());
        }
        let Some(number) = self.attempts.checked_add(1) else {
            return Err(self.not_now());
        };
        self.attempts = number;
        let attempt = AttemptId(number);
        self.state = State::Sending(attempt);
        Ok(attempt)
    }

    /// What came of `attempt`.
    ///
    /// An answer can come late, after the attempt was given up and even after another began. That
    /// the server accepted it counts whenever it comes; everything else counts only for the attempt
    /// that is under way or unanswered.
    ///
    /// # Errors
    /// When the answer changes nothing: it is late, or the attempt was never begun.
    pub fn finish(&mut self, attempt: AttemptId, outcome: Outcome) -> Result<(), NotNow> {
        let was_begun = attempt.raw() >= 1 && attempt.raw() <= self.attempts;
        let is_current = matches!(
            self.state,
            State::Sending(own) | State::Unknown(own) if own == attempt
        );
        match outcome {
            Outcome::Accepted if was_begun && self.state != State::Sent => {
                self.state = State::Sent;
                Ok(())
            }
            Outcome::NoAnswer if self.state == State::Sending(attempt) => {
                self.state = State::Unknown(attempt);
                self.unanswered = true;
                Ok(())
            }
            Outcome::NotAccepted(wait) if is_current => {
                self.retry(wait);
                Ok(())
            }
            Outcome::NotMade(wait) if is_current => {
                self.state = State::Queued(wait);
                Ok(())
            }
            Outcome::Refused(reason) if is_current => {
                self.state = State::Failed(reason);
                Ok(())
            }
            _ => Err(self.not_now()),
        }
    }

    /// Puts it back in the queue, or gives up when it was tried often enough.
    fn retry(&mut self, wait: Wait) {
        if !matches!(wait, Wait::Connection | Wait::SignIn | Wait::Reached(_)) {
            self.counted = self.counted.saturating_add(1);
        }
        self.state = if self.counted >= MAX_ATTEMPTS {
            State::Failed(FailureReason::TriedTooOften)
        } else {
            State::Queued(wait)
        };
    }

    /// What was found on the server about a message that may have been sent.
    ///
    /// That it was sent is also taken for one that waits to go once more, or was refused then: an earlier attempt that got no
    /// answer came through.
    ///
    /// # Errors
    /// When that was not the question.
    pub fn verified(&mut self, evidence: Evidence) -> Result<(), NotNow> {
        let is_again = self.unanswered && matches!(self.state, State::Queued(_) | State::Failed(_));
        if is_again && evidence == Evidence::Sent {
            self.state = State::Sent;
            return Ok(());
        }
        if !matches!(self.state, State::Unknown(_)) {
            return Err(self.not_now());
        }
        match evidence {
            Evidence::Sent => self.state = State::Sent,
            Evidence::NotSent => self.retry(Wait::Nothing),
            Evidence::Inconclusive => {}
        }
        Ok(())
    }

    /// The user wants it sent again: after a failure, or although it may have been sent. For the
    /// second the interface says that the recipients may get it twice; it is the only way to a
    /// second copy.
    ///
    /// # Errors
    /// In every other state, and when it was sent from another device.
    pub fn send_again(&mut self) -> Result<(), NotNow> {
        if !matches!(self.state, State::Failed(_) | State::Unknown(_))
            || self.state == State::Failed(FailureReason::SentElsewhere)
        {
            return Err(self.not_now());
        }
        self.counted = 0;
        self.state = State::Queued(Wait::Nothing);
        Ok(())
    }

    /// The user found it among the sent messages themselves, or no longer wants to be asked about a
    /// message that may have been sent, or was sent from another device. Also when a later attempt was refused: that says nothing of the one
    /// before it that had no answer.
    ///
    /// # Errors
    /// When there is no such question.
    pub fn dismiss(&mut self) -> Result<(), NotNow> {
        match self.state {
            State::Failed(FailureReason::SentElsewhere) => {
                self.state = State::Sent;
                Ok(())
            }
            State::Failed(_) | State::Unknown(_) => self.verified(Evidence::Sent),
            _ => Err(self.not_now()),
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const NOW: Timestamp = Timestamp::from_unix_millis(1_000_000);

    fn queued() -> OutboxItem {
        OutboxItem::new(NOW, UndoWindow::Off, false)
    }

    fn sending() -> (OutboxItem, AttemptId) {
        let mut item = queued();
        let attempt = item.begin(NOW).unwrap();
        (item, attempt)
    }

    #[test]
    fn a_message_is_held_then_sent() {
        let mut item = OutboxItem::new(NOW, UndoWindow::default(), false);
        let until = Timestamp::from_unix_millis(1_010_000);
        assert_eq!(item.state(), State::Held { until });
        assert!(!item.is_ready(until) && item.can_take_back());
        assert!(item.begin(until).is_err());
        item.end_hold().unwrap();
        assert!(item.end_hold().is_err());
        let attempt = item.begin(NOW).unwrap();
        assert!(!item.can_take_back() && item.take_back().is_err());
        item.finish(attempt, Outcome::Accepted).unwrap();
        assert!(item.state() == State::Sent && !item.is_open());
    }

    #[test]
    fn only_an_attempt_without_an_answer_leaves_a_doubt() {
        let (mut item, first) = sending();
        item.finish(first, Outcome::NotAccepted(Wait::Nothing))
            .unwrap();
        assert!(!item.was_unanswered(), "it was turned away");
        let second = item.begin(NOW).unwrap();
        assert!(!item.was_unanswered());
        item.finish(second, Outcome::NoAnswer).unwrap();
        assert!(item.was_unanswered());
        // It stays so whatever comes after, also when it is written down.
        item.send_again().unwrap();
        let third = item.begin(NOW).unwrap();
        item.finish(third, Outcome::Refused(FailureReason::Refused))
            .unwrap();
        assert!(OutboxItem::restored(item.record()).was_unanswered());
        // The program ended during an attempt.
        let (item, _) = sending();
        assert!(!item.was_unanswered());
        assert!(OutboxItem::restored(item.record()).was_unanswered());
        // A message the user sends anew is another one.
        assert!(!queued().was_unanswered());
    }

    #[test]
    fn undo_makes_it_a_draft_again() {
        for mut item in [OutboxItem::new(NOW, UndoWindow::Seconds5, false), queued()] {
            item.take_back().unwrap();
            assert_eq!(item.state(), State::TakenBack);
            assert!(item.begin(NOW).is_err() && item.send_again().is_err());
            assert!(item.take_back().is_err() && !item.is_open());
        }
        assert_eq!(
            UndoWindow::ALL.map(|w| w.duration().as_secs()),
            [0, 5, 10, 20, 30]
        );
    }

    #[test]
    fn it_waits_for_what_it_needs() {
        let mut item = OutboxItem::new(NOW, UndoWindow::Off, true);
        assert!(!item.is_ready(NOW) && item.uploads_pending());
        item.set_uploads_pending(false);
        assert!(item.is_ready(NOW));
        item.wait_for(Wait::Connection).unwrap();
        assert!(!item.is_ready(NOW));
        let later = Timestamp::from_unix_millis(1_000_001);
        item.wait_for(Wait::Until(later)).unwrap();
        assert!(!item.is_ready(NOW) && item.is_ready(later));
        item.wait_for(Wait::Nothing).unwrap();
        item.begin(NOW).unwrap();
        assert!(item.wait_for(Wait::Connection).is_err());
    }

    #[test]
    fn a_lost_answer_is_no_reason_to_send_again() {
        let (mut item, attempt) = sending();
        item.finish(attempt, Outcome::NoAnswer).unwrap();
        assert_eq!(item.state(), State::Unknown(attempt));
        assert!(!item.is_ready(NOW) && item.begin(NOW).is_err() && item.take_back().is_err());
        item.verified(Evidence::Inconclusive).unwrap();
        assert_eq!(item.state(), State::Unknown(attempt));
        let mut found = item;
        found.verified(Evidence::Sent).unwrap();
        assert_eq!(found.state(), State::Sent);
        assert!(found.verified(Evidence::NotSent).is_err());
        let mut dismissed = item;
        dismissed.dismiss().unwrap();
        assert_eq!(dismissed.state(), State::Sent);
        let mut again = item;
        again.send_again().unwrap();
        assert!(again.is_ready(NOW));
        item.verified(Evidence::NotSent).unwrap();
        assert_eq!(item.begin(NOW).unwrap().raw(), 2);
    }

    /// The first is found while it waits to go once more, or after that was refused. Only "it was sent" is news then.
    #[test]
    fn what_is_found_after_a_doubt_ends_it_whatever_came_since() {
        let (mut item, attempt) = sending();
        item.finish(attempt, Outcome::NoAnswer).unwrap();
        item.send_again().unwrap();
        for evidence in [Evidence::NotSent, Evidence::Inconclusive] {
            assert!(item.verified(evidence).is_err());
        }
        let mut waiting = item;
        waiting.verified(Evidence::Sent).unwrap();
        assert_eq!(waiting.state(), State::Sent);

        let again = item.begin(NOW).unwrap();
        assert!(item.verified(Evidence::Sent).is_err(), "it is on its way");
        item.finish(again, Outcome::Refused(FailureReason::Refused))
            .unwrap();
        item.verified(Evidence::Sent).unwrap();
        assert_eq!(item.state(), State::Sent);

        let (mut item, attempt) = sending();
        item.finish(attempt, Outcome::Refused(FailureReason::Refused))
            .unwrap();
        assert!(item.verified(Evidence::Sent).is_err(), "nobody has it");
        assert!(queued().verified(Evidence::Sent).is_err());
    }

    #[test]
    fn late_answers_count_only_when_it_was_sent() {
        let (mut item, first) = sending();
        item.finish(first, Outcome::NoAnswer).unwrap();
        item.verified(Evidence::NotSent).unwrap();
        let second = item.begin(NOW).unwrap();
        for outcome in [
            Outcome::NoAnswer,
            Outcome::NotAccepted(Wait::Nothing),
            Outcome::Refused(FailureReason::Refused),
        ] {
            assert!(item.finish(first, outcome).is_err());
        }
        assert_eq!(item.state(), State::Sending(second));
        item.finish(first, Outcome::Accepted).unwrap();
        assert_eq!(item.state(), State::Sent);
        assert!(
            item.finish(second, Outcome::Refused(FailureReason::Refused))
                .is_err()
        );
        assert!(item.finish(second, Outcome::Accepted).is_err());
        assert_eq!(item.state(), State::Sent);
    }

    #[test]
    fn an_attempt_that_never_was_has_no_outcome() {
        let mut item = queued();
        for raw in [0, 1, 7] {
            let attempt = AttemptId::from_raw(raw);
            assert!(item.finish(attempt, Outcome::Accepted).is_err());
        }
        assert_eq!(item.state(), State::Queued(Wait::Nothing));
    }

    #[test]
    fn it_gives_up_after_enough_attempts() {
        let mut item = queued();
        for number in 1..=MAX_ATTEMPTS {
            // Being offline costs no attempt.
            let attempt = item.begin(NOW).unwrap();
            item.finish(attempt, Outcome::NotAccepted(Wait::Connection))
                .unwrap();
            item.wait_for(Wait::Nothing).unwrap();
            let attempt = item.begin(NOW).unwrap();
            item.finish(attempt, Outcome::NotAccepted(Wait::Until(NOW)))
                .unwrap();
            assert_eq!(item.is_ready(NOW), number < MAX_ATTEMPTS);
        }
        let failed = State::Failed(FailureReason::TriedTooOften);
        assert_eq!(item.state(), failed);
        assert!(item.is_open() && item.can_take_back());
        item.send_again().unwrap();
        assert!(item.is_ready(NOW));
    }

    #[test]
    fn a_refusal_is_the_users_to_solve() {
        let (mut item, attempt) = sending();
        item.finish(attempt, Outcome::Refused(FailureReason::TooLarge))
            .unwrap();
        assert_eq!(item.state(), State::Failed(FailureReason::TooLarge));
        assert!(!item.is_ready(NOW) && item.end_hold().is_err());
        item.take_back().unwrap();
    }

    #[test]
    fn a_message_whose_file_cannot_be_uploaded_fails() {
        for undo in [UndoWindow::Off, UndoWindow::Seconds10] {
            let mut item = OutboxItem::new(NOW, undo, true);
            item.fail(FailureReason::AttachmentFailed).unwrap();
            assert_eq!(item.state(), State::Failed(FailureReason::AttachmentFailed));
            assert!(item.is_open() && item.can_take_back());
            assert_eq!(OutboxItem::restored(item.record()), item);
            // Sent again it waits for the file again.
            item.send_again().unwrap();
            assert!(!item.is_ready(NOW));
            item.set_uploads_pending(false);
            assert!(item.is_ready(NOW));
        }
        // What may have been sent is not called failed.
        let (mut item, attempt) = sending();
        assert!(item.fail(FailureReason::AttachmentFailed).is_err());
        item.finish(attempt, Outcome::NoAnswer).unwrap();
        assert!(item.fail(FailureReason::AttachmentFailed).is_err());
        item.verified(Evidence::Sent).unwrap();
        assert!(item.fail(FailureReason::AttachmentFailed).is_err());
    }

    #[test]
    fn after_a_restart_nothing_is_sent_twice_or_forgotten() {
        let restored = |item: OutboxItem| OutboxItem::restored(item.record());
        let held = OutboxItem::new(NOW, UndoWindow::Seconds30, false);
        assert!(restored(held).is_ready(NOW));
        let mut offline = queued();
        offline.wait_for(Wait::Connection).unwrap();
        assert!(restored(offline).is_ready(NOW));
        let later = Wait::Until(Timestamp::from_unix_millis(2_000_000));
        offline.wait_for(later).unwrap();
        assert_eq!(restored(offline).state(), State::Queued(later));
        let (item, attempt) = sending();
        assert_eq!(restored(item).state(), State::Unknown(attempt));
        // A record whose count is behind its state.
        let odd = OutboxItem::restored(Record {
            attempts: 0,
            ..item.record()
        });
        let mut odd = odd;
        odd.finish(attempt, Outcome::Accepted).unwrap();
        let error = odd.begin(NOW).unwrap_err();
        assert_eq!(error, NotNow { state: State::Sent });
        assert_eq!(restored(odd), odd);
    }

    #[test]
    fn a_server_that_ends_the_conversation_costs_no_try() {
        let mut item = queued();
        let later = Timestamp::from_unix_millis(1_000_001);
        for _ in 0..3 * MAX_ATTEMPTS {
            let attempt = item.begin(later).unwrap();
            item.finish(attempt, Outcome::NotAccepted(Wait::Reached(later)))
                .unwrap();
            assert_eq!(item.state(), State::Queued(Wait::Reached(later)));
            assert!(!item.is_ready(NOW) && item.is_ready(later) && item.can_take_back());
        }
        assert_eq!(item.record().counted, 0);
        // The pause is ours, not the server's: the next start does not keep it.
        assert!(OutboxItem::restored(item.record()).is_ready(NOW));
        // A connection that comes back ends it.
        item.wait_for(Wait::Nothing).unwrap();
        assert!(item.is_ready(NOW));
        // Neither does one that was not made.
        let attempt = item.begin(later).unwrap();
        item.finish(attempt, Outcome::NotMade(Wait::Until(later)))
            .unwrap();
        assert_eq!(item.state(), State::Queued(Wait::Until(later)));
        assert!(
            item.finish(attempt, Outcome::NotMade(Wait::Nothing))
                .is_err()
        );
        assert_eq!(item.record().counted, 0);
    }

    #[test]
    fn an_attempt_that_certainly_did_not_leave_goes_by_itself_after_a_restart() {
        let (item, first) = sending();
        let mut unsent = OutboxItem::restored_unsent(item.record());
        assert_eq!(unsent.state(), State::Queued(Wait::Nothing));
        assert!(!unsent.was_unanswered());
        let second = unsent.begin(NOW).unwrap();
        assert!(
            second > first,
            "a late answer to the first is not the second's"
        );
        // A record whose count is behind its state.
        let odd = Record {
            attempts: 0,
            ..item.record()
        };
        assert_eq!(OutboxItem::restored_unsent(odd).record().attempts, 1);
    }

    #[test]
    fn a_doubt_outlives_an_attempt_that_did_not_leave() {
        let (mut item, first) = sending();
        item.finish(first, Outcome::NoAnswer).unwrap();
        // Nothing was tried after it: that is still the question.
        assert_eq!(
            OutboxItem::restored_unsent(item.record()).state(),
            State::Unknown(first)
        );
        item.send_again().unwrap();
        item.begin(NOW).unwrap();
        let unsent = OutboxItem::restored_unsent(item.record());
        assert!(unsent.is_ready(NOW), "the user said so");
        assert!(unsent.was_unanswered());
        // Everything else is as after any other end.
        for state in [
            State::Held { until: NOW },
            State::Queued(Wait::SignIn),
            State::Queued(Wait::Until(NOW)),
            State::Failed(FailureReason::Refused),
            State::Sent,
            State::TakenBack,
        ] {
            let record = Record {
                state,
                ..item.record()
            };
            assert_eq!(
                OutboxItem::restored_unsent(record),
                OutboxItem::restored(record)
            );
        }
    }

    /// What can happen to a message, in any order.
    #[derive(Debug, Clone, Copy)]
    enum Happens {
        EndHold,
        TakeBack,
        Uploads(bool),
        Wait(bool),
        /// The engine begins if it may; the request reaches the server or not. What was not `marked` cannot have.
        Begin {
            arrives: bool,
            is_marked: bool,
        },
        /// The answer to attempt `n` (counted from the last) comes, or is lost.
        Answer {
            back: usize,
            lost: bool,
        },
        Look,
        Fail,
        SendAgain,
        Restart,
        /// By an engine that marks the moment from which nobody knows.
        RestartMarked,
    }

    fn happens() -> impl Strategy<Value = Happens> {
        prop_oneof![
            Just(Happens::EndHold),
            Just(Happens::TakeBack),
            any::<bool>().prop_map(Happens::Uploads),
            any::<bool>().prop_map(Happens::Wait),
            (any::<bool>(), any::<bool>()).prop_map(|(arrives, is_marked)| Happens::Begin {
                arrives: arrives && is_marked,
                is_marked,
            }),
            (0_usize..3, any::<bool>()).prop_map(|(back, lost)| Happens::Answer { back, lost }),
            Just(Happens::Look),
            Just(Happens::Fail),
            Just(Happens::SendAgain),
            Just(Happens::Restart),
            Just(Happens::RestartMarked),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2000))]

        /// A server that counts copies, an engine that keeps the rules, and everything that can go
        /// wrong between them.
        #[test]
        fn no_message_is_sent_twice(
            events in proptest::collection::vec(happens(), 0..60),
            undo in prop::sample::select(UndoWindow::ALL.to_vec()),
        ) {
            let mut item = OutboxItem::new(NOW, undo, false);
            // Whether each attempt reached the server.
            let mut arrived: Vec<bool> = Vec::new();
            let mut is_last_marked = false;
            let mut risks_taken = 0;
            for event in events {
                let before = item;
                let copies = arrived.iter().filter(|arrived| **arrived).count();
                match event {
                    Happens::EndHold => { let _ = item.end_hold(); }
                    Happens::TakeBack => {
                        if item.take_back().is_ok() && risks_taken == 0 {
                            prop_assert_eq!(copies, 0, "taken back after it was sent");
                        }
                    }
                    Happens::Uploads(pending) => item.set_uploads_pending(pending),
                    Happens::Wait(wait) => {
                        let wait = if wait { Wait::Connection } else { Wait::Nothing };
                        let _ = item.wait_for(wait);
                    }
                    Happens::Begin { arrives, is_marked } => {
                        if let Ok(attempt) = item.begin(NOW) {
                            is_last_marked = is_marked;
                            arrived.push(arrives);
                            prop_assert_eq!(attempt.raw() as usize, arrived.len());
                            prop_assert!(!before.uploads_pending());
                        }
                    }
                    Happens::Answer { back, lost } => {
                        let Some(index) = arrived.len().checked_sub(back + 1) else { continue };
                        let attempt = AttemptId::from_raw(u32::try_from(index + 1).unwrap());
                        let outcome = match (lost, arrived[index]) {
                            (true, _) => Outcome::NoAnswer,
                            (false, true) => Outcome::Accepted,
                            (false, false) if index % 2 == 0 => {
                                Outcome::NotAccepted(Wait::Reached(NOW))
                            }
                            (false, false) => Outcome::NotAccepted(Wait::Nothing),
                        };
                        let _ = item.finish(attempt, outcome);
                    }
                    Happens::Look => {
                        let evidence = if copies > 0 { Evidence::Sent } else { Evidence::NotSent };
                        let _ = item.verified(evidence);
                    }
                    Happens::Fail => {
                        if item.fail(FailureReason::AttachmentFailed).is_ok() && risks_taken == 0 {
                            prop_assert_eq!(copies, 0, "called failed after it was sent");
                        }
                    }
                    Happens::SendAgain => {
                        let may_be_sent = matches!(item.state(), State::Unknown(_));
                        if item.send_again().is_ok() {
                            risks_taken += usize::from(may_be_sent);
                        }
                    }
                    Happens::Restart => item = OutboxItem::restored(item.record()),
                    Happens::RestartMarked => {
                        item = if is_last_marked {
                            OutboxItem::restored(item.record())
                        } else {
                            OutboxItem::restored_unsent(item.record())
                        };
                    }
                }
                let copies = arrived.iter().filter(|arrived| **arrived).count();
                prop_assert!(copies <= 1 + risks_taken, "{} copies", copies);
                if before.state() == State::Sent {
                    prop_assert_eq!(item.state(), State::Sent);
                }
                if item.state() == State::Sent {
                    prop_assert!(copies > 0, "called sent, but it was not");
                }
            }
        }
    }

    #[test]
    fn what_was_sent_from_another_device_is_never_sent_again() {
        let mut item = OutboxItem::new(NOW, UndoWindow::Off, false);
        item.fail(FailureReason::SentElsewhere).unwrap();
        assert!(item.send_again().is_err());
        assert!(item.can_take_back(), "its text is still the user's");
        item.dismiss().unwrap();
        assert_eq!(item.state(), State::Sent);
    }

    /// What became of the attempt without an answer is not known by the "no" to a later one.
    #[test]
    fn refused_after_a_doubt_the_user_can_say_that_it_was_sent() {
        let (mut item, attempt) = sending();
        item.finish(attempt, Outcome::NoAnswer).unwrap();
        item.send_again().unwrap();
        let attempt = item.begin(NOW).unwrap();
        item.finish(attempt, Outcome::Refused(FailureReason::Refused))
            .unwrap();
        item.dismiss().unwrap();
        assert_eq!(item.state(), State::Sent);

        let (mut item, attempt) = sending();
        item.finish(attempt, Outcome::Refused(FailureReason::Refused))
            .unwrap();
        assert!(item.dismiss().is_err(), "nobody has it");
    }

    #[test]
    fn what_was_deleted_on_another_device_goes_when_the_user_says_so() {
        let mut item = OutboxItem::new(NOW, UndoWindow::Off, false);
        item.fail(FailureReason::DeletedElsewhere).unwrap();
        assert!(item.dismiss().is_err(), "nobody sent it");
        item.send_again().unwrap();
        assert_eq!(item.state(), State::Queued(Wait::Nothing));
    }
}
