//! Drafts that only this computer has, in the lists: the mail hub and the writing hub over one store, as in
//! the app.

use my_mail_model::{DraftId, MessageId, MessageSummary};
use my_mail_store::ServerCopy;

use super::*;
use crate::settings::Settings;
use crate::writing::{
    self, ComposeId, Content, Field, Start, WritingCommand, WritingConfig, WritingEvent,
};

/// The writing hub beside a [`Bench`].
struct Writing {
    inputs: mpsc::UnboundedSender<writing::Input>,
    events: Events,
    hub: JoinHandle<()>,
    _network: watch::Sender<Connectivity>,
    _settings: watch::Sender<Settings>,
}

const COMPOSE: ComposeId = ComposeId(1);

impl Writing {
    /// Without a network, so that nothing it writes reaches a server.
    fn offline(bench: &Bench) -> Self {
        let network = watch::Sender::new(Connectivity::Offline);
        let settings = watch::Sender::new(Settings::default());
        let (tx, rx) = mpsc::unbounded_channel();
        let opened = writing::open(writing::Parts {
            config: WritingConfig::default(),
            store: bench.store.clone(),
            clients: crate::mail::clients::Clients::new(bench.fake.config(), bench.store.clone()),
            mailboxes: bench.mailboxes.subscribe(),
            network: network.subscribe(),
            settings: settings.subscribe(),
            notify: None,
            mail: bench.inputs.clone(),
            reading: None,
            from_files: crate::reading::FromFiles::default(),
            copies: crate::reading::files::Copies::new(None),
            accounts: None,
            events: EventSink::new(tx),
            protects: None,
            opens: None,
            key_news: None,
            keys_say: None,
        });
        Self {
            inputs: opened.inputs,
            events: Events::new(rx),
            hub: tokio::spawn(opened.run),
            _network: network,
            _settings: settings,
        }
    }

    fn send(&self, command: WritingCommand) {
        self.inputs.send(writing::Input::Command(command)).unwrap();
    }

    async fn find<T>(&mut self, wanted: impl Fn(WritingEvent) -> Option<T>) -> T {
        let search = async {
            loop {
                let Event::Writing(event) = self.events.recv().await.unwrap() else {
                    continue;
                };
                if let Some(found) = wanted(event) {
                    return found;
                }
            }
        };
        tokio::time::timeout(PATIENCE, search)
            .await
            .expect("an event in time")
    }

    async fn open(&mut self, compose: ComposeId, start: Start) -> Content {
        self.send(WritingCommand::Open { compose, start });
        self.find(|event| match event {
            WritingEvent::Opened(content) if content.compose == compose => Some(*content),
            WritingEvent::NotOpened { problem, .. } => panic!("{problem:?}"),
            _ => None,
        })
        .await
    }

    async fn stop(self) {
        let (reply, done) = oneshot::channel();
        self.inputs.send(writing::Input::Shutdown(reply)).unwrap();
        tokio::time::timeout(PATIENCE, done).await.unwrap().unwrap();
        self.hub.await.unwrap();
    }
}

impl Bench {
    async fn rows(&mut self, list: ListId) -> Vec<MessageSummary> {
        let window = self.window(list, WindowStart::Offset(0), 100).await;
        let rows = window.unwrap().rows;
        rows.into_iter().map(|row| row.message).collect()
    }

    /// The rows once they are as wanted.
    async fn rows_when(
        &mut self,
        list: ListId,
        wanted: impl Fn(&[MessageSummary]) -> bool,
    ) -> Vec<MessageSummary> {
        let until = Instant::now() + PATIENCE;
        loop {
            let rows = self.rows(list).await;
            if wanted(&rows) {
                return rows;
            }
            assert!(Instant::now() < until, "the list stays as it is");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn drafts_told(&mut self, wanted: u32) {
        self.until(
            |event| matches!(event, MailEvent::Favourites(all) if all.counts.drafts == wanted),
        )
        .await;
    }
}

/// Writes a mail and closes its window; the draft that stays.
async fn written(writing: &mut Writing, words: &str) -> DraftId {
    writing.open(COMPOSE, Start::New { account: None }).await;
    writing.send(WritingCommand::SetSubject {
        compose: COMPOSE,
        subject: words.to_owned(),
    });
    for (field, text) in [
        (Field::To, "Ann Lee <ann@example.com>, nobody"),
        (Field::Cc, "carl@example.com"),
    ] {
        writing.send(WritingCommand::AddRecipients {
            compose: COMPOSE,
            field,
            text: text.to_owned(),
        });
    }
    writing.send(WritingCommand::Content {
        compose: COMPOSE,
        body: format!("<p>Hello <b>{words}</b></p>"),
        signature: None,
        quote: None,
    });
    writing.send(WritingCommand::Save { compose: COMPOSE });
    writing.send(WritingCommand::Close {
        compose: COMPOSE,
        lose: false,
    });
    writing
        .find(|event| match event {
            WritingEvent::Closed {
                how: writing::Closed::Kept { draft, .. },
                ..
            } => draft,
            _ => None,
        })
        .await
}

#[tokio::test]
async fn a_mail_written_offline_is_in_drafts_and_opens_again() {
    let mut bench = Bench::new(1, |mailbox| mailbox.fill("f-drafts", 1)).await;
    let account = bench.account(0);
    bench.synced(account).await;
    let drafts = bench.folder(account, "f-drafts").await;
    let list = bench.open_list(folder_view(drafts));
    assert_eq!(bench.rows(list).await.len(), 1);
    let mut writing = Writing::offline(&bench);
    let draft = written(&mut writing, "Offsite").await;
    let rows = bench
        .rows_when(list, |rows| rows.len() == 2 && rows[0].to_count == 1)
        .await;
    let row = &rows[0];
    assert_eq!(row.draft_here(), Some(draft));
    // The stored form of a draft is the writing hub's: this fails when its names change.
    assert_eq!(row.subject.as_str(), "Offsite");
    assert_eq!(row.preview.as_str(), "Hello Offsite");
    assert_eq!(row.to[0].address.as_str(), "ann@example.com");
    assert_eq!(rows[1].draft_here(), None);
    let content = writing.open(ComposeId(2), Start::Draft(draft)).await;
    assert!(content.body.contains("Offsite"));
    writing.stop().await;
    bench.stop().await;
}

#[tokio::test]
async fn an_answer_is_in_the_conversation_of_what_it_answers() {
    let fields = |answers: MessageId| {
        format!(
            r#"{{"subject":"Re","answers":{{"kind":"reply","account":"a","message":{},"server_id":"m"}}}}"#,
            answers.raw()
        )
    };
    let mut bench = Bench::new(1, |mailbox| {
        mailbox.add_message("asked", "f-inbox", 7);
    })
    .await;
    let account = bench.account(0);
    bench.synced(account).await;
    let inbox = bench.folder(account, "f-inbox").await;
    let list = bench.open_list(folder_view(inbox));
    let asked = bench.rows(list).await.remove(0);
    let new = my_mail_store::NewDraft {
        account,
        key: "k".to_owned(),
        fields: fields(asked.id),
        body: String::new(),
        server: None,
    };
    bench.store.add_draft(new).await.unwrap();
    let list = bench.open_list(ListView::new(ListScope::Drafts));
    let rows = bench.rows_when(list, |rows| rows.len() == 1).await;
    assert!(asked.conversation.is_some());
    assert_eq!(rows[0].conversation, asked.conversation);
    bench.stop().await;
}

#[tokio::test]
async fn the_open_list_hears_of_it_and_of_the_server_taking_it_over() {
    let mut bench = Bench::new(1, |_| {}).await;
    let account = bench.account(0);
    bench.synced(account).await;
    let list = bench.open_list(ListView::new(ListScope::Drafts));
    assert_eq!(bench.rows(list).await, []);
    let new = my_mail_store::NewDraft {
        account,
        key: "k".to_owned(),
        fields: r#"{"subject":"Offsite"}"#.to_owned(),
        body: String::new(),
        server: None,
    };
    let draft = bench.store.add_draft(new).await.unwrap();
    bench.drafts_told(1).await;
    let row = bench.rows(list).await.remove(0);
    assert_eq!(row.draft_here(), Some(draft));
    bench.fake.mailbox().add_message("s", "f-drafts", 7);
    let copy = ServerCopy {
        id: "s".parse().unwrap(),
        seen_at: None,
        seen: None,
    };
    bench.heard.clear();
    bench.store.draft_saved(draft, copy, Some(1)).await.unwrap();
    // It is named as changed, never as removed: a selection stays.
    let update = bench.named().await;
    let ListChange::Messages {
        added,
        changed,
        removed,
        ..
    } = update.change
    else {
        panic!("one message changed");
    };
    assert!(added.contains(&row.id) || changed.contains(&row.id));
    assert_eq!(removed, []);
    bench.refresh_after(|_| {}).await;
    bench.synced(account).await;
    let rows = bench.rows(list).await;
    assert_eq!((rows.len(), rows[0].id), (1, row.id));
    assert_eq!(rows[0].draft_here(), None);
    bench.stop().await;
}

#[tokio::test]
async fn what_was_not_listed_when_my_mail_ended_is_there_at_the_next_start() {
    let mut bench = Bench::new(1, |_| {}).await;
    let account = bench.account(0);
    bench.synced(account).await;
    let (reply, done) = oneshot::channel();
    bench.inputs.send(Input::Shutdown(reply)).unwrap();
    done.await.unwrap();
    let new = my_mail_store::NewDraft {
        account,
        key: "k".to_owned(),
        fields: "{}".to_owned(),
        body: "<p>Unlisted</p>".to_owned(),
        server: None,
    };
    bench.store.add_draft(new).await.unwrap();
    let (tx, rx) = mpsc::unbounded_channel();
    let graph = bench.fake.config();
    let network = watch::Sender::new(Connectivity::Unknown);
    let opened = crate::mail::open(
        MailConfig::default()
            .with_graph(graph.clone())
            .with_sync(on_demand()),
        crate::mail::clients::Clients::new(graph, bench.store.clone()),
        crate::mail::News::default(),
        bench.store.clone(),
        bench.mailboxes.subscribe(),
        network.subscribe(),
        EventSink::new(tx),
    );
    bench.inputs = opened.inputs;
    bench.events = Events::new(rx);
    bench.hub = tokio::spawn(opened.run);
    // In the first thing that is told.
    let told = bench
        .until(|event| matches!(event, MailEvent::Favourites(_)))
        .await;
    assert!(matches!(told, MailEvent::Favourites(all) if all.counts.drafts == 1));
    bench.stop().await;
}
