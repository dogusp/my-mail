//! When the server is listened to, with the time standing still.

use std::sync::{Arc, Mutex, PoisonError};

use my_mail_imap::ImapError;

use super::*;

type Answer = Result<Option<Heard>, ProviderError>;

/// A server that answers what it is told, and waits when it is told nothing.
struct Script {
    answers: Mutex<mpsc::UnboundedReceiver<Answer>>,
    /// The folders it was listened to for.
    asked: Mutex<Vec<String>>,
}

impl Script {
    fn asked(&self) -> Vec<String> {
        std::mem::take(&mut *self.asked.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

impl Teller for Script {
    async fn watch(&self, folder: &ServerId, stop: impl Future<Output = ()> + Send) -> Answer {
        let asked = folder.to_string();
        self.asked.lock().unwrap().push(asked);
        let answer =
            std::future::poll_fn(|context| self.answers.lock().unwrap().poll_recv(context));
        tokio::select! {
            Some(answer) = answer => answer,
            () = stop => Ok(None),
        }
    }
}

struct Bench {
    script: Arc<Script>,
    says: mpsc::UnboundedSender<Answer>,
    looked: watch::Sender<Option<ServerId>>,
    network: watch::Sender<Connectivity>,
    heard: mpsc::UnboundedReceiver<Heard>,
    task: tokio::task::JoinHandle<()>,
}

const EVERY: Duration = Duration::from_secs(3);

fn news(folder: &str) -> Heard {
    Heard {
        folders: vec![folder.parse().unwrap()],
        list: false,
    }
}

impl Bench {
    fn new() -> Self {
        let (says, answers) = mpsc::unbounded_channel();
        let script = Arc::new(Script {
            answers: Mutex::new(answers),
            asked: Mutex::default(),
        });
        let (looked, looks) = watch::channel(None);
        let (network, networks) = watch::channel(Connectivity::Unknown);
        let (telling, heard) = mpsc::unbounded_channel();
        let server = Arc::clone(&script);
        let task = tokio::spawn(async move {
            listen(&*server, looks, networks, telling, EVERY).await;
        });
        Self {
            script,
            says,
            looked,
            network,
            heard,
            task,
        }
    }

    fn look(&self, folder: &str) {
        self.looked.send_replace(Some(folder.parse().unwrap()));
    }

    /// Lets everything happen that can without time passing.
    async fn settle(&self) {
        for _ in 0..20 {
            tokio::task::yield_now().await;
        }
    }

    async fn asked(&self) -> Vec<String> {
        self.settle().await;
        self.script.asked()
    }
}

#[tokio::test(start_paused = true)]
async fn the_inbox_is_listened_to_once_it_was_looked_at() {
    let mut bench = Bench::new();
    assert_eq!(bench.asked().await, [""; 0]);
    bench.look("in");
    assert_eq!(bench.asked().await, ["in"]);
    // The looks go on, and disturb nobody.
    bench.look("in");
    assert_eq!(bench.asked().await, [""; 0]);
    bench.says.send(Ok(Some(news("in")))).unwrap();
    assert_eq!(bench.heard.recv().await, Some(news("in")));
    assert_eq!(bench.asked().await, ["in"], "and on");
    // Another folder is the Inbox now.
    bench.look("in2");
    assert_eq!(bench.asked().await, [""; 0]);
    bench.look("in2");
    assert_eq!(bench.asked().await, ["in2"]);
}

#[tokio::test(start_paused = true)]
async fn many_words_make_few_looks() {
    let mut bench = Bench::new();
    bench.look("in");
    let began = Instant::now();
    for _ in 0..4 {
        bench.says.send(Ok(Some(news("in")))).unwrap();
        bench.heard.recv().await.unwrap();
    }
    assert_eq!(began.elapsed(), EVERY * 3);
}

#[tokio::test(start_paused = true)]
async fn after_an_error_only_a_new_look_starts_it_again() {
    let bench = Bench::new();
    bench.look("in");
    bench.look("in");
    assert_eq!(bench.asked().await, ["in"]);
    // This look was before the error.
    bench.look("in");
    bench.says.send(Err(ImapError::NotReady.into())).unwrap();
    assert_eq!(bench.asked().await, [""; 0]);
    tokio::time::sleep(Duration::from_hours(1)).await;
    assert_eq!(bench.asked().await, [""; 0]);
    bench.look("in");
    assert_eq!(bench.asked().await, ["in"]);
    // Another network ends it in the same way.
    bench.network.send_replace(Connectivity::Offline);
    assert_eq!(bench.asked().await, [""; 0]);
    bench.look("in");
    assert_eq!(bench.asked().await, ["in"]);
}

#[tokio::test(start_paused = true)]
async fn it_ends_when_there_is_nothing_to_hear_or_nobody_to_tell() {
    let bench = Bench::new();
    bench.look("in");
    let silent = ProviderError::Unsupported("the script");
    bench.says.send(Err(silent)).unwrap();
    bench.task.await.unwrap();

    let bench = Bench::new();
    bench.look("in");
    drop(bench.heard);
    bench.says.send(Ok(Some(news("in")))).unwrap();
    bench.task.await.unwrap();

    let bench = Bench::new();
    bench.look("in");
    drop(bench.looked);
    bench.task.await.unwrap();
}
