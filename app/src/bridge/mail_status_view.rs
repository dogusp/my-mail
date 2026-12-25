//! What the status bar says (DESIGN §3.1, "Status bar"), from how every account's sync stands.
//! Plain Rust, tested without Qt.

use std::time::{Duration, Instant};

use my_mail_core::{AccountId, Activity, Event, ProblemKind, Timestamp};

use super::mail_data::MailData;
use super::new_version_view::age;
use super::writing_text as words;

/// How long the same state is not said aloud again.
const QUIET: Duration = Duration::from_secs(10);

const MINUTE: i64 = 60_000;

/// The object's properties.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) state: &'static str,
    pub(crate) text: String,
    pub(crate) folder_text: String,
    /// "3 changes waiting", while they cannot be sent.
    pub(crate) waiting_text: String,
    /// "2 messages waiting to send · 1 needs you"; empty while the outbox is.
    pub(crate) outbox_text: String,
    /// What a key does here now.
    pub(crate) hint: String,
    pub(crate) sign_in_account: String,
    /// "my-mail is 3 months old", once a month until it is looked at.
    pub(crate) age_text: String,
}

/// The status bar.
#[derive(Debug, Default)]
pub(crate) struct StatusView {
    data: MailData,
    /// "Inbox · 214 messages, 7 unread", "Inbox · 7 unread" and "1 of 214", from the list.
    folder_text: [String; 3],
    /// The window has one pane (DESIGN §3.44), and a message is what it shows.
    one_pane: bool,
    opened: bool,
    /// How many changes of the user are not on the server yet.
    waiting: u32,
    /// "Today · 5 meetings, next in 12 min", in place of the folder's counts while the agenda is shown.
    agenda_text: Option<String>,
    /// "5 results for “budget”" and "Esc goes back to Inbox", while a search is shown.
    search_text: Option<(String, String)>,
    /// How many messages wait to go out, and how many of them need the user.
    outbox: (usize, usize),
    /// The outbox is shown in place of the folder.
    outbox_shown: bool,
    /// How old my-mail is, when that is told.
    age: Option<u32>,
    /// A link's address, in place of the folder's counts while it is pointed at.
    link: String,
    /// The state shown last, and which account it was about.
    shown: Option<(&'static str, Option<AccountId>)>,
    /// What was said aloud last, and when.
    said: Option<(String, Instant)>,
}

/// One account's state, the most pressing first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Standing {
    /// Nothing else can be done about while there is no network.
    Offline,
    NeedsSignIn,
    Problem,
    Slow,
    FirstLoad,
    Syncing,
    Synced,
}

impl StatusView {
    pub(crate) fn apply(&mut self, event: &Event) -> bool {
        self.data.apply(event)
    }

    pub(crate) fn set_folder_text(&mut self, text: [String; 3]) {
        self.folder_text = text;
    }

    pub(crate) fn set_room(&mut self, one_pane: bool, opened: bool) {
        self.one_pane = one_pane;
        self.opened = opened;
    }

    /// What the list's folder holds, as short as the window wants it.
    fn folder(&self) -> &str {
        let [whole, brief, position] = &self.folder_text;
        if !self.one_pane {
            whole
        } else if self.opened && !position.is_empty() {
            position
        } else {
            brief
        }
    }

    pub(crate) fn set_waiting(&mut self, changes: u32) {
        self.waiting = changes;
    }

    pub(crate) fn set_agenda_text(&mut self, text: Option<String>) {
        self.agenda_text = text;
    }

    pub(crate) fn set_search_text(&mut self, text: Option<(String, String)>) {
        self.search_text = text;
    }

    pub(crate) fn set_outbox(&mut self, all: usize, needing: usize) {
        self.outbox = (all, needing);
    }

    pub(crate) fn set_outbox_shown(&mut self, shown: bool) {
        self.outbox_shown = shown;
    }

    /// my-mail is so many months old; `None` once the user has seen it.
    pub(crate) fn set_age(&mut self, months: Option<u32>) {
        self.age = months;
    }

    pub(crate) fn set_link(&mut self, link: &str) {
        link.clone_into(&mut self.link);
    }

    fn standing(&self, account: AccountId) -> Option<Standing> {
        if self.data.needs_sign_in(account) {
            return Some(Standing::NeedsSignIn);
        }
        let sync = self.data.sync(account)?;
        Some(match &sync.activity {
            Activity::Offline { .. } => Standing::Offline,
            Activity::NeedsSignIn => Standing::NeedsSignIn,
            Activity::Problem { .. } => Standing::Problem,
            Activity::Slow { .. } => Standing::Slow,
            _ if sync.first_load.is_some() => Standing::FirstLoad,
            Activity::Syncing => Standing::Syncing,
            _ => Standing::Synced,
        })
    }

    /// What the bar shows at `now`, and what it says aloud.
    pub(crate) fn face(&mut self, now: Timestamp, clock: Instant) -> (Face, Option<String>) {
        let worst = self
            .data
            .accounts()
            .iter()
            .filter_map(|account| Some((self.standing(account.id)?, account.id)))
            .min_by_key(|(standing, _)| *standing);
        let age_text = self.age.map(age).unwrap_or_default();
        let Some((standing, account)) = worst else {
            self.shown = None;
            let face = Face {
                age_text,
                ..Face::default()
            };
            return (face, None);
        };
        let (state, text) = self.words(standing, account, now);
        let about = match standing {
            Standing::NeedsSignIn | Standing::Problem => Some(account),
            _ => None,
        };
        let face = Face {
            state,
            text: text.clone(),
            folder_text: if !self.link.is_empty() {
                self.link.clone()
            } else if let Some(text) = &self.agenda_text {
                text.clone()
            } else if let Some((found, _)) = &self.search_text {
                found.clone()
            } else if self.outbox_shown {
                format!("Outbox · {}", words::count(self.outbox.0))
            } else if standing == Standing::FirstLoad {
                String::new()
            } else {
                self.folder().to_owned()
            },
            waiting_text: match standing {
                _ if self.waiting == 0 => String::new(),
                Standing::FirstLoad | Standing::Syncing | Standing::Synced => String::new(),
                _ => format!("{} waiting", changes(self.waiting)),
            },
            outbox_text: words::waiting(self.outbox.0, self.outbox.1),
            hint: match &self.search_text {
                // From an opened result Esc goes back to the others.
                Some((_, hint)) if self.agenda_text.is_none() && !self.opened => hint.clone(),
                _ => String::new(),
            },
            sign_in_account: if standing == Standing::NeedsSignIn {
                account.to_string()
            } else {
                String::new()
            },
            age_text,
        };
        let before = self.shown.replace((state, about));
        let changed = before != Some((state, about));
        // Being up to date is news only after something was wrong or loading.
        let news = match standing {
            Standing::Syncing => false,
            Standing::Synced => {
                before.is_some_and(|(before, _)| !matches!(before, "synced" | "syncing"))
            }
            _ => true,
        };
        if !(changed && news) {
            return (face, None);
        }
        let quiet = self
            .said
            .as_ref()
            .is_some_and(|(said, at)| *said == text && clock.duration_since(*at) < QUIET);
        if quiet {
            return (face, None);
        }
        self.said = Some((text.clone(), clock));
        (face, Some(text))
    }

    fn words(
        &self,
        standing: Standing,
        account: AccountId,
        now: Timestamp,
    ) -> (&'static str, String) {
        let name = self.data.name(account);
        let activity = self.data.sync(account).map(|sync| &sync.activity);
        match standing {
            Standing::Offline => (
                "offline",
                "Offline · changes are kept and sync when you're back".to_owned(),
            ),
            Standing::NeedsSignIn => ("needs-sign-in", self.data.needs_words(account)),
            Standing::Problem => {
                let Some(Activity::Problem { kind, retry_at, .. }) = activity else {
                    return ("problem", String::new());
                };
                (
                    "problem",
                    format!("{}{}", problem(*kind, name), again(*retry_at, now)),
                )
            }
            Standing::Slow => {
                let retry_at = match activity {
                    Some(Activity::Slow { retry_at }) => *retry_at,
                    _ => None,
                };
                let again = if retry_at.is_some() {
                    again(retry_at, now)
                } else {
                    " · trying again".to_owned()
                };
                ("slow", format!("Microsoft is slow to answer{again}"))
            }
            Standing::FirstLoad => ("first-load", "Getting your mail…".to_owned()),
            Standing::Syncing => (
                "syncing",
                match self.waiting {
                    0 => "Syncing…".to_owned(),
                    waiting => format!("Syncing {}…", changes(waiting)),
                },
            ),
            Standing::Synced => {
                // As old as the account that was checked longest ago.
                let oldest = self
                    .data
                    .accounts()
                    .iter()
                    .filter_map(|account| self.data.sync(account.id)?.synced_at)
                    .min();
                ("synced", synced(oldest, now))
            }
        }
    }
}

/// "3 changes".
fn changes(changes: u32) -> String {
    match changes {
        1 => "1 change".to_owned(),
        changes => format!("{changes} changes"),
    }
}

fn problem(kind: ProblemKind, name: &str) -> String {
    match kind {
        ProblemKind::MailboxUnavailable => format!("{name} has no mailbox my-mail can reach"),
        ProblemKind::AccessDenied => {
            format!("{name} doesn't let my-mail read its mail: your organisation decides that")
        }
        ProblemKind::PermissionMissing => {
            format!("{name}: my-mail needs one more permission")
        }
        ProblemKind::ApiDisabled => format!("{name}: the Gmail API is off"),
        ProblemKind::PrivateServer => format!("{name}: the server leads into this network"),
        ProblemKind::NotSecure => format!("{name}: no secure connection to the server"),
        ProblemKind::QuotaExceeded => format!("{name}'s mailbox is full"),
        ProblemKind::KeyringLocked => format!("Unlock your system's keyring to update {name}"),
        ProblemKind::Token => format!("Couldn't use the sign-in of {name}"),
        ProblemKind::Storage => {
            "Couldn't save mail on this computer: the disk may be full".to_owned()
        }
        _ => format!("Couldn't update {name}"),
    }
}

/// " · trying again in 1 min"; nothing when only the user can try again.
fn again(at: Option<Timestamp>, now: Timestamp) -> String {
    let Some(at) = at else {
        return String::new();
    };
    let left = at.unix_millis().saturating_sub(now.unix_millis());
    let minutes = (left.saturating_add(MINUTE - 1) / MINUTE).max(1);
    if minutes < 60 {
        format!(" · trying again in {minutes} min")
    } else {
        format!(" · trying again in {} h", minutes.div_euclid(60))
    }
}

/// "Synced just now", "Synced 5 min ago", "Synced 3 h ago", "Synced 2 days ago".
fn synced(at: Option<Timestamp>, now: Timestamp) -> String {
    let Some(at) = at else {
        return "Synced".to_owned();
    };
    let minutes = now.unix_millis().saturating_sub(at.unix_millis()) / MINUTE;
    match (minutes, minutes / 60, minutes / (24 * 60)) {
        (..1, _, _) => "Synced just now".to_owned(),
        (minutes, 0, _) => format!("Synced {minutes} min ago"),
        (_, hours, 0) => format!("Synced {hours} h ago"),
        (_, _, 1) => "Synced yesterday".to_owned(),
        (_, _, days) => format!("Synced {days} days ago"),
    }
}

#[cfg(test)]
mod tests {
    use my_mail_core::{AccountKind, AccountSummary, FirstLoad, SyncStatus};

    use super::super::mail_data::tests::{account, activity, sync};
    use super::super::when::tests::NOW;
    use super::*;

    fn at(back: i64) -> Timestamp {
        Timestamp::from_unix_millis(NOW - back)
    }

    fn two() -> (StatusView, AccountSummary, AccountSummary) {
        let work = account(AccountKind::WorkOrSchool, "alex.morgan@example.com");
        let home = account(AccountKind::Personal, "alex@example.org");
        let mut view = StatusView::default();
        view.apply(&Event::Accounts(vec![work.clone(), home.clone()]));
        view.set_folder_text(
            [
                "Inbox · 214 messages, 7 unread",
                "Inbox · 7 unread",
                "1 of 214",
            ]
            .map(str::to_owned),
        );
        (view, work, home)
    }

    fn face(view: &mut StatusView) -> Face {
        view.face(at(0), Instant::now()).0
    }

    #[test]
    fn what_waits_to_go_out_is_said() {
        let (mut view, work, _) = two();
        view.apply(&sync(&work, activity(Activity::UpToDate)));
        assert_eq!(face(&mut view).outbox_text, "");
        view.set_outbox(4, 2);
        let shown = face(&mut view);
        assert_eq!(shown.outbox_text, "2 messages waiting to send · 2 need you");
        assert!(shown.folder_text.starts_with("Inbox"));
        view.set_outbox_shown(true);
        assert_eq!(face(&mut view).folder_text, "Outbox · 4 messages");
    }

    #[test]
    fn nothing_is_said_before_the_core_has_answered() {
        let (mut view, _, _) = two();
        assert_eq!(face(&mut view), Face::default());
    }

    #[test]
    fn every_state_has_its_words() {
        let (mut view, work, _) = two();
        for (status, state, text) in [
            (
                SyncStatus {
                    synced_at: Some(at(5 * MINUTE)),
                    ..SyncStatus::default()
                },
                "synced",
                "Synced 5 min ago",
            ),
            (activity(Activity::Syncing), "syncing", "Syncing…"),
            (
                activity(Activity::Offline { retry_at: None }),
                "offline",
                "Offline · changes are kept and sync when you're back",
            ),
            (
                activity(Activity::Slow {
                    retry_at: Some(at(-MINUTE)),
                }),
                "slow",
                "Microsoft is slow to answer · trying again in 1 min",
            ),
            (
                activity(Activity::Slow { retry_at: None }),
                "slow",
                "Microsoft is slow to answer · trying again",
            ),
            (
                activity(Activity::NeedsSignIn),
                "needs-sign-in",
                "Work needs you to sign in again",
            ),
            (
                SyncStatus {
                    activity: Activity::Syncing,
                    first_load: Some(FirstLoad::default()),
                    ..SyncStatus::default()
                },
                "first-load",
                "Getting your mail…",
            ),
        ] {
            view.apply(&sync(&work, status));
            let face = face(&mut view);
            assert_eq!((face.state, face.text.as_str()), (state, text));
            assert_eq!(
                face.sign_in_account.is_empty(),
                state != "needs-sign-in",
                "{state}"
            );
            assert_eq!(face.folder_text.is_empty(), state == "first-load");
        }
    }

    #[test]
    fn one_pane_has_short_words() {
        let (mut view, work, _) = two();
        view.apply(&sync(&work, activity(Activity::UpToDate)));
        let mut said = |one_pane, opened| {
            view.set_room(one_pane, opened);
            face(&mut view).folder_text
        };
        assert_eq!(said(true, false), "Inbox · 7 unread");
        assert_eq!(said(true, true), "1 of 214");
        // A hidden reading pane in a wide window changes nothing.
        assert_eq!(said(false, true), "Inbox · 214 messages, 7 unread");
        // A message from outside the list has no place in it.
        view.set_folder_text(["Inbox · 1 message", "Inbox · 1 message", ""].map(str::to_owned));
        view.set_room(true, true);
        assert_eq!(face(&mut view).folder_text, "Inbox · 1 message");
        view.set_link("https://example.com/plan");
        assert_eq!(face(&mut view).folder_text, "https://example.com/plan");
    }

    #[test]
    fn a_link_pointed_at_takes_the_folder_s_place() {
        let (mut view, work, _) = two();
        view.apply(&sync(&work, activity(Activity::UpToDate)));
        view.set_link("https://example.com/plan");
        assert_eq!(face(&mut view).folder_text, "https://example.com/plan");
        view.set_link("");
        assert_eq!(
            face(&mut view).folder_text,
            "Inbox · 214 messages, 7 unread"
        );
    }

    #[test]
    fn the_agenda_says_what_today_holds() {
        let (mut view, work, _) = two();
        view.apply(&sync(&work, activity(Activity::UpToDate)));
        view.set_agenda_text(Some("Today · 5 meetings".to_owned()));
        assert_eq!(face(&mut view).folder_text, "Today · 5 meetings");
        view.set_link("https://example.com/plan");
        assert_eq!(face(&mut view).folder_text, "https://example.com/plan");
        view.set_link("");
        view.set_agenda_text(None);
        assert_eq!(
            face(&mut view).folder_text,
            "Inbox · 214 messages, 7 unread"
        );
    }

    #[test]
    fn a_search_says_what_it_found_and_how_to_leave_it() {
        let (mut view, work, _) = two();
        view.apply(&sync(&work, activity(Activity::UpToDate)));
        let found = ("5 results for “budget”", "Esc goes back to Inbox");
        view.set_search_text(Some((found.0.to_owned(), found.1.to_owned())));
        let shown = face(&mut view);
        assert_eq!((shown.folder_text.as_str(), shown.hint.as_str()), found);
        view.set_room(false, true);
        let shown = face(&mut view);
        assert_eq!(
            (shown.folder_text.as_str(), shown.hint.as_str()),
            (found.0, "")
        );
        view.set_room(false, false);
        // The agenda, opened over it, speaks for itself.
        view.set_agenda_text(Some("Today · 5 meetings".to_owned()));
        let shown = face(&mut view);
        assert_eq!(
            (shown.folder_text.as_str(), shown.hint.as_str()),
            ("Today · 5 meetings", "")
        );
        view.set_agenda_text(None);
        view.set_search_text(None);
        let shown = face(&mut view);
        assert_eq!(shown.folder_text, "Inbox · 214 messages, 7 unread");
        assert_eq!(shown.hint, "");
    }

    #[test]
    fn every_problem_is_told_in_plain_words() {
        let (mut view, work, _) = two();
        for (kind, words) in [
            (ProblemKind::MailboxUnavailable, "no mailbox"),
            (ProblemKind::AccessDenied, "organisation"),
            (
                ProblemKind::PermissionMissing,
                "Work: my-mail needs one more permission",
            ),
            (ProblemKind::ApiDisabled, "Work: the Gmail API is off"),
            (
                ProblemKind::PrivateServer,
                "Work: the server leads into this network",
            ),
            (
                ProblemKind::NotSecure,
                "Work: no secure connection to the server",
            ),
            (ProblemKind::QuotaExceeded, "full"),
            (ProblemKind::KeyringLocked, "keyring"),
            (ProblemKind::Token, "sign-in"),
            (ProblemKind::Storage, "disk"),
            (ProblemKind::Unexpected, "Couldn't update Work"),
        ] {
            view.apply(&sync(
                &work,
                activity(Activity::Problem {
                    kind,
                    details: "ErrorInternalServerError".to_owned(),
                    retry_at: Some(at(-90 * MINUTE)),
                }),
            ));
            let face = face(&mut view);
            assert_eq!(face.state, "problem");
            assert!(face.text.contains(words), "{}", face.text);
            assert!(face.text.ends_with("trying again in 1 h"));
            assert!(!face.text.contains("ErrorInternal"));
        }
    }

    #[test]
    fn the_account_that_needs_most_is_the_one_told_of() {
        let (mut view, work, home) = two();
        view.apply(&sync(&work, activity(Activity::Syncing)));
        view.apply(&sync(&home, activity(Activity::NeedsSignIn)));
        let shown = face(&mut view);
        assert_eq!(shown.text, "Personal needs you to sign in again");
        assert_eq!(shown.sign_in_account, home.id.to_string());
        view.apply(&sync(&work, activity(Activity::Offline { retry_at: None })));
        assert_eq!(face(&mut view).state, "offline");
        // It leaves: the other's state is what counts.
        view.apply(&Event::Accounts(vec![home.clone()]));
        assert_eq!(face(&mut view).state, "needs-sign-in");
    }

    #[test]
    fn what_waits_is_counted() {
        let (mut view, work, _) = two();
        view.set_waiting(3);
        view.apply(&sync(&work, activity(Activity::Syncing)));
        let shown = face(&mut view);
        assert_eq!(
            (shown.text.as_str(), shown.waiting_text.as_str()),
            ("Syncing 3 changes…", "")
        );
        view.apply(&sync(&work, activity(Activity::Offline { retry_at: None })));
        let shown = face(&mut view);
        assert_eq!(shown.waiting_text, "3 changes waiting");
        assert_eq!(
            shown.text,
            "Offline · changes are kept and sync when you're back"
        );
        view.set_waiting(1);
        assert_eq!(face(&mut view).waiting_text, "1 change waiting");
        view.set_waiting(0);
        assert_eq!(face(&mut view).waiting_text, "");
        view.apply(&sync(&work, activity(Activity::Syncing)));
        assert_eq!(face(&mut view).text, "Syncing…");
    }

    #[test]
    fn the_time_since_the_last_check_is_the_oldest_accounts() {
        let (mut view, work, home) = two();
        for (account, back) in [(&work, 0), (&home, 125 * MINUTE)] {
            view.apply(&sync(
                account,
                SyncStatus {
                    synced_at: Some(at(back)),
                    ..SyncStatus::default()
                },
            ));
        }
        assert_eq!(face(&mut view).text, "Synced 2 h ago");
        assert_eq!(synced(None, at(0)), "Synced");
        assert_eq!(synced(Some(at(59_999)), at(0)), "Synced just now");
        assert_eq!(synced(Some(at(-MINUTE)), at(0)), "Synced just now");
        assert_eq!(
            synced(Some(at(25 * 60 * MINUTE)), at(0)),
            "Synced yesterday"
        );
        assert_eq!(
            synced(Some(at(49 * 60 * MINUTE)), at(0)),
            "Synced 2 days ago"
        );
    }

    #[test]
    fn a_state_is_said_when_it_comes_and_not_twice_in_ten_seconds() {
        let (mut view, work, _) = two();
        let start = Instant::now();
        let say = |view: &mut StatusView, activity_now, seconds| {
            view.apply(&sync(&work, activity(activity_now)));
            view.face(at(0), start + Duration::from_secs(seconds)).1
        };
        assert_eq!(say(&mut view, Activity::UpToDate, 0), None, "no news");
        assert_eq!(say(&mut view, Activity::Syncing, 1), None);
        assert_eq!(say(&mut view, Activity::UpToDate, 2), None);
        let offline = || Activity::Offline { retry_at: None };
        assert!(say(&mut view, offline(), 3).is_some());
        assert_eq!(say(&mut view, offline(), 4), None, "nothing changed");
        assert_eq!(say(&mut view, Activity::UpToDate, 5), Some("Synced".into()));
        assert_eq!(
            say(&mut view, offline(), 7),
            Some("Offline · changes are kept and sync when you're back".into())
        );
        assert!(say(&mut view, Activity::UpToDate, 8).is_some());
        assert_eq!(
            say(&mut view, Activity::NeedsSignIn, 9),
            Some("Work needs you to sign in again".into())
        );
        assert_eq!(say(&mut view, Activity::Syncing, 10), None);
        assert_eq!(say(&mut view, Activity::NeedsSignIn, 11), None, "too soon");
        assert_eq!(say(&mut view, Activity::Syncing, 25), None);
        assert!(say(&mut view, Activity::NeedsSignIn, 26).is_some());
    }
}
