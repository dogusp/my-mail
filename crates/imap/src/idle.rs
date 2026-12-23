//! Waiting for news: `IDLE`, and `NOTIFY` where the server has it.
//!
//! What a server says while nobody asked is a hint that something changed, not the change itself:
//! without `QRESYNC` it names places in a list that has moved by then. [`Hints`] collects them; the
//! folder is then checked the ordinary way ([`Connection::check_folder`]).

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::pin;
use std::time::Duration;

use tokio::time::{Instant, sleep_until, timeout};

use crate::capability::Feature;
use crate::connection::{Connection, FolderRef, keep_nothing};
use crate::error::ImapError;
use crate::mutf7::MailboxName;
use crate::response::{FolderStatus, Status};
use crate::session::Event;

/// How long more is waited for after the first news: changes come in groups.
const SETTLE: Duration = Duration::from_millis(300);
/// The longest `DONE` may take to be answered; the server has nothing else to do.
const DONE_LIMIT: Duration = Duration::from_secs(20);
/// The most news in one `IDLE`.
const MOST_NEWS: usize = 100_000;
/// The most folders remembered with news.
const MOST_FOLDERS: usize = 10_000;

/// That something changed on the server, as far as it said so by itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts, each checked on its own"
)]
pub struct Hints {
    /// The open folder has new messages.
    pub arrived: bool,
    /// Messages left the open folder.
    pub removed: bool,
    /// Flags changed in the open folder.
    pub flags: bool,
    /// Folders were made, renamed or removed.
    pub folders_changed: bool,
    /// Too much happened to be told: check everything.
    pub everything: bool,
    /// The counts of other folders that changed.
    pub folders: BTreeMap<MailboxName, FolderStatus>,
}

impl Hints {
    /// Whether nothing happened.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    pub(crate) fn note_folder(&mut self, name: MailboxName, status: FolderStatus) {
        if self.folders.len() < MOST_FOLDERS || self.folders.contains_key(&name) {
            self.folders.insert(name, status);
        } else {
            self.everything = true;
        }
    }

    pub(crate) fn forget_open_folder(&mut self) {
        self.arrived = false;
        self.removed = false;
        self.flags = false;
    }
}

/// Why waiting ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum IdleEnd {
    /// Something changed.
    News(Hints),
    /// Nothing happened for the whole period. Wait again.
    Quiet,
    /// The caller stopped it.
    Stopped,
}

/// How long one `IDLE` lasts. Servers may end it after 30 minutes, and some routers forget a silent
/// connection much earlier, without telling anybody.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IdlePeriod(Duration);

impl IdlePeriod {
    const LONGEST: Duration = Duration::from_mins(25);
    const SHORTEST: Duration = Duration::from_mins(5);

    /// The period.
    #[must_use]
    pub fn get(self) -> Duration {
        self.0
    }

    /// The connection was dead when the period ended: something on the way forgot it. Half as long from
    /// now on, down to five minutes.
    #[must_use]
    pub fn shorter(self) -> Self {
        Self((self.0 / 2).max(Self::SHORTEST))
    }
}

impl Default for IdlePeriod {
    /// 25 minutes.
    fn default() -> Self {
        Self(Self::LONGEST)
    }
}

impl Connection {
    /// Waits until something changes in `folder`, `period` is over, or `stop` is ready. Afterwards the
    /// connection can be used for something else.
    ///
    /// # Errors
    ///
    /// [`ImapError::Unsupported`] when the server has no `IDLE`. [`ImapError::Timeout`] when the
    /// connection turned out to be dead at the end ([`IdlePeriod::shorter`]), or the connection's
    /// own errors.
    pub async fn idle(
        &mut self,
        folder: FolderRef<'_>,
        period: IdlePeriod,
        stop: impl Future<Output = ()> + Send,
    ) -> Result<IdleEnd, ImapError> {
        if !self.can(Feature::Idle) {
            return Err(ImapError::Unsupported(Feature::Idle));
        }
        self.at(folder).await?;
        // News that came with another command must not wait for the next.
        if !self.hints.is_empty() {
            return Ok(IdleEnd::News(self.take_hints()));
        }
        let command = self.command("IDLE").interactive().expecting(MOST_NEWS, 0);
        self.begin_interactive(command)?;
        self.write_outgoing().await?;

        let silence = self.timeouts().silence;
        let mut stop = pin!(stop);
        let mut end = Instant::now() + silence;
        let mut accepted = false;
        let mut stopped = false;
        loop {
            let event = tokio::select! {
                biased;
                () = &mut stop, if accepted && !stopped => {
                    stopped = true;
                    break;
                }
                event = self.next_event() => event?,
                () = sleep_until(end) => {
                    if accepted {
                        break;
                    }
                    return Err(ImapError::Timeout);
                }
            };
            match event {
                Event::Question(_) if !accepted => {
                    accepted = true;
                    end = Instant::now()
                        + if self.hints.is_empty() {
                            period.get()
                        } else {
                            SETTLE
                        };
                }
                Event::Data(data) => {
                    let quiet = self.hints.is_empty();
                    self.note(data);
                    if accepted && quiet && !self.hints.is_empty() {
                        end = Instant::now() + SETTLE;
                    }
                }
                Event::Done(line) => {
                    // The server ended it by itself.
                    self.end_interactive();
                    return if line.status == Status::Ok {
                        Ok(self.what_happened(false))
                    } else {
                        Err(ImapError::refused("IDLE", &line))
                    };
                }
                _ => {}
            }
        }
        self.write_line(b"DONE\r\n").await?;
        timeout(DONE_LIMIT.min(silence), async {
            loop {
                match self.next_event().await? {
                    Event::Data(data) => self.note(data),
                    Event::Done(_) => return Ok::<(), ImapError>(()),
                    _ => {}
                }
            }
        })
        .await
        .map_err(|_| ImapError::Timeout)??;
        self.end_interactive();
        Ok(self.what_happened(stopped))
    }

    fn what_happened(&mut self, stopped: bool) -> IdleEnd {
        let hints = self.take_hints();
        if !hints.is_empty() {
            IdleEnd::News(hints)
        } else if stopped {
            IdleEnd::Stopped
        } else {
            IdleEnd::Quiet
        }
    }

    /// Asks the server to tell about every folder, not only the open one. The news then come with
    /// [`Connection::idle`], as [`Hints::folders`]. Returns whether it will; when it stops
    /// telling because too much happened, [`Hints::everything`] says so and this has to be called
    /// again.
    ///
    /// # Errors
    ///
    /// The connection's own errors; a server that refuses is no error.
    pub async fn notify_about_all_folders(&mut self) -> Result<bool, ImapError> {
        if self.notifying {
            return Ok(true);
        }
        if !self.can(Feature::Notify) {
            return Ok(false);
        }
        let command = self.command("NOTIFY").word(
            "SET (selected (MessageNew MessageExpunge FlagChange)) \
             (personal (MessageNew MessageExpunge FlagChange MailboxName))",
        );
        match self.ask(command, &mut keep_nothing).await {
            Ok(_) => {
                self.notifying = true;
                Ok(true)
            }
            Err(ImapError::Refused(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_period_shrinks_to_five_minutes() {
        let mut period = IdlePeriod::default();
        let mut minutes = Vec::new();
        for _ in 0..4 {
            minutes.push(period.get().as_secs());
            period = period.shorter();
        }
        assert_eq!(minutes, [1500, 750, 375, 300]);
    }

    #[test]
    fn a_flood_of_folders_means_everything() {
        let mut hints = Hints::default();
        assert!(hints.is_empty());
        for n in 0..=MOST_FOLDERS {
            let name = MailboxName::new(&format!("f{n}")).unwrap();
            hints.note_folder(name, FolderStatus::default());
        }
        assert_eq!(hints.folders.len(), MOST_FOLDERS);
        assert!(hints.everything);
    }
}
