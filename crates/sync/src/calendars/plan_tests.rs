use std::collections::HashMap;

use my_mail_store::Store;

use super::*;

const SECOND: Duration = Duration::from_secs(1);
const MINUTE: Duration = Duration::from_mins(1);

/// A plan, and a clock that goes as the test says.
struct Day {
    plan: Plan,
    now: Now,
    windows: Vec<WindowId>,
}

/// Three windows as the store numbers them: nobody else can make their ids.
async fn windows() -> (Vec<WindowId>, Vec<CalendarId>) {
    use my_mail_model::{
        AppRegistration, CalendarRecord, CalendarRights, DisplayName, IdentityKey, NewAccount,
        RemoteCalendar,
    };
    use my_mail_store::WindowWish;

    let root = tempfile::tempdir().unwrap();
    let store = Store::open(root.path()).await.unwrap();
    let account = store.add_account(NewAccount::microsoft(
        IdentityKey {
            tenant_id: "00000000-0000-0000-0000-0000000000aa".parse().unwrap(),
            object_id: "00000000-0000-0000-0000-000000000001".parse().unwrap(),
        },
        "me@example.com".parse().unwrap(),
        DisplayName::new("Test Person"),
        AppRegistration::MyMail,
    ));
    let account = account.await.unwrap().id;
    let record = |name: &str| CalendarRecord {
        calendar: RemoteCalendar {
            id: name.parse().unwrap(),
            version: None,
            name: name.to_owned(),
            colour: None,
            is_main: name == "one",
            is_own: true,
            rights: CalendarRights::default(),
        },
        keeps_colour: false,
        usual_reminders: Vec::new(),
        makes_links: None,
    };
    let at = Timestamp::from_unix_millis;
    let records = vec![record("one"), record("two")];
    store
        .put_calendars(account, records, 0, at(0))
        .await
        .unwrap();
    let (mut windows, mut calendars) = (Vec::new(), Vec::new());
    for calendar in store.calendars().await.unwrap() {
        for (from, until, is_main) in [(0, 100, true), (200, 300, false)] {
            let wish = WindowWish {
                from: at(from),
                until: at(until),
                zone: "Etc/UTC".to_owned(),
                rules: "1".to_owned(),
                is_main,
                begins_anew: false,
            };
            store
                .put_calendar_window(calendar.id, wish, at(0))
                .await
                .unwrap();
        }
        for window in store.calendar_windows(calendar.id).await.unwrap() {
            windows.push(window.id);
            calendars.push(window.calendar);
        }
    }
    (windows, calendars)
}

fn listed(window: WindowId, calendar: CalendarId) -> Listed {
    Listed {
        window,
        calendar,
        is_main: true,
        is_hidden: false,
        is_seen: false,
        is_apart: false,
        is_whole: false,
        synced_at: None,
    }
}

impl Day {
    /// One calendar that is shown and one that is hidden, both read before, and everything done that is done at the start.
    async fn settled() -> Self {
        let mut day = Self::new().await;
        day.settle();
        day
    }

    async fn new() -> Self {
        let (windows, calendars) = windows().await;
        let now = Now {
            at: Instant::now(),
            wall: Timestamp::from_unix_millis(1_000_000_000),
        };
        let mut plan = Plan::new(CalendarConfig::default());
        assert_eq!(plan.next(now), Turn::Do(Job::Windows));
        plan.started(Job::Windows, now);
        let shown = listed(windows[0], calendars[0]);
        let hidden = Listed {
            is_hidden: true,
            ..listed(windows[2], calendars[2])
        };
        plan.finished(Job::Windows, Done::Windows(vec![hidden, shown]), now);
        Self { plan, now, windows }
    }

    fn passes(&mut self, time: Duration) {
        self.now = self.now.after(time);
    }

    fn all(&self) -> Vec<Listed> {
        self.plan.windows.iter().map(|one| one.listed).collect()
    }

    /// Does what is due until nothing is, as it goes when all is well. Returns what was done.
    fn settle(&mut self) -> Vec<Job> {
        let mut jobs = Vec::new();
        while let Turn::Do(job) = self.plan.next(self.now) {
            jobs.push(job);
            assert!(jobs.len() < 50, "it never ends: {jobs:?}");
            let done = match job {
                Job::Windows => Done::Windows(self.all()),
                Job::List => Done::List(self.all()),
                Job::Changes => Done::NothingToAsk(None, 0),
                Job::Event => Done::NothingToRead(None),
                Job::Page(_) => Done::Page { has_more: false },
            };
            self.does(job, done);
        }
        jobs
    }

    fn does(&mut self, job: Job, done: Done) {
        assert_eq!(self.plan.next(self.now), Turn::Do(job));
        self.plan.started(job, self.now);
        self.plan.finished(job, done, self.now);
    }

    /// The first page of the calendar that is shown.
    fn shown(&self) -> Job {
        Job::Page(self.windows[0])
    }

    fn activity(&self) -> Activity {
        self.plan.status(self.now).activity
    }

    /// How long until it does something again.
    fn waits(&mut self) -> Duration {
        match self.plan.next(self.now) {
            Turn::Wait(Some(until)) => until - self.now.at,
            turn => panic!("{turn:?}"),
        }
    }
}

fn failing() -> Fault {
    Fault::Failing {
        details: "HTTP 500".to_owned(),
    }
}

fn one(kind: ProblemKind) -> Fault {
    Fault::One {
        kind,
        details: "no".to_owned(),
    }
}

#[tokio::test]
async fn at_the_start_everything_is_done_the_most_pressing_first() {
    let mut day = Day::new().await;
    assert!(day.plan.status(day.now).is_first_load || day.activity() == Activity::Syncing);
    let hidden = Job::Page(day.windows[2]);
    let shown = day.shown();
    assert_eq!(
        day.settle(),
        [Job::Changes, shown, hidden, Job::List, Job::Event]
    );
    let status = day.plan.status(day.now);
    assert_eq!(status.activity, Activity::UpToDate);
    assert_eq!(status.synced_at, Some(day.now.wall));
    assert!(!status.is_first_load);
}

#[tokio::test]
async fn without_a_calendar_the_list_comes_first() {
    let now = Now::read();
    let mut plan: Plan = Plan::new(CalendarConfig::default());
    plan.started(Job::Windows, now);
    plan.finished(Job::Windows, Done::Windows(Vec::new()), now);
    assert_eq!(plan.next(now), Turn::Do(Job::List));
    // An account without any calendar is up to date all the same.
    plan.started(Job::List, now);
    plan.finished(Job::List, Done::List(Vec::new()), now);
    assert_eq!(plan.next(now), Turn::Do(Job::Changes));
    assert!(!plan.status(now).is_first_load);
}

#[tokio::test]
async fn each_is_looked_at_as_often_as_it_is_worth() {
    let mut day = Day::settled().await;
    let (shown, hidden) = (day.shown(), Job::Page(day.windows[2]));
    let mut seen = HashMap::new();
    for _ in 0..240 {
        for job in day.settle() {
            *seen.entry(format!("{job:?}")).or_insert(0) += 1;
        }
        day.passes(MINUTE);
    }
    let count = |job: Job| seen.get(&format!("{job:?}")).copied().unwrap_or(0);
    // Four hours but a minute.
    assert_eq!(count(shown), 47);
    assert_eq!(
        (count(hidden), count(Job::List), count(Job::Windows)),
        (3, 3, 3)
    );
    assert_eq!(count(Job::Changes), 239);
}

#[tokio::test]
async fn a_round_goes_on_at_once_but_a_change_goes_between() {
    let mut day = Day::settled().await;
    day.passes(5 * MINUTE);
    day.does(Job::Changes, Done::NothingToAsk(None, 0));
    let shown = day.shown();
    day.does(shown, Done::Page { has_more: true });
    assert_eq!(day.activity(), Activity::Syncing);
    day.plan.changed();
    day.does(Job::Changes, Done::Changed(Changed::default()));
    day.does(Job::Changes, Done::NothingToAsk(None, 0));
    day.does(shown, Done::Page { has_more: false });
    day.settle();
    assert_eq!(day.activity(), Activity::UpToDate);
}

/// What the user looks at comes before what is always read, and only as long as they look.
#[tokio::test]
async fn what_the_user_looks_at_comes_first() {
    let mut day = Day::settled().await;
    let (_, calendars) = windows().await;
    let far = Listed {
        is_main: false,
        is_seen: true,
        is_whole: true,
        ..listed(day.windows[1], calendars[0])
    };
    let mut all = day.all();
    all.push(far);
    day.plan.looks();
    day.does(Job::Windows, Done::Windows(all.clone()));
    let far = Job::Page(day.windows[1]);
    day.does(far, Done::Page { has_more: false });
    day.passes(5 * MINUTE);
    let jobs = day.settle();
    assert_eq!(jobs[..3], [Job::Changes, far, day.shown()]);
    // Somewhere else now.
    all[2].is_seen = false;
    all[2].is_whole = false;
    day.plan.looks();
    day.does(Job::Windows, Done::Windows(all.clone()));
    day.passes(60 * MINUTE);
    assert!(!day.settle().contains(&far));
    // Back again: that was read an hour ago. A moment later it is fresh.
    for (is_read, age) in [(true, 60 * 60_000), (false, 30_000), (true, -5_000)] {
        all[2].is_seen = true;
        let at = day.now.wall.unix_millis() - age;
        all[2].synced_at = Some(Timestamp::from_unix_millis(at));
        day.plan.looks();
        day.does(Job::Windows, Done::Windows(all.clone()));
        assert_eq!(day.settle().contains(&far), is_read, "{age}");
        all[2].is_seen = false;
        day.plan.looks();
        day.does(Job::Windows, Done::Windows(all.clone()));
        day.settle();
    }
}

#[tokio::test]
async fn a_mail_about_a_meeting_and_our_own_change_look_there_soon() {
    let mut day = Day::settled().await;
    let shown = day.shown();
    day.plan.meeting_mail(day.now);
    day.passes(SECOND);
    day.plan.meeting_mail(day.now);
    // Counted from the first.
    assert_eq!(day.waits(), 2 * SECOND);
    day.passes(2 * SECOND);
    assert_eq!(day.settle(), [shown, Job::Event]);
    let changed = Changed {
        calendar: Some(day.all()[0].calendar),
        ..Changed::default()
    };
    let which = Job::Page(day.all()[0].window);
    day.plan.changed();
    day.does(Job::Changes, Done::Changed(changed));
    day.settle();
    day.passes(3 * SECOND);
    assert_eq!(day.settle(), [which, Job::Event]);
}

/// Something asked for while the same is being done is done once more.
#[tokio::test]
async fn what_is_wanted_meanwhile_is_not_forgotten() {
    let mut day = Day::settled().await;
    for (job, done) in [
        (Job::Changes, Done::NothingToAsk(None, 0)),
        (day.shown(), Done::Page { has_more: false }),
    ] {
        day.plan.refresh();
        while day.plan.next(day.now) != Turn::Do(job) {
            let Turn::Do(Job::Windows) = day.plan.next(day.now) else {
                break;
            };
            let all = day.all();
            day.does(Job::Windows, Done::Windows(all));
        }
        if job != Job::Changes {
            day.does(Job::Changes, Done::NothingToAsk(None, 0));
        }
        day.plan.started(job, day.now);
        day.plan.refresh();
        day.plan.finished(job, done, day.now);
        let jobs = day.settle();
        assert!(jobs.contains(&job), "{job:?} not in {jobs:?}");
    }
}

#[tokio::test]
async fn a_change_goes_out_when_its_time_comes() {
    let mut day = Day::settled().await;
    let due = day.now.after(10 * SECOND).wall;
    day.plan.changed();
    day.does(Job::Changes, Done::NothingToAsk(Some(due), 0));
    // It can wait for an event that has to be read first.
    day.does(Job::Event, Done::NothingToRead(None));
    assert_eq!(day.waits(), 10 * SECOND);
    day.passes(10 * SECOND);
    assert_eq!(day.plan.next(day.now), Turn::Do(Job::Changes));
    // One that is due already was not handed out: it is looked at again in a while, not in a loop.
    day.does(Job::Changes, Done::NothingToAsk(None, 0));
    assert_eq!(day.waits(), MINUTE);
}

#[tokio::test]
async fn one_calendar_that_fails_keeps_nobody_waiting() {
    let mut day = Day::settled().await;
    day.passes(5 * MINUTE);
    day.does(Job::Changes, Done::NothingToAsk(None, 0));
    let shown = day.shown();
    let up_to_date = day.plan.status(day.now).synced_at;
    day.does(shown, Done::Failed(one(ProblemKind::AccessDenied)));
    let Activity::Problem { kind, retry_at, .. } = day.activity() else {
        panic!("{:?}", day.activity())
    };
    assert_eq!(kind, ProblemKind::AccessDenied);
    let wait = retry_at.unwrap().unix_millis() - day.now.wall.unix_millis();
    assert!((30_000..=60_000).contains(&wait), "{wait}");
    // Nobody says that it is current.
    day.settle();
    assert_eq!(day.plan.status(day.now).synced_at, up_to_date);
    // Later and later, up to half an hour.
    let mut waits = Vec::new();
    for _ in 0..8 {
        while day.plan.next(day.now) != Turn::Do(shown) {
            day.passes(SECOND);
            if day.plan.next(day.now) != Turn::Do(shown)
                && let Turn::Do(job) = day.plan.next(day.now)
            {
                let done = match job {
                    Job::Changes => Done::NothingToAsk(None, 0),
                    Job::Windows => Done::Windows(day.all()),
                    Job::List => Done::List(day.all()),
                    Job::Event => Done::NothingToRead(None),
                    Job::Page(_) => Done::Page { has_more: false },
                };
                day.does(job, done);
            }
        }
        let before = day.now.at;
        day.does(shown, Done::Failed(one(ProblemKind::AccessDenied)));
        let window = day.plan.window(day.windows[0]).unwrap();
        waits.push(window.check.retry.unwrap().at - before);
    }
    assert!(waits[0] <= 2 * MINUTE && waits[7] >= 15 * MINUTE);
    assert!(waits.iter().all(|wait| *wait <= 30 * MINUTE), "{waits:?}");
    // The user does not want to wait.
    day.plan.refresh();
    assert!(day.settle().contains(&shown));
    assert_eq!(day.activity(), Activity::UpToDate);
}

/// What is wrong with a colleague's calendar is not the account's trouble, and it says nothing about how current the rest is.
#[tokio::test]
async fn a_colleagues_calendar_that_fails_is_nothing_about_the_account() {
    let mut day = Day::settled().await;
    let before = Timestamp::from_unix_millis(5);
    let theirs = Listed {
        is_apart: true,
        is_hidden: false,
        synced_at: Some(before),
        ..day.all()[0]
    };
    let mut all = day.all();
    all[0] = theirs;
    let apart = Job::Page(all[0].window);
    day.plan.refresh();
    day.does(Job::Windows, Done::Windows(all.clone()));
    let mut is_refused = false;
    while let Turn::Do(job) = day.plan.next(day.now) {
        let done = match job {
            Job::Windows => Done::Windows(all.clone()),
            Job::List => Done::List(all.clone()),
            Job::Changes => Done::NothingToAsk(None, 0),
            Job::Event => Done::NothingToRead(None),
            Job::Page(_) if job == apart => {
                is_refused = true;
                Done::Failed(one(ProblemKind::AccessDenied))
            }
            Job::Page(_) => Done::Page { has_more: false },
        };
        day.does(job, done);
    }
    assert!(is_refused);
    let status = day.plan.status(day.now);
    assert_eq!(status.activity, Activity::UpToDate);
    assert_eq!(status.synced_at, Some(day.now.wall));
    // It is tried again by itself.
    day.passes(MINUTE);
    let mut jobs = Vec::new();
    while let Turn::Do(job) = day.plan.next(day.now) {
        jobs.push(job);
        let done = match job {
            Job::Windows => Done::Windows(all.clone()),
            Job::List => Done::List(all.clone()),
            Job::Changes => Done::NothingToAsk(None, 0),
            Job::Event => Done::NothingToRead(None),
            Job::Page(_) => Done::Page { has_more: false },
        };
        day.does(job, done);
    }
    assert!(jobs.contains(&apart), "{jobs:?}");

    // At a start, what was read of it long ago doesn't make the rest as old.
    let mut plan = Plan::new(CalendarConfig::default());
    let own = Listed {
        synced_at: Some(day.now.wall),
        ..all[1]
    };
    plan.started(Job::Windows, day.now);
    plan.finished(Job::Windows, Done::Windows(vec![theirs, own]), day.now);
    assert_eq!(plan.status(day.now).synced_at, Some(day.now.wall));
    // Nor is it the time of what was read so far.
    let mut plan = Plan::new(CalendarConfig::default());
    let own = Listed {
        synced_at: None,
        ..own
    };
    plan.started(Job::Windows, day.now);
    plan.finished(Job::Windows, Done::Windows(vec![theirs, own]), day.now);
    let status = plan.status(day.now);
    assert_eq!((status.synced_at, status.read_at), (None, None));
}

/// It is read now and then while it is hidden, and whoever shows it sees how it is now.
#[tokio::test]
async fn a_calendar_that_is_shown_again_is_read_at_once() {
    let mut day = Day::settled().await;
    let page = Job::Page(day.windows[2]);
    let now = day.now.wall;
    let with = |day: &Day, is_hidden| -> Vec<Listed> {
        let all = day.all().into_iter();
        all.map(|one| Listed {
            is_hidden: one.is_hidden && is_hidden,
            synced_at: Some(now),
            ..one
        })
        .collect()
    };
    for (is_hidden, is_read) in [(true, false), (false, true), (false, false)] {
        let all = with(&day, is_hidden);
        day.plan.looks();
        day.does(Job::Windows, Done::Windows(all));
        assert_eq!(day.settle().contains(&page), is_read, "{is_hidden}");
    }
}

/// The list has to say that a calendar is gone.
#[tokio::test]
async fn a_calendar_that_is_not_there_has_the_list_read() {
    let mut day = Day::settled().await;
    day.passes(5 * MINUTE);
    day.does(Job::Changes, Done::NothingToAsk(None, 0));
    let shown = day.shown();
    day.does(shown, Done::Failed(Fault::CalendarGone));
    let without = day.all().into_iter().filter(|one| one.is_hidden).collect();
    day.does(Job::List, Done::List(without));
    assert!(!day.settle().contains(&shown));
    assert_eq!(day.activity(), Activity::UpToDate);
    // A window the store has no more goes at once, and the store is asked what there is.
    let hidden = Job::Page(day.windows[2]);
    day.plan.refresh();
    let all = day.all();
    day.does(Job::Windows, Done::Windows(all));
    day.does(Job::Changes, Done::NothingToAsk(None, 0));
    day.does(hidden, Done::NoWindow);
    assert_eq!(day.plan.next(day.now), Turn::Do(Job::Windows));
}

#[tokio::test]
async fn a_busy_server_is_left_alone() {
    let mut day = Day::settled().await;
    day.passes(5 * MINUTE);
    let wait = Some(20 * MINUTE);
    let fault = Some(Fault::Busy { wait });
    let changed = Changed {
        fault,
        ..Changed::default()
    };
    day.does(Job::Changes, Done::Changed(changed));
    // Nothing shortens what it asked for.
    day.plan.refresh();
    let all = day.all();
    day.does(Job::Windows, Done::Windows(all));
    assert_eq!(day.waits(), 20 * MINUTE);
    assert!(matches!(day.activity(), Activity::Syncing));
    day.passes(2 * MINUTE);
    assert!(matches!(
        day.activity(),
        Activity::Slow { retry_at: Some(_) }
    ));
    day.passes(18 * MINUTE);
    day.settle();
    assert_eq!(day.activity(), Activity::UpToDate);
    // One that says "at once" is not asked in a loop.
    day.passes(5 * MINUTE);
    day.does(Job::Changes, Done::NothingToAsk(None, 0));
    let shown = day.shown();
    let wait = Some(Duration::ZERO);
    day.does(shown, Done::Failed(Fault::Busy { wait }));
    assert!(day.waits() >= 30 * SECOND);
}

#[tokio::test]
async fn a_server_that_fails_everything_is_asked_less() {
    let mut day = Day::settled().await;
    day.passes(60 * MINUTE);
    let all = day.all();
    day.does(Job::Windows, Done::Windows(all));
    let of_change = || {
        Done::Changed(Changed {
            fault: Some(failing()),
            ..Changed::default()
        })
    };
    day.does(Job::Changes, of_change());
    // The next change is tried all the same, until too much fails.
    day.does(Job::Changes, of_change());
    day.does(Job::Changes, of_change());
    assert!(day.waits() >= 30 * SECOND);
    day.passes(MINUTE);
    day.settle();
    assert_eq!(day.activity(), Activity::UpToDate);
}

#[tokio::test]
async fn offline_waits_for_the_network() {
    let mut day = Day::settled().await;
    // Nobody says whether there is a network: it is tried.
    day.passes(5 * MINUTE);
    day.does(
        Job::Changes,
        Done::Changed(Changed {
            fault: Some(Fault::Offline),
            ..Changed::default()
        }),
    );
    assert!(matches!(
        day.activity(),
        Activity::Offline { retry_at: Some(_) }
    ));
    assert!(day.waits() <= 5 * SECOND);
    // Now somebody does.
    day.plan.network(Connectivity::Offline, day.now);
    assert_eq!(day.activity(), Activity::Offline { retry_at: None });
    // What asks nobody goes on.
    assert!(day.waits() > MINUTE);
    day.plan.looks();
    let all = day.all();
    day.does(Job::Windows, Done::Windows(all));
    assert_eq!(day.activity(), Activity::Offline { retry_at: None });
    day.plan.network(Connectivity::Online, day.now);
    assert_eq!(day.activity(), Activity::Syncing);
    assert!(day.settle().contains(&day.shown()));
    // It goes away while something is asked: an answer that still comes does not bring it back.
    day.passes(5 * MINUTE);
    day.plan.started(Job::Changes, day.now);
    day.plan.network(Connectivity::Offline, day.now);
    day.plan
        .finished(Job::Changes, Done::Changed(Changed::default()), day.now);
    assert_eq!(day.activity(), Activity::Offline { retry_at: None });
    // The one who said so is gone.
    day.plan.network(Connectivity::Unknown, day.now);
    assert!(matches!(day.plan.next(day.now), Turn::Do(_)));
}

#[tokio::test]
async fn what_waits_for_the_user_is_not_tried_by_itself() {
    let locked = || {
        Done::Failed(Fault::Account {
            kind: ProblemKind::KeyringLocked,
            details: "locked".to_owned(),
            retries: false,
        })
    };
    let mut day = Day::settled().await;
    day.passes(5 * MINUTE);
    day.does(Job::Changes, Done::NothingToAsk(None, 0));
    let shown = day.shown();
    day.does(shown, locked());
    for network in [Connectivity::Offline, Connectivity::Online] {
        day.plan.network(network, day.now);
        day.plan.woke();
        day.plan.changed();
        let all = day.all();
        day.does(Job::Windows, Done::Windows(all));
        assert!(matches!(day.plan.next(day.now), Turn::Wait(_)));
        assert!(matches!(
            day.activity(),
            Activity::Problem { retry_at: None, .. }
        ));
    }
    day.plan.refresh();
    assert!(day.settle().contains(&shown));
    // Signed out not even that helps: another engine does.
    day.passes(5 * MINUTE);
    day.does(Job::Changes, Done::NothingToAsk(None, 0));
    day.does(shown, Done::Failed(Fault::SignInAgain));
    day.plan.refresh();
    day.plan.network(Connectivity::Offline, day.now);
    day.plan.network(Connectivity::Online, day.now);
    assert!(matches!(day.plan.next(day.now), Turn::Wait(Some(_))));
    assert_eq!(day.activity(), Activity::NeedsSignIn);
}

/// A store that cannot say what there is, is not asked in a loop.
#[tokio::test]
async fn a_broken_store_is_tried_again_later() {
    let mut day = Day::settled().await;
    day.plan.looks();
    day.does(Job::Windows, Done::Failed(one(ProblemKind::Storage)));
    assert!(day.waits() >= 30 * SECOND);
    let Activity::Problem { kind, .. } = day.activity() else {
        panic!("{:?}", day.activity())
    };
    assert_eq!(kind, ProblemKind::Storage);
}

#[tokio::test]
async fn a_request_given_up_is_made_again() {
    let mut day = Day::settled().await;
    day.passes(5 * MINUTE);
    day.does(Job::Changes, Done::NothingToAsk(None, 0));
    let shown = day.shown();
    day.plan.started(shown, day.now);
    assert_eq!(day.plan.slow_at(day.now.at), Some(day.now.at + 2 * MINUTE));
    day.plan.abandoned(shown);
    assert_eq!(day.plan.next(day.now), Turn::Do(shown));
    assert_eq!(day.plan.slow_at(day.now.at), None);
}

/// An event that has to be read whole can be what a change waits for.
#[tokio::test]
async fn after_an_event_was_read_the_changes_are_looked_at() {
    let mut day = Day::settled().await;
    day.passes(60 * MINUTE);
    while day.plan.next(day.now) != Turn::Do(Job::Event) {
        let Turn::Do(job) = day.plan.next(day.now) else {
            panic!("no event is read")
        };
        let done = match job {
            Job::Changes => Done::NothingToAsk(None, 0),
            Job::Windows => Done::Windows(day.all()),
            Job::List => Done::List(day.all()),
            _ => Done::Page { has_more: false },
        };
        day.does(job, done);
    }
    day.does(Job::Event, Done::Event);
    day.does(Job::Changes, Done::NothingToAsk(None, 0));
    let next = day.now.at + 10 * SECOND;
    day.does(Job::Event, Done::NothingToRead(Some(next)));
    // Not only when they are looked at anyway: those a page brought are read one after the other.
    day.plan.meeting_mail(day.now);
    day.passes(3 * SECOND);
    let shown = day.shown();
    day.does(shown, Done::Page { has_more: false });
    for _ in 0..3 {
        day.does(Job::Event, Done::Event);
        day.does(Job::Changes, Done::NothingToAsk(None, 0));
    }
    let next = day.now.at + 10 * SECOND;
    day.does(Job::Event, Done::NothingToRead(Some(next)));
    assert_eq!(day.waits(), 10 * SECOND);
}

impl Day {
    /// Does everything else until this is due. Returns how long that took.
    fn until(&mut self, wanted: Job) -> Duration {
        let mut took = Duration::ZERO;
        loop {
            match self.plan.next(self.now) {
                Turn::Do(job) if job == wanted => return took,
                Turn::Do(job) => {
                    let done = match job {
                        Job::Windows => Done::Windows(self.all()),
                        Job::List => Done::List(self.all()),
                        Job::Changes => Done::NothingToAsk(None, 0),
                        Job::Event => Done::NothingToRead(None),
                        Job::Page(_) => Done::Page { has_more: false },
                    };
                    self.does(job, done);
                }
                Turn::Wait(_) => {
                    self.passes(SECOND);
                    took += SECOND;
                    assert!(took < MINUTE * 120, "{wanted:?} is never due");
                }
            }
        }
    }
}

/// What the organisation forbids is tried again only when somebody gives reason to, and is told until then.
#[tokio::test]
async fn what_is_forbidden_waits_for_the_user() {
    for job in [Job::List, Job::Changes, Job::Event] {
        let mut day = Day::settled().await;
        day.plan.refresh();
        day.until(job);
        let details = "policy".to_owned();
        day.does(job, Done::Failed(Fault::Blocked { details }));
        assert!(!day.settle().contains(&job), "{job:?}");
        for _ in 0..50 {
            day.passes(MINUTE * 60);
            day.plan.woke();
            assert!(!day.settle().contains(&job), "{job:?}");
        }
        let activity = day.plan.status(day.now).activity;
        let Activity::Problem { kind, retry_at, .. } = activity else {
            panic!("{job:?}: {activity:?}")
        };
        assert_eq!((kind, retry_at), (ProblemKind::AccessDenied, None));
        day.plan.refresh();
        assert!(day.settle().contains(&job), "{job:?}");
        assert_eq!(day.plan.status(day.now).activity, Activity::UpToDate);
    }
}

/// A change the user made counts as waiting until it is known how many wait, and while they do nothing is up to date.
#[tokio::test]
async fn nothing_is_up_to_date_while_a_change_waits() {
    let mut day = Day::settled().await;
    assert_eq!(day.plan.status(day.now).activity, Activity::UpToDate);
    day.plan.changed();
    assert_eq!(day.plan.status(day.now).activity, Activity::Syncing);
    assert_eq!(day.plan.next(day.now), Turn::Do(Job::Changes));
    day.does(Job::Changes, Done::NothingToAsk(None, 3));
    let status = day.plan.status(day.now);
    assert_eq!((status.activity, status.waiting), (Activity::Syncing, 3));
}

/// An event that can't be read makes the next one wait longer each time, and the calendars never.
#[tokio::test]
async fn events_that_fail_hold_up_only_events() {
    let mut day = Day::settled().await;
    day.plan.changed();
    let mut waits = Vec::new();
    for _ in 0..8 {
        waits.push(day.until(Job::Event));
        day.does(Job::Event, Done::Failed(failing()));
        assert!(day.plan.pause.is_none());
        assert_eq!(day.plan.slow_since, None);
    }
    assert!(waits[1] >= 30 * SECOND, "{waits:?}");
    assert!(waits[7] > waits[1] * 4, "{waits:?}");
}
