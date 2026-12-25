//! When an import waits, for what, and how long it will take. Pure: whoever asks brings the time.

use std::collections::VecDeque;
use std::time::Duration;

use my_mail_model::Timestamp;
use my_mail_provider::ErrorKind;

const SECOND: i64 = 1000;
const HOUR: i64 = 60 * 60 * SECOND;
/// The hours of a day, and one more: of the oldest hour nobody knows which part of it is over.
const DAY: i64 = 25;

/// The first pause after a server had no time, and the longest.
const PAUSE: Duration = Duration::from_secs(30);
const LONGEST_PAUSE: Duration = Duration::from_mins(30);

/// Why an import stands still.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImportReason {
    /// No connection.
    Offline,
    /// The account has to sign in again.
    SignIn,
    /// The user has to agree to one thing more.
    Permission,
    /// The organisation or the provider does not allow it.
    Blocked,
    /// The server has no time.
    Busy,
    /// What the provider takes in a day is used up.
    Daily,
    /// The mailbox is full.
    ServerFull,
    /// This computer's disk nearly is.
    Disk,
    /// The folder at the server is gone.
    FolderGone,
    /// The server refuses one message after the other.
    Refusing,
    /// The file is not where it was.
    FileMissing,
    /// Another program has it open.
    FileInUse,
    /// It is another one than at the first look.
    FileChanged,
    /// The file cannot be read.
    FileUnreadable,
    /// Its password is asked for again after a restart.
    Password,
    /// The program that reads Outlook files cannot run here.
    NoReader,
}

/// What brings an import on that waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GoesOn {
    /// The time, whatever is told besides.
    Time,
    /// The connection, or the time.
    Connection,
    /// Somebody signs in or agrees.
    SignIn,
    /// The user presses a button.
    User,
}

impl ImportReason {
    pub(crate) const ALL: [Self; 16] = [
        Self::Offline,
        Self::SignIn,
        Self::Permission,
        Self::Blocked,
        Self::Busy,
        Self::Daily,
        Self::ServerFull,
        Self::Disk,
        Self::FolderGone,
        Self::Refusing,
        Self::FileMissing,
        Self::FileInUse,
        Self::FileChanged,
        Self::FileUnreadable,
        Self::Password,
        Self::NoReader,
    ];

    /// As it is stored. Never changed.
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::SignIn => "sign_in",
            Self::Permission => "permission",
            Self::Blocked => "blocked",
            Self::Busy => "busy",
            Self::Daily => "daily",
            Self::ServerFull => "server_full",
            Self::Disk => "disk",
            Self::FolderGone => "folder_gone",
            Self::Refusing => "refusing",
            Self::FileMissing => "file_missing",
            Self::FileInUse => "file_in_use",
            Self::FileChanged => "file_changed",
            Self::FileUnreadable => "file_unreadable",
            Self::Password => "password",
            Self::NoReader => "no_reader",
        }
    }

    pub(crate) fn from_code(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|own| own.code() == code)
    }

    pub(crate) const fn goes_on(self) -> GoesOn {
        match self {
            Self::Offline => GoesOn::Connection,
            Self::Busy | Self::Daily | Self::Disk | Self::FileInUse => GoesOn::Time,
            Self::SignIn | Self::Permission => GoesOn::SignIn,
            Self::Blocked
            | Self::ServerFull
            | Self::FolderGone
            | Self::Refusing
            | Self::FileMissing
            | Self::FileChanged
            | Self::FileUnreadable
            | Self::Password
            | Self::NoReader => GoesOn::User,
        }
    }
}

/// An import stands still.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Hold {
    /// Why.
    pub(crate) reason: ImportReason,
    /// When it is tried again by itself; `None` when only [`GoesOn`] says so.
    pub(crate) until: Option<Timestamp>,
}

impl Hold {
    /// The server had no time.
    pub(crate) fn busy(after: Option<Duration>, misses: u32, now: Timestamp) -> Self {
        Self {
            reason: ImportReason::Busy,
            until: Some(later(now, after.unwrap_or_else(|| pause(misses)))),
        }
    }

    /// Whether no time and no connection ends it, but only something the user does.
    pub(crate) const fn needs_the_user(&self) -> bool {
        matches!(self.reason.goes_on(), GoesOn::SignIn | GoesOn::User)
    }

    /// For a reason that is looked at again each minute.
    pub(crate) fn a_minute(reason: ImportReason, now: Timestamp) -> Self {
        Self {
            reason,
            until: Some(later(now, Duration::from_mins(1))),
        }
    }
}

fn later(now: Timestamp, after: Duration) -> Timestamp {
    let after = i64::try_from(after.as_millis()).unwrap_or(i64::MAX);
    Timestamp::from_unix_millis(now.unix_millis().saturating_add(after))
}

/// How long to wait after the server had no time `misses` times in a row before.
fn pause(misses: u32) -> Duration {
    PAUSE
        .saturating_mul(1_u32.checked_shl(misses).unwrap_or(u32::MAX))
        .min(LONGEST_PAUSE)
}

/// Whether an error is about everything, and what it means for the import; `None` when it is about the one message.
pub(crate) fn hold_after(
    kind: ErrorKind,
    after: Option<Duration>,
    misses: u32,
    now: Timestamp,
) -> Option<Hold> {
    let timed = |reason| Hold {
        reason,
        until: Some(later(now, after.unwrap_or_else(|| pause(misses)))),
    };
    let asks = |reason| Hold {
        reason,
        until: None,
    };
    Some(match kind {
        ErrorKind::Offline | ErrorKind::NotSecure | ErrorKind::PrivateServer => {
            timed(ImportReason::Offline)
        }
        // A slow line can be a better one soon.
        ErrorKind::Throttled
        | ErrorKind::ServiceUnavailable
        | ErrorKind::TooSlow
        | ErrorKind::Cancelled => Hold::busy(after, misses, now),
        ErrorKind::SignInAgain => asks(ImportReason::SignIn),
        ErrorKind::PermissionMissing => asks(ImportReason::Permission),
        ErrorKind::BlockedByAdmin
        | ErrorKind::ApiDisabled
        | ErrorKind::MailboxUnavailable
        | ErrorKind::Unsupported => asks(ImportReason::Blocked),
        ErrorKind::QuotaExceeded => asks(ImportReason::ServerFull),
        ErrorKind::NotFound => asks(ImportReason::FolderGone),
        ErrorKind::OutcomeUnknown
        | ErrorKind::CursorExpired
        | ErrorKind::AccessDenied
        | ErrorKind::TooLarge
        | ErrorKind::AlreadyExists
        | ErrorKind::InvalidRecipients
        | ErrorKind::SendingLimit
        | ErrorKind::Changed
        | ErrorKind::Other => return None,
    })
}

/// The hour a time is in, since 1970: how the bytes of a day are kept.
pub(crate) const fn hour_of(time: Timestamp) -> i64 {
    time.unix_millis().div_euclid(HOUR)
}

/// When the next `size` bytes may go to a provider that takes `a_day`, after what went in each hour. `None`: at once.
///
/// A message larger than all of a day goes when nothing else went that day; otherwise it never would.
pub(crate) fn wait_for_day(
    hours: &[(i64, u64)],
    a_day: u64,
    size: u64,
    now: Timestamp,
) -> Option<Timestamp> {
    let mut hours: Vec<_> = hours
        .iter()
        .copied()
        .filter(|(hour, bytes)| *bytes > 0 && hour_of(now) < hour + DAY)
        .collect();
    hours.sort_unstable();
    let mut used = hours
        .iter()
        .fold(0_u64, |sum, (_, bytes)| sum.saturating_add(*bytes));
    let mut free_at = None;
    for (hour, bytes) in hours {
        if used.saturating_add(size) <= a_day {
            break;
        }
        used = used.saturating_sub(bytes);
        free_at = Some(Timestamp::from_unix_millis((hour + DAY) * HOUR));
    }
    free_at
}

/// How fast it went lately.
#[derive(Debug, Default)]
pub(crate) struct Speed {
    /// Time and bytes, the oldest first, of an hour.
    seen: VecDeque<(Timestamp, u64)>,
    began: Option<Timestamp>,
}

impl Speed {
    /// So many bytes went in. A clock that was put back begins anew.
    pub(crate) fn add(&mut self, now: Timestamp, bytes: u64) {
        if self.seen.back().is_some_and(|(last, _)| *last > now) {
            self.rest();
        }
        self.began.get_or_insert(now);
        self.seen.push_back((now, bytes));
        while self
            .seen
            .front()
            .is_some_and(|(at, _)| now.unix_millis() - at.unix_millis() > HOUR)
        {
            self.seen.pop_front();
        }
    }

    /// The import stood still: what comes now is measured anew.
    pub(crate) fn rest(&mut self) {
        self.seen.clear();
        self.began = None;
    }

    /// How long `left` bytes will take. Nobody knows in the first five minutes. With a provider that takes only so much
    /// `a_day` it is never less than that allows.
    pub(crate) fn left(&self, now: Timestamp, left: u64, a_day: Option<u64>) -> Option<Duration> {
        let by_day = a_day.map(|a_day| at_a_day(left, a_day));
        // More than a day by that alone: the speed of an hour says nothing.
        if let Some(by_day) = by_day
            && by_day > Duration::from_hours(24)
        {
            return Some(by_day);
        }
        let since = self
            .began
            .map(|began| now.unix_millis() - began.unix_millis())?;
        if since < 5 * 60 * SECOND {
            return None;
        }
        let millis = u128::try_from(since.min(HOUR)).ok()?;
        let bytes: u128 = self.seen.iter().map(|(_, bytes)| u128::from(*bytes)).sum();
        let left = (u128::from(left) * millis).checked_div(bytes)?;
        Some(Duration::from_millis(
            u64::try_from(left).unwrap_or(u64::MAX),
        ))
    }
}

/// How long `bytes` take at so many `a_day`.
pub(crate) fn at_a_day(bytes: u64, a_day: u64) -> Duration {
    let seconds = u128::from(bytes) * 24 * 60 * 60 / u128::from(a_day.max(1));
    Duration::from_secs(u64::try_from(seconds).unwrap_or(u64::MAX))
}

/// The quarter, 1 to 4, that was reached between `before` and `now` of `all`, for the screen reader.
pub(crate) fn quarter(before: u64, now: u64, all: u64) -> Option<u8> {
    let of = |done: u64| {
        let quarters = (u128::from(done.min(all)) * 4).checked_div(u128::from(all));
        quarters.and_then(|quarters| u8::try_from(quarters).ok())
    };
    let (before, now) = (of(before)?, of(now)?);
    (now > before).then_some(now)
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: i64 = 500_000 * HOUR;

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(START + millis)
    }

    #[test]
    fn a_reason_comes_back_from_its_code() {
        for reason in ImportReason::ALL {
            assert_eq!(ImportReason::from_code(reason.code()), Some(reason));
        }
        assert_eq!(ImportReason::from_code(""), None);
    }

    #[test]
    fn what_waits_for_nobody_has_a_time() {
        for (kind, reason) in [
            (ErrorKind::Offline, ImportReason::Offline),
            (ErrorKind::Throttled, ImportReason::Busy),
            (ErrorKind::TooSlow, ImportReason::Busy),
            (ErrorKind::SignInAgain, ImportReason::SignIn),
            (ErrorKind::PermissionMissing, ImportReason::Permission),
            (ErrorKind::ApiDisabled, ImportReason::Blocked),
            (ErrorKind::QuotaExceeded, ImportReason::ServerFull),
            (ErrorKind::NotFound, ImportReason::FolderGone),
        ] {
            let hold = hold_after(kind, None, 0, at(0)).unwrap();
            assert_eq!(hold.reason, reason);
            let by_itself = matches!(reason.goes_on(), GoesOn::Time | GoesOn::Connection);
            assert_eq!(hold.until.is_some(), by_itself, "{kind:?}");
            assert_eq!(hold.needs_the_user(), !by_itself, "{kind:?}");
        }
        for kind in [
            ErrorKind::OutcomeUnknown,
            ErrorKind::Other,
            ErrorKind::TooLarge,
        ] {
            assert_eq!(hold_after(kind, None, 0, at(0)), None);
        }
        let hold = Hold::a_minute(ImportReason::Disk, at(0));
        assert_eq!(hold.until, Some(at(60_000)));
    }

    #[test]
    fn the_pause_doubles_and_the_servers_word_comes_first() {
        let until = |after, misses| {
            let hold = hold_after(ErrorKind::Throttled, after, misses, at(0)).unwrap();
            (hold.until.unwrap().unix_millis() - START) / SECOND
        };
        let pauses: Vec<_> = (0..8).map(|misses| until(None, misses)).collect();
        assert_eq!(pauses, [30, 60, 120, 240, 480, 960, 1800, 1800]);
        assert_eq!(until(None, u32::MAX), 1800);
        assert_eq!(until(Some(Duration::from_hours(3)), 0), 10_800);
    }

    #[test]
    fn a_day_is_not_overdrawn() {
        let hour = START / HOUR;
        let wait = |hours: &[(i64, u64)], size| wait_for_day(hours, 100, size, at(1));
        assert_eq!(wait(&[], 100), None);
        // Larger than a day: when there was nothing.
        assert_eq!(wait(&[], 900), None);
        assert_eq!(wait(&[(hour - 25, 100)], 100), None);
        assert_eq!(wait(&[(hour - 24, 60)], 40), None);
        // The hour 24 hours ago is not quite over.
        assert_eq!(wait(&[(hour - 24, 60)], 41), Some(at(HOUR)));
        let hours = [(hour, 30), (hour - 3, 30), (hour - 20, 30)];
        assert_eq!(wait(&hours, 10), None);
        assert_eq!(wait(&hours, 11), Some(at(5 * HOUR)));
        assert_eq!(wait(&hours, 70), Some(at(22 * HOUR)));
        assert_eq!(wait(&hours, 900), Some(at(25 * HOUR)));
        assert_eq!(wait(&[(hour, 0)], 900), None);
    }

    #[test]
    fn how_long_it_takes_is_measured() {
        let mut speed = Speed::default();
        assert_eq!(speed.left(at(0), 100, None), None);
        for minute in 0..=5 {
            speed.add(at(minute * 60_000), 10);
        }
        assert_eq!(speed.left(at(299_999), 60, None), None);
        let left = speed.left(at(300_000), 60, None);
        assert_eq!(left, Some(Duration::from_mins(5)));
        // An hour later the old ones do not count.
        speed.add(at(2 * HOUR), 120);
        let left = speed.left(at(2 * HOUR), 240, None);
        assert_eq!(left, Some(Duration::from_hours(2)));
        // Nothing in the last hour.
        let mut none = Speed::default();
        none.add(at(0), 0);
        assert_eq!(none.left(at(HOUR), 1, None), None);
        // The clock was put back.
        speed.add(at(0), 1);
        assert_eq!(speed.left(at(1), 1, None), None);
        speed.rest();
        assert_eq!(speed.left(at(HOUR), 1, None), None);
    }

    #[test]
    fn days_are_counted_by_what_a_day_takes() {
        let speed = Speed::default();
        let days = |bytes| {
            let left = speed.left(at(0), bytes, Some(450_000_000));
            left.map(|left| left.as_secs() / (24 * 60 * 60))
        };
        assert_eq!(days(46_000_000_000), Some(102));
        assert_eq!(days(400_000_000), None);
        assert_eq!(at_a_day(1, 0), Duration::from_hours(24));
        assert_eq!(at_a_day(u64::MAX, 1), Duration::from_secs(u64::MAX));
    }

    #[test]
    fn quarters_are_said_once() {
        assert_eq!(quarter(0, 24, 100), None);
        assert_eq!(quarter(24, 25, 100), Some(1));
        assert_eq!(quarter(25, 49, 100), None);
        assert_eq!(quarter(10, 80, 100), Some(3));
        assert_eq!(quarter(99, 120, 100), Some(4));
        assert_eq!(quarter(100, 100, 100), None);
        assert_eq!(quarter(0, 0, 0), None);
    }
}
