//! The hub over a real state directory, without a bus.

use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use my_mail_model::{AccountKind, DraftId, MessageId};
use my_mail_sync::Connectivity;
use tokio::task::JoinHandle;

use super::*;
use crate::status::tests::summary;
use crate::{Event, Events, ParentWindow};

const PATIENCE: Duration = Duration::from_secs(20);

struct Bench {
    inputs: mpsc::UnboundedSender<Input>,
    events: Events,
    status: StatusCell,
    hub: JoinHandle<()>,
}

impl Bench {
    async fn start(directory: &Path, link: Option<&str>, accounts: usize) -> Self {
        // GitHub is asked by the tests about it alone.
        Self::start_released(directory, link, accounts, None, silent()).await
    }

    async fn start_released(
        directory: &Path,
        link: Option<&str>,
        accounts: usize,
        released: Option<Day>,
        newest: newest::Ask,
    ) -> Self {
        let config = AppConfig::default()
            .with_state_directory(directory)
            .started_with(link.map(str::to_owned), None);
        let mut application = Application::claim(config).await.unwrap();
        application.released = released;
        application.newest = newest;
        let status = StatusCell::default();
        status.set_kinds(&vec![summary(AccountKind::WorkOrSchool); accounts]);
        let (tx, rx) = mpsc::unbounded_channel();
        let nowhere = Bus::Address("unix:path=/nonexistent/bus".to_owned());
        let (inputs, run) = application
            .open(
                nowhere,
                watch::Sender::new(Settings::default()).subscribe(),
                status.clone(),
                LateAppearance::default(),
                EventSink::new(tx),
            )
            .await;
        Self {
            inputs,
            events: Events::new(rx),
            status,
            hub: tokio::spawn(run),
        }
    }

    fn send(&self, command: AppCommand) {
        self.inputs.send(Input::Command(command)).unwrap();
    }

    fn arrive(&self, link: Option<&str>, token: Option<&str>) {
        let arrived = Arrived {
            link: link.map(str::to_owned),
            activation: token.map(str::to_owned),
        };
        self.inputs.send(Input::Arrived(arrived)).unwrap();
    }

    async fn event(&mut self) -> AppEvent {
        let event = tokio::time::timeout(PATIENCE, self.events.recv()).await;
        match event.expect("an event in time").unwrap() {
            Event::App(event) => event,
            other => panic!("{other:?}"),
        }
    }

    async fn ready(&mut self) -> Started {
        self.send(AppCommand::Ready);
        match self.event().await {
            AppEvent::Started(started) => started,
            other => panic!("{other:?}"),
        }
    }

    /// What was sent before was handled, and nothing more was said.
    async fn quiet(&mut self) {
        self.send(AppCommand::QueryDetails {
            qt: String::new(),
            window_system: String::new(),
        });
        let event = self.event().await;
        assert!(matches!(event, AppEvent::Details(_)), "{event:?}");
    }

    async fn stop(self) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(Input::Closing).unwrap();
        self.inputs.send(Input::Shutdown(reply)).unwrap();
        done.await.unwrap();
        self.hub.await.unwrap();
    }

    /// As a crash does: nothing is written any more.
    async fn crash(self) {
        self.hub.abort();
        let _ = self.hub.await;
    }
}

/// Nobody answers.
fn silent() -> newest::Ask {
    Arc::new(|| Box::pin(std::future::pending()))
}

fn to(event: &AppEvent) -> (&str, Option<&str>) {
    match event {
        AppEvent::Write { link, activation } => {
            (link.to[0].address().as_str(), activation.as_deref())
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_link_starts_the_writing_window_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut bench = Bench::start(dir.path(), Some("mailto:a@example.com"), 1).await;
    // Another one arrives before the interface is there.
    bench.arrive(Some("mailto:b@example.com"), Some("token"));
    let started = bench.ready().await;
    assert!(started.only_writing && started.teach_keys);
    assert_eq!(to(&bench.event().await), ("a@example.com", None));
    assert_eq!(to(&bench.event().await), ("b@example.com", Some("token")));
    bench.arrive(None, Some("t"));
    let activation = Some("t".to_owned());
    assert_eq!(bench.event().await, AppEvent::Raise { activation });
    // A second "Ready" says nothing.
    bench.send(AppCommand::Ready);
    bench.quiet().await;
    bench.stop().await;
}

#[tokio::test]
async fn a_file_starts_with_its_window_alone() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("offer 2014.eml");
    let link = crate::file_link(path.as_os_str()).unwrap();
    for (accounts, only_writing) in [(1, true), (0, false)] {
        let mut bench = Bench::start(dir.path(), Some(&link), accounts).await;
        assert_eq!(bench.ready().await.only_writing, only_writing);
        let of = |activation| AppEvent::OpenFile {
            path: path.clone(),
            activation,
        };
        assert_eq!(bench.event().await, of(None));
        bench.arrive(Some(&link), Some("token"));
        assert_eq!(bench.event().await, of(Some("token".to_owned())));
        bench.stop().await;
    }
}

#[tokio::test]
async fn a_link_that_cannot_be_read_opens_the_main_window() {
    let dir = tempfile::tempdir().unwrap();
    let mut bench = Bench::start(dir.path(), Some("mailto:nobody"), 1).await;
    assert!(!bench.ready().await.only_writing);
    let activation = None;
    assert_eq!(bench.event().await, AppEvent::BadLink { activation });
    bench.arrive(Some("https://example.com"), None);
    let activation = None;
    assert_eq!(bench.event().await, AppEvent::BadLink { activation });
}

#[tokio::test]
async fn a_link_waits_for_the_first_account() {
    let dir = tempfile::tempdir().unwrap();
    let mut bench = Bench::start(dir.path(), Some("mailto:a@example.com"), 0).await;
    assert!(!bench.ready().await.only_writing);
    match bench.event().await {
        AppEvent::LinkWaits { to } => assert_eq!(to[0].address().as_str(), "a@example.com"),
        other => panic!("{other:?}"),
    }
    bench.quiet().await;
    bench.status.set_kinds(&[summary(AccountKind::Personal)]);
    assert_eq!(to(&bench.event().await), ("a@example.com", None));
    bench.quiet().await;
}

#[tokio::test]
async fn after_a_crash_the_windows_come_back_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut bench = Bench::start(dir.path(), None, 1).await;
    assert_eq!(bench.ready().await.stopped, None);
    let draft = DraftId::from_raw(4).unwrap();
    let message = MessageId::from_raw(9).unwrap();
    bench.send(AppCommand::WindowsOpen {
        drafts: vec![draft],
        messages: vec![message],
    });
    bench.quiet().await;
    // The answer comes before the note is written; one more round and it is.
    bench.quiet().await;
    bench.crash().await;
    let (number, name) = crash_names::KNOWN[1];
    std::fs::write(crash_file(dir.path()), format!("{number} 1766000000\n")).unwrap();
    let mut bench = Bench::start(dir.path(), None, 1).await;
    let stopped = bench.ready().await.stopped.unwrap();
    assert_eq!(stopped.signal, Some(name));
    assert_eq!(
        (stopped.drafts, stopped.messages),
        (vec![draft], vec![message])
    );
    bench.send(AppCommand::QueryDetails {
        qt: "6.12.0".to_owned(),
        window_system: "Wayland".to_owned(),
    });
    match bench.event().await {
        AppEvent::Details(text) => {
            assert!(
                text.contains("Accounts: 1 work\n") && text.contains(&format!("({name})")),
                "{text}"
            );
        }
        other => panic!("{other:?}"),
    }
    bench.stop().await;
    let mut bench = Bench::start(dir.path(), None, 1).await;
    assert_eq!(bench.ready().await.stopped, None);
}

/// Makes the first use of my-mail in `directory` be `hours` ago.
fn used_since(directory: &Path, hours: i64) {
    let since = Timestamp::now().unix_millis() - hours * 3_600_000;
    let state = format!("{{\"first_used\": {since}}}");
    std::fs::write(directory.join("state.json"), state).unwrap();
}

#[tokio::test]
async fn mail_links_are_asked_about_once_after_the_first_day() {
    let dir = tempfile::tempdir().unwrap();
    used_since(dir.path(), 23);
    let mut bench = Bench::start(dir.path(), None, 1).await;
    bench.ready().await;
    bench.quiet().await;
    bench.stop().await;
    for answered in [false, true] {
        used_since(dir.path(), 25);
        // Not over the first sign-in.
        let mut bench = Bench::start(dir.path(), None, 0).await;
        bench.ready().await;
        bench.quiet().await;
        bench.status.set_kinds(&[summary(AccountKind::Personal)]);
        assert_eq!(bench.event().await, AppEvent::AskAboutMailLinks);
        bench.quiet().await;
        if answered {
            bench.send(AppCommand::MailLinksAnswered);
        }
        bench.stop().await;
    }
    let mut bench = Bench::start(dir.path(), None, 1).await;
    bench.ready().await;
    bench.quiet().await;
}

#[tokio::test]
async fn nobody_is_asked_about_links_that_arrive_already() {
    let dir = tempfile::tempdir().unwrap();
    used_since(dir.path(), 25);
    let link = Some("mailto:a@example.com");
    let mut bench = Bench::start(dir.path(), link, 1).await;
    bench.ready().await;
    bench.event().await;
    bench.quiet().await;
}

#[tokio::test]
async fn the_lesson_ends_with_three_keys_or_got_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut bench = Bench::start(dir.path(), None, 1).await;
    bench.ready().await;
    for key in [
        TaughtKey::Move,
        TaughtKey::Move,
        TaughtKey::Search,
        TaughtKey::Palette,
    ] {
        bench.send(AppCommand::ShortcutUsed(key));
    }
    assert_eq!(bench.event().await, AppEvent::KeysLearned);
    bench.send(AppCommand::GotIt);
    bench.quiet().await;
    bench.stop().await;
    let mut bench = Bench::start(dir.path(), None, 1).await;
    assert!(!bench.ready().await.teach_keys);
}

#[tokio::test]
async fn a_trial_without_a_desktop_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let mut bench = Bench::start(dir.path(), None, 1).await;
    bench.ready().await;
    bench.send(AppCommand::TryMailLink {
        window: ParentWindow::none(),
    });
    assert_eq!(bench.event().await, AppEvent::TryMailLinkFailed);
    for page in [AppPage::Source, AppPage::Report, AppPage::Newest] {
        assert!(page.url().starts_with("https://"), "{page:?}");
        bench.send(AppCommand::OpenPage {
            page,
            window: ParentWindow::none(),
        });
        assert_eq!(bench.event().await, AppEvent::PageFailed(page));
    }
    // No link in a mail that is written opens anything but a page or a mail.
    for url in [
        "https://example.com/a",
        "file:///etc/passwd",
        "javascript:alert(1)",
        "mailto:",
        "",
    ] {
        bench.send(AppCommand::OpenLink {
            url: url.to_owned(),
            window: ParentWindow::none(),
        });
        assert_eq!(bench.event().await, AppEvent::LinkFailed, "{url}");
    }
    bench.send(AppCommand::OpenLink {
        url: "mailto:sam@example.com".to_owned(),
        window: ParentWindow::none(),
    });
    assert!(matches!(bench.event().await, AppEvent::Write { .. }));
}

#[tokio::test]
async fn a_task_of_the_icons_menu_is_done_here_or_by_the_one_that_runs() {
    let dir = tempfile::tempdir().unwrap();
    for (task, only_writing) in [(Task::NewMail, true), (Task::Search, false)] {
        let mut bench = Bench::start(dir.path(), Some(task.option()), 1).await;
        assert_eq!(bench.ready().await.only_writing, only_writing, "{task:?}");
        let activation = None;
        assert_eq!(bench.event().await, AppEvent::Task { task, activation });
        bench.arrive(Some(task.option()), Some("token"));
        let activation = Some("token".to_owned());
        assert_eq!(bench.event().await, AppEvent::Task { task, activation });
        bench.stop().await;
    }
    // There is nobody to write from yet.
    let mut bench = Bench::start(dir.path(), Some(Task::NewMail.option()), 0).await;
    assert!(!bench.ready().await.only_writing);
    let activation = None;
    assert_eq!(bench.event().await, AppEvent::Raise { activation });
    bench.stop().await;
    assert_eq!(Task::of("--new-mails"), None);
}

/// macOS gives a link to the running application, and one it was started for before the window is there.
#[tokio::test]
async fn a_link_from_the_system_is_one_of_another_start() {
    let dir = tempfile::tempdir().unwrap();
    let mut bench = Bench::start(dir.path(), None, 1).await;
    let link = |to: &str| AppCommand::LinkArrived {
        link: format!("mailto:{to}"),
    };
    bench.send(link("a@example.com"));
    let started = bench.ready().await;
    assert!(!started.only_writing, "the window was there already");
    assert_eq!(to(&bench.event().await), ("a@example.com", None));
    bench.send(link("b@example.com"));
    assert_eq!(to(&bench.event().await), ("b@example.com", None));
    bench.send(AppCommand::LinkArrived {
        link: "https://example.com".to_owned(),
    });
    let bad = bench.event().await;
    assert_eq!(bad, AppEvent::BadLink { activation: None });
    bench.stop().await;
}

#[tokio::test]
async fn a_new_version_is_asked_for_on_a_press_alone_and_once() {
    let dir = tempfile::tempdir().unwrap();
    let asked = Arc::new(AtomicU32::new(0));
    let (answer, wait) = watch::channel(false);
    let ask: newest::Ask = {
        let asked = Arc::clone(&asked);
        Arc::new(move || {
            asked.fetch_add(1, Ordering::SeqCst);
            let mut wait = wait.clone();
            Box::pin(async move {
                let _ = wait.wait_for(|now| *now).await;
                Ok(br#"{"tag_name": "v999.0.0", "published_at": "2027-02-14T09:30:00Z"}"#.to_vec())
            })
        })
    };
    let mut bench = Bench::start_released(dir.path(), None, 1, None, ask).await;
    bench.ready().await;
    bench.quiet().await;
    assert_eq!(asked.load(Ordering::SeqCst), 0, "by itself");
    bench.send(AppCommand::AskForNewVersion);
    bench.send(AppCommand::AskForNewVersion);
    bench.quiet().await;
    // Thought better of it: no answer comes, not even a late one.
    bench.send(AppCommand::StopAsking);
    answer.send_replace(true);
    bench.quiet().await;
    bench.send(AppCommand::AskForNewVersion);
    let out = NewVersion::Out {
        version: "999.0.0".to_owned(),
        released: Day::new(2027, 2, 14),
    };
    assert_eq!(bench.event().await, AppEvent::NewVersion(out));
    assert_eq!(asked.load(Ordering::SeqCst), 2);
    bench.quiet().await;
    // Offline nobody is asked.
    bench.status.network().send_replace(Connectivity::Offline);
    bench.send(AppCommand::AskForNewVersion);
    let offline = AppEvent::NewVersion(NewVersion::Offline);
    assert_eq!(bench.event().await, offline);
    assert_eq!(asked.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn an_old_version_says_so_once_a_month() {
    let dir = tempfile::tempdir().unwrap();
    let today = crate::times::today(Timestamp::now(), &jiff::tz::TimeZone::system());
    let ago = |months: i32| Some(crate::times::plus_months(today, -months));
    let start = async |released| {
        let mut bench = Bench::start_released(dir.path(), None, 1, released, silent()).await;
        bench.ready().await;
        bench
    };
    for (released, told) in [
        (None, None),
        (ago(2), None),
        (ago(3), Some(3)),
        (ago(3), None),
        (ago(4), Some(4)),
        (ago(4), None),
    ] {
        let mut bench = start(released).await;
        // Nobody shows it yet, so it is neither said nor noted.
        bench.quiet().await;
        bench.send(AppCommand::TellAge);
        if let Some(months) = told {
            assert_eq!(bench.event().await, AppEvent::Old { months });
        }
        bench.quiet().await;
        bench.stop().await;
    }
    // my-mail ended before anybody could show it: the next run says it.
    let mut bench = start(ago(5)).await;
    bench.quiet().await;
    bench.stop().await;
    let mut bench = start(ago(5)).await;
    bench.send(AppCommand::TellAge);
    assert_eq!(bench.event().await, AppEvent::Old { months: 5 });
    bench.stop().await;
}

#[test]
fn nothing_of_a_link_reaches_a_log() {
    let config = AppConfig::system().started_with(Some("mailto:secret@example.com".into()), None);
    let link = Box::new(my_mail_compose::MailLink::parse("mailto:secret@example.com").unwrap());
    let to = link.to.clone();
    let texts = [
        format!("{config:?}"),
        format!(
            "{:?}",
            AppEvent::Write {
                link,
                activation: None
            }
        ),
        format!("{:?}", AppEvent::LinkWaits { to }),
        format!(
            "{:?}",
            AppCommand::LinkArrived {
                link: "mailto:secret@example.com".to_owned()
            }
        ),
    ];
    for text in texts {
        assert!(!text.contains("secret"), "{text}");
    }
}
