//! The agenda's decisions, with the time moved by hand.

use super::*;
use crate::config::Backoff;

const SECOND: Duration = Duration::from_secs(1);

/// An agenda and its clock.
struct Table {
    agenda: Agenda,
    now: Now,
}

fn id(n: i64) -> FolderId {
    FolderId::from_raw(n).unwrap()
}

fn listed(n: i64, role: FolderRole, whole: bool) -> Listed {
    Listed {
        id: id(n),
        server: graph::FolderId::from_stored(&format!("f{n}")).unwrap(),
        role,
        unread: 0,
        total: 10,
        stored: Stored {
            whole,
            started: whole,
            messages: 0,
        },
    }
}

fn job(n: i64) -> Job {
    Job::Messages {
        folder: id(n),
        server: graph::FolderId::from_stored(&format!("f{n}")).unwrap(),
    }
}

fn details() -> String {
    "details".to_owned()
}

impl Table {
    fn new() -> Self {
        Self {
            agenda: Agenda::new(SyncConfig::default(), None),
            now: Now {
                at: Instant::now(),
                wall: Timestamp::from_unix_millis(1_000_000),
            },
        }
    }

    /// Inbox (1), Sent Items (2) and two folders of the user's (3, 4), all stored and just
    /// checked.
    fn settled() -> Self {
        let mut table = Self::new();
        table.list(true);
        while let Turn::Do(job) = table.turn() {
            table.done(&job, page(false));
        }
        table
    }

    fn list(&mut self, whole: bool) {
        assert_eq!(self.turn(), Turn::Do(Job::Folders));
        self.done(
            &Job::Folders,
            Outcome::Folders(vec![
                listed(1, FolderRole::Inbox, whole),
                listed(2, FolderRole::SentItems, whole),
                listed(3, FolderRole::Regular, whole),
                listed(4, FolderRole::Regular, whole),
            ]),
        );
        // Nothing is left from an earlier run. The stored Inbox is looked at even before that.
        if whole {
            assert_eq!(self.turn(), Turn::Do(job(1)));
        } else {
            assert_eq!(self.turn(), Turn::Do(Job::Changes));
        }
        self.done(&Job::Changes, Outcome::NothingToSend(None));
    }

    fn turn(&mut self) -> Turn {
        self.agenda.next(self.now)
    }

    fn pass(&mut self, time: Duration) {
        self.now = self.now.after(time);
    }

    fn done(&mut self, job: &Job, outcome: Outcome) {
        self.agenda.started(job.clone(), self.now);
        let outcome = match (job, outcome) {
            (_, outcome @ Outcome::Failed(_)) => outcome,
            (Job::Addresses, _) => Outcome::Addresses,
            (Job::Categories, _) => Outcome::Categories,
            (Job::Changes, Outcome::Page { .. }) => Outcome::NothingToSend(None),
            (_, outcome) => outcome,
        };
        self.agenda.finished(job, outcome, self.now);
    }

    fn fails(&mut self, job: &Job, fault: Fault) {
        self.done(job, Outcome::Failed(fault));
    }

    fn activity(&self) -> Activity {
        self.agenda.status(self.now).activity
    }

    /// How long until the next job.
    fn wait(&mut self) -> Option<Duration> {
        match self.turn() {
            Turn::Wait(until) => until.map(|until| until - self.now.at),
            Turn::Do(job) => panic!("{job:?} is due"),
        }
    }

    /// The folder list as it was.
    fn same_folders(&self) -> Vec<Listed> {
        let listed = |item: &Item| Listed {
            id: item.id,
            server: item.server.clone(),
            role: item.role,
            unread: item.unread,
            total: item.total,
            stored: item.stored,
        };
        self.agenda.items.iter().map(listed).collect()
    }

    /// Everything done from now on until nothing is due, in order. That there is nothing to send is
    /// left out: it has tests of its own.
    fn order(&mut self) -> Vec<Job> {
        let mut order = Vec::new();
        while let Turn::Do(job) = self.turn() {
            let outcome = if job == Job::Folders {
                Outcome::Folders(self.same_folders())
            } else {
                page(false)
            };
            self.done(&job, outcome);
            if job != Job::Changes {
                order.push(job);
            }
        }
        order
    }
}

fn page(more: bool) -> Outcome {
    Outcome::Page { added: 1, more }
}

#[test]
fn the_first_sync_reads_the_inbox_then_the_opened_folder_then_the_rest() {
    let mut table = Table::new();
    table.list(false);
    assert_eq!(table.turn(), Turn::Do(job(1)));
    table.done(&job(1), page(true));
    table.agenda.open(Some(ListScope::Folder(id(3))), table.now);
    // The newest mail is in; now the opened folder, to its end.
    for more in [true, true, false] {
        assert_eq!(table.turn(), Turn::Do(job(3)));
        table.done(&job(3), page(more));
    }
    assert_eq!(
        table.order(),
        [job(1), Job::Addresses, Job::Categories, job(2), job(4)]
    );
    assert_eq!(table.activity(), Activity::UpToDate);
}

#[test]
fn a_check_of_a_stored_folder_comes_before_a_long_first_pass() {
    let mut table = Table::new();
    table.list(false);
    table.done(&job(1), page(false));
    table.done(&job(2), page(true));
    table.pass(31 * SECOND);
    assert_eq!(table.turn(), Turn::Do(job(1)), "the Inbox is due again");
    table.done(&job(1), page(false));
    table.done(&Job::Addresses, page(false));
    table.done(&Job::Categories, page(false));
    assert_eq!(table.turn(), Turn::Do(job(2)));
}

#[test]
fn the_intervals_are_kept() {
    let mut table = Table::settled();
    assert_eq!(table.wait(), Some(30 * SECOND));
    table.pass(30 * SECOND);
    assert_eq!(table.order(), [job(1)]);
    table.pass(30 * SECOND);
    assert_eq!(table.order(), [Job::Folders, job(1)]);
    // An open folder is checked as often as the Inbox, and no longer once it is closed.
    table.agenda.open(Some(ListScope::Folder(id(4))), table.now);
    assert_eq!(table.order(), [job(4)]);
    table.pass(30 * SECOND);
    assert_eq!(table.order(), [job(4), job(1)]);
    table.agenda.open(None, table.now);
    table.pass(30 * SECOND);
    assert_eq!(table.order(), [Job::Folders, job(1)]);
    table.pass(Duration::from_mins(13));
    assert_eq!(table.order(), [Job::Folders, job(1), job(2), job(3)]);
    table.pass(Duration::from_hours(24));
    assert!(table.order().contains(&Job::Addresses));
}

#[test]
fn opening_a_list_checks_its_folders_unless_they_just_were() {
    let mut table = Table::settled();
    let inbox = Some(ListScope::Folder(id(1)));
    table.pass(4 * SECOND);
    table.agenda.open(inbox, table.now);
    assert_eq!(table.order(), []);
    table.pass(SECOND);
    table.agenda.open(inbox, table.now);
    assert_eq!(table.order(), [job(1)]);
    table.pass(20 * SECOND);
    table.agenda.open(Some(ListScope::AllInboxes), table.now);
    assert_eq!(table.order(), [job(1)]);
    // There is no Drafts folder here, and Flagged is not a folder.
    table.pass(20 * SECOND);
    for scope in [ListScope::Drafts, ListScope::Flagged] {
        table.agenda.open(Some(scope), table.now);
        assert_eq!(table.order(), []);
    }
}

#[test]
fn a_folder_whose_counts_moved_is_checked_soon() {
    let mut table = Table::settled();
    let mut folders = vec![
        listed(1, FolderRole::Inbox, true),
        listed(3, FolderRole::Regular, true),
        listed(5, FolderRole::Regular, false),
    ];
    folders[1].unread = 1;
    table.done(&Job::Folders, Outcome::Folders(folders));
    // Folder 5 is new; 2 and 4 are gone. What just happened comes before what was never read.
    assert_eq!(table.order(), [job(3), job(5)]);
    table.pass(Duration::from_mins(16));
    assert_eq!(table.order(), [Job::Folders, job(1), job(3), job(5)]);
}

#[test]
fn a_refresh_checks_everything_and_says_so() {
    let mut table = Table::settled();
    let before = table.agenda.status(table.now).synced_at;
    table.pass(SECOND);
    table.agenda.refresh();
    assert_eq!(table.turn(), Turn::Do(Job::Folders));
    assert_eq!(table.activity(), Activity::Syncing);
    assert_eq!(
        table.order(),
        [
            Job::Folders,
            job(1),
            Job::Categories,
            job(2),
            job(3),
            job(4)
        ]
    );
    assert_eq!(table.activity(), Activity::UpToDate);
    assert_eq!(
        table.agenda.status(table.now).synced_at,
        Some(table.now.wall)
    );
    assert_ne!(before, Some(table.now.wall));
}

#[test]
fn waking_without_work_does_not_make_the_account_fresher() {
    let mut table = Table::settled();
    let synced_at = table.agenda.status(table.now).synced_at;
    assert_eq!(synced_at, Some(table.now.wall));
    table.pass(5 * SECOND);
    table.turn();
    assert_eq!(table.agenda.status(table.now).synced_at, synced_at);
}

#[test]
fn a_regular_check_shows_only_when_it_has_much_to_read() {
    let mut table = Table::settled();
    table.pass(30 * SECOND);
    table.agenda.started(job(1), table.now);
    assert_eq!(table.activity(), Activity::UpToDate);
    table.done(&job(1), page(true));
    assert_eq!(table.activity(), Activity::Syncing);
    table.done(&job(1), page(false));
    assert_eq!(table.activity(), Activity::UpToDate);
}

#[test]
fn a_throttled_account_waits_exactly_as_asked() {
    let mut table = Table::settled();
    table.pass(30 * SECOND);
    let wait = Some(600 * SECOND);
    table.fails(&job(1), Fault::Busy { wait });
    assert_eq!(table.wait(), wait);
    table.agenda.refresh();
    table.agenda.network(Connectivity::Online, table.now);
    table.agenda.open(Some(ListScope::Folder(id(3))), table.now);
    assert_eq!(table.wait(), wait, "nothing shortens it");
    // A shorter pause does not either.
    table.fails(&job(3), Fault::Busy { wait: Some(SECOND) });
    assert_eq!(table.wait(), wait);
    // The status says so after two minutes.
    let slow_at = table.agenda.slow_at(table.now.at).unwrap();
    assert_eq!(slow_at - table.now.at, 120 * SECOND);
    let resume = table.now.after(600 * SECOND).wall;
    table.pass(119 * SECOND);
    assert!(!matches!(table.activity(), Activity::Slow { .. }));
    table.pass(SECOND);
    assert_eq!(
        table.activity(),
        Activity::Slow {
            retry_at: Some(resume)
        }
    );
    assert_eq!(table.agenda.slow_at(table.now.at), None);
    table.pass(480 * SECOND);
    assert_eq!(table.turn(), Turn::Do(Job::Folders));
    assert_eq!(table.activity(), Activity::Slow { retry_at: None });
    table.order();
    assert_eq!(table.activity(), Activity::UpToDate);
}

#[test]
fn throttling_without_a_time_backs_off() {
    let mut table = Table::settled();
    table.fails(&job(1), Fault::Busy { wait: None });
    let first = table.wait().unwrap();
    assert!((15 * SECOND..=30 * SECOND).contains(&first), "{first:?}");
    table.pass(first);
    table.fails(&job(1), Fault::Busy { wait: None });
    let second = table.wait().unwrap();
    assert!((30 * SECOND..=60 * SECOND).contains(&second), "{second:?}");
}

#[test]
fn a_long_request_counts_as_slow_while_it_runs() {
    let mut table = Table::settled();
    table.agenda.started(job(1), table.now);
    table.pass(120 * SECOND);
    assert_eq!(table.activity(), Activity::Slow { retry_at: None });
    table.agenda.finished(&job(1), page(false), table.now);
    assert_eq!(table.activity(), Activity::UpToDate);
}

#[test]
fn a_failing_folder_waits_alone_and_a_failing_server_holds_the_account() {
    let failing = || Fault::Failing { details: details() };
    let mut table = Table::settled();
    table.agenda.refresh();
    table.fails(&job(1), failing());
    assert_eq!(
        table.order(),
        [Job::Folders, Job::Categories, job(2), job(3), job(4)],
        "the others go on"
    );
    assert_eq!(table.activity(), Activity::UpToDate, "it may be passing");
    for _ in 0..2 {
        table.pass(Duration::from_mins(15));
        table.fails(&job(1), failing());
        table.order();
    }
    assert!(matches!(
        table.activity(),
        Activity::Problem {
            kind: ProblemKind::Unexpected,
            retry_at: Some(_),
            ..
        }
    ));

    let mut table = Table::settled();
    table.agenda.refresh();
    for n in 1..=2 {
        table.fails(&job(n), failing());
        assert!(matches!(table.turn(), Turn::Do(_)));
    }
    table.fails(&job(3), failing());
    assert!(table.wait().unwrap() >= 15 * SECOND, "three in a row");
}

#[test]
fn what_is_wrong_with_the_account_holds_everything_until_it_is_tried_again() {
    let mut table = Table::settled();
    let synced_at = table.agenda.status(table.now).synced_at;
    table.pass(30 * SECOND);
    table.fails(
        &job(1),
        Fault::Account {
            kind: ProblemKind::Storage,
            details: details(),
            retries: true,
        },
    );
    let wait = table.wait().unwrap();
    let status = table.agenda.status(table.now);
    assert_eq!(status.synced_at, synced_at);
    assert_eq!(
        status.activity,
        Activity::Problem {
            kind: ProblemKind::Storage,
            details: details(),
            retry_at: Some(table.now.after(wait).wall),
        }
    );
    table.pass(wait);
    assert_eq!(table.turn(), Turn::Do(job(1)));
    table.done(&job(1), page(false));
    assert_eq!(table.activity(), Activity::Syncing, "the rest is looked at");
    table.order();
    assert_eq!(table.activity(), Activity::UpToDate);

    // Without a retry only the user starts it again.
    table.fails(
        &job(1),
        Fault::Account {
            kind: ProblemKind::KeyringLocked,
            details: details(),
            retries: false,
        },
    );
    table.pass(Duration::from_hours(48));
    assert_eq!(table.wait(), None);
    table.agenda.refresh();
    assert_eq!(table.turn(), Turn::Do(Job::Folders));
}

#[test]
fn a_problem_of_a_folder_is_told_only_while_it_is_watched() {
    let mut table = Table::settled();
    let fault = Fault::Job {
        kind: ProblemKind::AccessDenied,
        details: details(),
    };
    table.fails(&job(3), fault.clone());
    assert_eq!(table.activity(), Activity::UpToDate);
    table.agenda.open(Some(ListScope::Folder(id(3))), table.now);
    assert!(matches!(table.activity(), Activity::Problem { .. }));
    let synced_at = table.agenda.status(table.now).synced_at;
    table.pass(SECOND);
    table.done(&job(1), page(false));
    table.turn();
    assert_eq!(
        table.agenda.status(table.now).synced_at,
        synced_at,
        "not up to date while what the user looks at fails"
    );
    // A folder list that fails is told, and the folders known go on.
    let mut table = Table::settled();
    table.pass(60 * SECOND);
    table.fails(&Job::Folders, fault);
    assert_eq!(table.turn(), Turn::Do(job(1)));
    assert!(matches!(table.activity(), Activity::Problem { .. }));
}

#[test]
fn a_first_load_ends_although_one_folder_cannot_be_read() {
    let mut table = Table::new();
    table.list(false);
    table.done(&job(1), page(true));
    let load = table.agenda.status(table.now).first_load.unwrap();
    assert_eq!(
        load,
        FirstLoad {
            folders_done: 0,
            folders: 4,
            messages_done: 1,
            messages: 40
        }
    );
    table.fails(
        &job(4),
        Fault::Job {
            kind: ProblemKind::AccessDenied,
            details: details(),
        },
    );
    table.order();
    assert_eq!(table.agenda.status(table.now).first_load, None);
}

#[test]
fn a_mailbox_without_folders_is_loaded_at_once() {
    let mut table = Table::new();
    table.done(&Job::Folders, Outcome::Folders(Vec::new()));
    table.order();
    let status = table.agenda.status(table.now);
    assert_eq!(
        (status.activity, status.first_load),
        (Activity::UpToDate, None)
    );
}

#[test]
fn an_earlier_run_is_gone_on_with() {
    let mut table = Table::new();
    table.agenda = Agenda::new(SyncConfig::default(), Some(table.now.wall));
    table.agenda.restore(vec![
        listed(1, FolderRole::Inbox, true),
        listed(2, FolderRole::SentItems, false),
    ]);
    let status = table.agenda.status(table.now);
    assert_eq!(status.synced_at, Some(table.now.wall));
    assert_eq!(status.first_load.unwrap().folders_done, 1);
    // The folders known are read even if the folder list cannot be.
    table.fails(&Job::Folders, Fault::Failing { details: details() });
    assert_eq!(table.turn(), Turn::Do(job(1)));

    let mut table = Table::new();
    table
        .agenda
        .restore(vec![listed(1, FolderRole::Inbox, true)]);
    assert_eq!(table.agenda.status(table.now).first_load, None);
}

#[test]
fn offline_waits_for_the_portal_or_tries_by_itself() {
    let mut table = Table::settled();
    table.pass(30 * SECOND);
    table.fails(&job(1), Fault::Offline);
    let wait = table.wait().unwrap();
    assert!(wait <= 5 * SECOND, "{wait:?}");
    assert!(matches!(
        table.activity(),
        Activity::Offline { retry_at: Some(_) }
    ));
    // The portal knows: it will say when.
    table.agenda.network(Connectivity::Offline, table.now);
    assert_eq!(table.wait(), None);
    table.fails(&job(1), Fault::Offline);
    assert_eq!(table.wait(), None);
    assert_eq!(table.activity(), Activity::Offline { retry_at: None });
    table.agenda.network(Connectivity::Online, table.now);
    assert_eq!(table.order(), [Job::Folders, job(1)]);

    // Back online does not hide another problem.
    table.fails(
        &job(1),
        Fault::Account {
            kind: ProblemKind::Storage,
            details: details(),
            retries: true,
        },
    );
    table.agenda.network(Connectivity::Unknown, table.now);
    table.agenda.network(Connectivity::Online, table.now);
    assert!(matches!(table.activity(), Activity::Problem { .. }));
}

#[test]
fn a_new_sign_in_is_the_only_way_out_of_a_refused_one() {
    let mut table = Table::settled();
    table.fails(&job(1), Fault::SignInAgain);
    table.agenda.refresh();
    table.agenda.network(Connectivity::Offline, table.now);
    table.agenda.network(Connectivity::Online, table.now);
    table.pass(Duration::from_hours(48));
    assert_eq!(table.wait(), None);
    assert_eq!(table.activity(), Activity::NeedsSignIn);
}

#[test]
fn starting_over_is_immediate_once_and_then_slower() {
    let mut table = Table::settled();
    table.done(&job(3), Outcome::Restarted);
    assert_eq!(table.turn(), Turn::Do(job(3)));
    table.done(&job(3), Outcome::Restarted);
    let first = table.wait().unwrap();
    assert!(first >= 15 * SECOND, "{first:?}");
    table.pass(first);
    table.done(&job(3), page(true));
    table.done(&job(3), Outcome::Restarted);
    assert!(!matches!(table.turn(), Turn::Do(job) if job == self::job(3)));
    // A whole round ends the suspicion.
    table.done(&job(3), page(false));
    table.done(&job(3), Outcome::Restarted);
    assert!(table.order().contains(&job(3)));
}

#[test]
fn a_job_given_up_stays_due() {
    let mut table = Table::settled();
    for job in [job(2), Job::Folders, Job::Addresses] {
        table.agenda.started(job.clone(), table.now);
        table.agenda.abandoned();
        assert_eq!(table.turn(), Turn::Do(job.clone()));
        if job == Job::Folders {
            table.order();
        } else {
            table.done(&job, page(false));
        }
    }
    table.agenda.abandoned();
}

#[test]
fn a_folder_that_vanished_waits_for_the_list() {
    let mut table = Table::settled();
    table.fails(&job(3), Fault::FolderGone);
    assert_eq!(table.turn(), Turn::Do(Job::Folders));
    table.done(
        &Job::Folders,
        Outcome::Folders(vec![listed(1, FolderRole::Inbox, true)]),
    );
    // An answer for a folder no longer there changes nothing.
    table.done(&job(3), page(true));
    table.done(&job(3), Outcome::Restarted);
    table.fails(&job(3), Fault::FolderGone);
    assert_eq!(table.activity(), Activity::UpToDate);
}

#[test]
fn a_backoff_never_waits_longer_than_its_limit() {
    let mut table = Table::settled();
    table.agenda.config.offline_backoff = Backoff {
        first: SECOND,
        longest: 4 * SECOND,
    };
    for _ in 0..40 {
        table.fails(&job(1), Fault::Offline);
        assert!(table.wait().unwrap() <= 4 * SECOND);
    }
}

/// What happened while the engine was stopped, offline or shut out is not known: "up to date" is
/// said once it looked, not before.
#[test]
fn up_to_date_is_not_said_before_the_first_look() {
    let table = Table::settled();
    let stored = table.same_folders();
    let before = table.agenda.status(table.now).synced_at;
    let clock = table.now.after(SECOND * 3600);
    let mut table = Table {
        agenda: Agenda::new(SyncConfig::default(), before),
        now: clock,
    };
    table.agenda.restore(stored);
    let status = table.agenda.status(table.now);
    assert_eq!(
        (status.activity, status.synced_at),
        (Activity::Syncing, before)
    );
    assert_eq!(status.first_load, None);
    table.order();
    let status = table.agenda.status(table.now);
    assert_eq!(status.activity, Activity::UpToDate);
    assert_eq!(status.synced_at, Some(table.now.wall));

    table.agenda.network(Connectivity::Offline, table.now);
    assert!(matches!(table.activity(), Activity::Offline { .. }));
    table.agenda.network(Connectivity::Online, table.now);
    assert_eq!(table.activity(), Activity::Syncing);
    table.order();
    assert_eq!(table.activity(), Activity::UpToDate);

    // A regular check that finds nothing much does not show.
    table.pass(SECOND * 60);
    let Turn::Do(job) = table.turn() else {
        panic!("the folder list is due");
    };
    table.agenda.started(job, table.now);
    assert_eq!(table.activity(), Activity::UpToDate);
}

/// Mail filed into a folder that is loaded shows without waiting for the first load of the others.
#[test]
fn a_folder_whose_counts_moved_comes_before_the_folders_never_read() {
    let mut table = Table::settled();
    let mut folders = table.same_folders();
    folders[2].total += 1;
    let mut big = listed(5, FolderRole::Regular, false);
    big.total = 100_000;
    folders.insert(0, big);
    table.pass(60 * SECOND);
    assert_eq!(table.turn(), Turn::Do(Job::Folders));
    table.done(&Job::Folders, Outcome::Folders(folders));
    table.done(&job(1), page(false));
    assert_eq!(table.turn(), Turn::Do(job(3)));
    table.done(&job(3), page(false));
    assert_eq!(table.turn(), Turn::Do(job(5)));
    table.done(&job(5), page(true));
    // The others that are loaded wait for their own time, also after a refresh.
    table.agenda.refresh();
    table.done(&Job::Folders, Outcome::Folders(table.same_folders()));
    table.done(&job(1), page(false));
    table.done(&Job::Changes, page(false));
    table.done(&Job::Categories, page(false));
    assert_eq!(table.turn(), Turn::Do(job(5)));
}

/// Each try shows the unlock prompt: only the user brings on another.
#[test]
fn a_network_that_comes_and_goes_does_not_ask_a_locked_keyring_again() {
    let locked = || Fault::Account {
        kind: ProblemKind::KeyringLocked,
        details: details(),
        retries: false,
    };
    let is_locked = |activity| {
        matches!(
            activity,
            Activity::Problem {
                kind: ProblemKind::KeyringLocked,
                ..
            }
        )
    };
    let mut table = Table::settled();
    table.agenda.refresh();
    table.fails(&Job::Folders, locked());
    for network in [
        Connectivity::Offline,
        Connectivity::Online,
        Connectivity::Offline,
        Connectivity::Unknown,
        Connectivity::Online,
    ] {
        table.agenda.network(network, table.now);
        assert_eq!(table.wait(), None, "{network:?}");
        assert!(is_locked(table.activity()), "{network:?}");
    }
    table.agenda.refresh();
    assert_eq!(table.turn(), Turn::Do(Job::Folders));
}

#[test]
fn what_the_user_changed_goes_out_at_once_and_piece_by_piece() {
    let mut table = Table::settled();
    let sent = || Outcome::Sent { folders: false };
    table.agenda.changed();
    assert_eq!(table.turn(), Turn::Do(Job::Changes));
    table.done(&Job::Changes, sent());
    assert_eq!(table.turn(), Turn::Do(Job::Changes), "there may be more");
    // A long queue does not keep new mail away.
    table.pass(30 * SECOND);
    assert_eq!(table.turn(), Turn::Do(job(1)));
    table.done(&job(1), page(false));
    table.done(&Job::Changes, Outcome::Sent { folders: true });
    assert_eq!(table.turn(), Turn::Do(Job::Folders), "a folder is gone");
    let folders = table.same_folders();
    table.done(&Job::Folders, Outcome::Folders(folders));
    table.done(&Job::Changes, Outcome::NothingToSend(None));
    assert_eq!(table.order(), []);
}

#[test]
fn a_change_made_while_the_queue_is_read_is_not_missed() {
    let mut table = Table::settled();
    table.agenda.changed();
    table.agenda.started(Job::Changes, table.now);
    table.agenda.changed();
    table
        .agenda
        .finished(&Job::Changes, Outcome::NothingToSend(None), table.now);
    assert_eq!(table.turn(), Turn::Do(Job::Changes));
}

#[test]
fn what_was_put_off_is_sent_when_its_time_comes() {
    let mut table = Table::settled();
    table.agenda.changed();
    let later = table.now.after(12 * SECOND);
    table.done(&Job::Changes, Outcome::NothingToSend(Some(later.wall)));
    assert_eq!(table.wait(), Some(12 * SECOND));
    table.pass(12 * SECOND);
    assert_eq!(table.turn(), Turn::Do(Job::Changes));
    // One whose time has gone by is not waited for.
    let before = Timestamp::from_unix_millis(5);
    table.done(&Job::Changes, Outcome::NothingToSend(Some(before)));
    assert_eq!(table.turn(), Turn::Do(Job::Changes));
}

#[test]
fn changes_wait_after_a_failure_until_the_user_changes_something_else() {
    let mut table = Table::settled();
    table.agenda.changed();
    table.fails(
        &Job::Changes,
        Fault::Job {
            kind: ProblemKind::Unexpected,
            details: details(),
        },
    );
    assert!(table.wait().unwrap() >= 15 * SECOND);
    assert_eq!(
        table.activity(),
        Activity::UpToDate,
        "the mail here is current"
    );
    table.agenda.changed();
    assert_eq!(table.turn(), Turn::Do(Job::Changes));
    // Without a connection they wait with everything else, and go first after it.
    table.fails(&Job::Changes, Fault::Offline);
    table.agenda.changed();
    assert!(table.wait().is_some());
}

#[test]
fn sending_does_not_make_the_account_up_to_date() {
    let mut table = Table::settled();
    let synced_at = table.agenda.status(table.now).synced_at;
    table.pass(SECOND);
    table.agenda.changed();
    table.done(&Job::Changes, Outcome::Sent { folders: false });
    table.done(&Job::Changes, Outcome::NothingToSend(None));
    assert_eq!(table.order(), []);
    assert_eq!(table.agenda.status(table.now).synced_at, synced_at);
}

#[test]
fn the_categories_are_asked_for_every_hour_and_on_request() {
    let mut table = Table::settled();
    table.pass(Duration::from_hours(1));
    assert!(table.order().contains(&Job::Categories));
    table.pass(SECOND);
    table.agenda.refresh();
    table.agenda.changes.check.asap = false;
    assert!(table.order().contains(&Job::Categories));
}

/// An answer to a request from before the network went away proves nothing about the connection now.
#[test]
fn an_answer_from_before_the_drop_does_not_end_offline() {
    let offline = Activity::Offline { retry_at: None };
    let account = |retries| {
        Outcome::Failed(Fault::Account {
            kind: ProblemKind::KeyringLocked,
            details: details(),
            retries,
        })
    };
    let failing = Outcome::Failed(Fault::Failing { details: details() });
    let busy = Outcome::Failed(Fault::Busy { wait: None });
    for outcome in [page(true), page(false), busy, failing, account(true)] {
        let mut table = Table::settled();
        table.pass(30 * SECOND);
        table.agenda.started(job(1), table.now);
        table.agenda.network(Connectivity::Offline, table.now);
        let said = format!("{outcome:?}");
        table.agenda.finished(&job(1), outcome, table.now);
        assert_eq!(table.activity(), offline, "{said}");
        assert_eq!(table.wait(), None, "{said}");
    }
    // What only the user can end is said all the same.
    for (outcome, signed_out) in [
        (account(false), false),
        (Outcome::Failed(Fault::SignInAgain), true),
    ] {
        let mut table = Table::settled();
        table.agenda.started(job(1), table.now);
        table.agenda.network(Connectivity::Offline, table.now);
        table.agenda.finished(&job(1), outcome, table.now);
        match table.activity() {
            Activity::NeedsSignIn => assert!(signed_out),
            Activity::Problem { .. } => assert!(!signed_out),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn an_answer_to_a_request_from_after_the_drop_ends_offline() {
    let mut table = Table::settled();
    table.agenda.network(Connectivity::Offline, table.now);
    // The portal can be wrong, and the user can ask for a try.
    table.agenda.refresh();
    let Turn::Do(first) = table.turn() else {
        panic!("a refresh tries");
    };
    table.done(&first, Outcome::Folders(table.same_folders()));
    table.order();
    assert_eq!(table.activity(), Activity::UpToDate);

    // Back before the answer came: it counts.
    table.agenda.network(Connectivity::Online, table.now);
    table.order();
    table.agenda.started(job(1), table.now);
    table.agenda.network(Connectivity::Offline, table.now);
    table.agenda.network(Connectivity::Online, table.now);
    table.agenda.finished(&job(1), page(false), table.now);
    assert_eq!(table.activity(), Activity::Syncing);
    table.order();
    assert_eq!(table.activity(), Activity::UpToDate);
}

/// The portal goes away while it said "offline": the old answer still proves nothing, and one new
/// request finds out.
#[test]
fn without_the_portal_a_new_request_finds_out() {
    let mut table = Table::settled();
    table.agenda.started(job(1), table.now);
    table.agenda.network(Connectivity::Offline, table.now);
    table.agenda.network(Connectivity::Unknown, table.now);
    table.agenda.finished(&job(1), page(false), table.now);
    assert_eq!(table.activity(), Activity::Offline { retry_at: None });
    assert_eq!(table.order(), [Job::Folders]);
    assert_eq!(table.activity(), Activity::UpToDate);
}

const SENT: &[FolderRole] = &[FolderRole::SentItems];

#[test]
fn what_was_written_is_looked_for_at_once_and_again() {
    let mut table = Table::settled();
    table.pass(SECOND);
    table.agenda.wrote(SENT, table.now);
    // Only there, and before anything else.
    assert_eq!(table.order(), [job(2)]);
    for wait in [5, 15] {
        assert_eq!(table.wait(), Some(wait * SECOND));
        table.pass(wait * SECOND);
        assert_eq!(table.order(), [job(2)]);
    }
    // Then it has its usual time again; the others kept theirs.
    table.pass(9 * SECOND);
    assert_eq!(table.order(), [job(1)]);
}

/// Somebody types for two minutes: every pause saves.
#[test]
fn many_writes_are_few_looks() {
    let mut table = Table::settled();
    let mut looks = Vec::new();
    for second in 0..120 {
        table.agenda.wrote(SENT, table.now);
        let looked = table.order().iter().filter(|one| **one == job(2)).count();
        if looked > 0 {
            looks.push(second);
        }
        table.pass(SECOND);
    }
    let every: Vec<u32> = (0..120).step_by(3).collect();
    assert_eq!(looks, every);
}

#[test]
fn a_write_during_a_look_brings_another() {
    let mut table = Table::settled();
    table.agenda.wrote(SENT, table.now);
    table.agenda.started(job(2), table.now);
    table.agenda.wrote(SENT, table.now);
    table.agenda.finished(&job(2), page(false), table.now);
    assert_eq!(table.wait(), Some(3 * SECOND));
    // The user looks: it does not wait for its time, however new the last look is.
    let scope = ListScope::Folder(FolderId::from_raw(2).unwrap());
    table.agenda.open(Some(scope), table.now);
    assert_eq!(table.order(), [job(2)]);
}

#[test]
fn a_write_does_not_shorten_the_wait_after_a_failure() {
    let mut table = Table::settled();
    let failing = Fault::Failing { details: details() };
    table.fails(&job(2), failing);
    let wait = table.wait().unwrap();
    table.agenda.wrote(SENT, table.now);
    assert_eq!(table.wait(), Some(wait));
    // Nor is it lost while offline.
    let mut table = Table::settled();
    table.agenda.network(Connectivity::Offline, table.now);
    table.agenda.wrote(SENT, table.now);
    assert_eq!(table.wait(), None);
    table.agenda.network(Connectivity::Online, table.now);
    assert!(table.order().contains(&job(2)));
}
