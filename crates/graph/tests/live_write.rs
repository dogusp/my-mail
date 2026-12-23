//! Live tests of actions, drafts, sending, attachments and settings against the real Microsoft
//! Graph with the test accounts (the `testing` skill). `#[ignore]`d, and run only with
//! `MY_MAIL_LIVE=1`:
//!
//! ```text
//! MY_MAIL_LIVE=1 cargo test -p my-mail-graph --test live_write -- --ignored --test-threads=1
//! ```
//!
//! Mail goes only from a test account to itself. Everything is named `my-mail live test …` and
//! deleted for good at the end; what a crashed run left is deleted first. The automatic replies are
//! set to what they were.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::print_stderr
)]

mod live_support;

use std::future::pending;
use std::io::Cursor;
use std::time::{Duration, Instant};

use live_support::{Live, PREFIX, Raw, client, live, session, unique};
use my_mail_auth::LiveTestSlot;
use my_mail_graph::{
    ActionOutcome, AnswerKind, AttachmentUpload, AutomaticReplies, AutomaticRepliesChange,
    BodyContent, CategoryColor, Draft, DraftKey, Erased, ErrorKind, FlagChange, FolderId,
    GraphClient, Importance, Inference, Mailbox, MessageAction, MessageId, MessageRecord,
    NewAttachment, OutsideAudience, ReplyPeriod, SEND_PATIENCE, SendState, WallTime,
    WellKnownFolder,
};
use my_mail_model::Timestamp;
use serde_json::json;

fn draft(subject: &str, to: Vec<Mailbox>) -> Draft {
    Draft {
        subject: subject.to_owned(),
        body: BodyContent::Html("<p>A test of my-mail.</p>".into()),
        to,
        cc: vec![],
        bcc: vec![],
        reply_to: vec![],
        importance: Importance::Normal,
        read_receipt: false,
    }
}

fn key() -> DraftKey {
    let mut random = [0; 16];
    getrandom::fill(&mut random).unwrap();
    DraftKey::new(random)
}

async fn fetch(graph: &GraphClient<Live>, id: &MessageId) -> MessageRecord {
    graph
        .fetch_message(id)
        .await
        .unwrap()
        .expect("the message exists")
}

/// Does one action and expects it done.
async fn does(graph: &GraphClient<Live>, id: &MessageId, action: MessageAction) -> ActionOutcome {
    let what = format!("{action:?}");
    let mut report = graph.act(&[(id.clone(), action)]).await;
    assert!(report.all_done(), "{what}: {report:?}");
    report.outcomes.remove(0)
}

fn soon() -> tokio::time::Instant {
    tokio::time::Instant::now() + Duration::from_secs(20)
}

/// Deletes a message for good, where it is.
async fn erase(graph: &GraphClient<Live>, id: &MessageId) {
    let folder = fetch(graph, id).await.folder_id.expect("it is in a folder");
    let erased = graph.delete_message_forever(id, &[folder], soon()).await;
    assert_eq!(erased.unwrap(), Erased::Done);
}

/// Deletes a folder for good, where it is; `false` when it is gone already.
async fn erase_folder(graph: &GraphClient<Live>, id: &FolderId) -> bool {
    let Some(folder) = graph.fetch_folder(id).await.unwrap() else {
        return false;
    };
    let way = [folder.parent_id.expect("it is in a folder")];
    let erased = graph.delete_folder_forever(id, &way, soon()).await;
    assert_eq!(erased.unwrap(), Erased::Done);
    true
}

/// Deletes `copy`, a message in `folder`, for good, after it was looked for in the wrong places.
async fn forever(
    slot: LiveTestSlot,
    raw: &Raw,
    graph: &GraphClient<Live>,
    copy: &MessageId,
    folder: &FolderId,
    inbox: &FolderId,
) {
    let there = std::slice::from_ref(folder);
    // What deleting for good assumes and Microsoft does not say (`deletion.rs`): an address through a
    // folder does not find what is in another one. Asked for as it is, and then by what rests on it.
    does(graph, copy, MessageAction::Move(inbox.clone().into())).await;
    let [old, new] = [folder, inbox].map(|folder| {
        let (folder, message) = (folder.as_str(), copy.as_str());
        format!("/me/mailFolders/{folder}/messages/{message}?$select=id")
    });
    assert_eq!(
        raw.status(&old).await,
        404,
        "{slot}: through the old folder"
    );
    assert_eq!(raw.status(&new).await, 200, "{slot}: through its folder");
    let elsewhere = graph.delete_message_forever(copy, there, soon()).await;
    assert_eq!(elsewhere.unwrap(), Erased::NotThere, "{slot}");
    assert_eq!(fetch(graph, copy).await.folder_id.as_ref(), Some(inbox));

    // Nor when it is the folder above that has gone from the one it was in, with the message in it.
    does(graph, copy, MessageAction::Move(folder.clone().into())).await;
    let place = graph.create_folder(None, &unique()).await.unwrap().id;
    graph
        .move_folder(folder, &place.clone().into())
        .await
        .unwrap();
    let [old, new] = [inbox, &place].map(|parent| {
        let (parent, folder) = (parent.as_str(), folder.as_str());
        format!("/me/mailFolders/{parent}/childFolders/{folder}?$select=id")
    });
    assert_eq!(
        raw.status(&old).await,
        404,
        "{slot}: through the old parent"
    );
    assert_eq!(raw.status(&new).await, 200, "{slot}: through its parent");
    let way = [folder.clone(), inbox.clone()];
    let elsewhere = graph.delete_message_forever(copy, &way, soon()).await;
    assert_eq!(elsewhere.unwrap(), Erased::NotThere, "{slot}");
    fetch(graph, copy).await;
    graph
        .move_folder(folder, &inbox.clone().into())
        .await
        .unwrap();
    assert!(erase_folder(graph, &place).await, "{slot}");

    erase(graph, copy).await;
    assert!(graph.fetch_message(copy).await.unwrap().is_none(), "{slot}");
    let again = graph.delete_message_forever(copy, there, soon()).await;
    assert_eq!(again.unwrap(), Erased::NotThere, "{slot}");
}

/// Every action on a draft of the run's own.
async fn actions(slot: LiveTestSlot) {
    let tokens = session(slot).await;
    let raw = Raw::new(tokens.clone());
    raw.delete_leftover_folders().await;
    raw.delete_leftover_drafts().await;
    let graph = client(&tokens, 50);

    let name = unique();
    let inbox = graph
        .well_known_folder(WellKnownFolder::Inbox)
        .await
        .unwrap()
        .unwrap();
    let folder = graph.create_folder(Some(&inbox), &name).await.unwrap();
    let taken = graph.create_folder(Some(&inbox), &name).await.unwrap_err();
    assert_eq!(taken.kind(), ErrorKind::AlreadyExists, "{slot}: {taken}");

    let mut ids = Vec::new();
    for _ in 0..3 {
        let key = key();
        let saved = graph
            .create_draft(&key, &draft(&name, vec![]))
            .await
            .unwrap();
        // The key finds the draft, which a lost answer depends on.
        let found = graph.find_draft(&key).await.unwrap().expect("found by key");
        assert_eq!(found.message.id, saved.message.id, "{slot}");
        ids.push(saved.message.id);
    }
    let first = ids[0].clone();

    // The ids stay when messages move, and moving again to the same folder does no harm.
    for _ in 0..2 {
        let report = graph
            .act_on_all(&ids, &MessageAction::Move(folder.id.clone().into()))
            .await;
        assert!(report.all_done(), "{slot}: {report:?}");
    }
    for id in &ids {
        assert_eq!(
            fetch(&graph, id).await.folder_id.as_ref(),
            Some(&folder.id),
            "{slot}"
        );
    }

    let day = |day| WallTime::midnight((2030, 1, day), "UTC").unwrap();
    for action in [
        MessageAction::SetRead(false),
        MessageAction::SetFlag(FlagChange::FlagUntil {
            start: day(2),
            due: day(3),
        }),
        MessageAction::SetImportance(Importance::High),
        MessageAction::SetCategories(vec![name.clone()]),
        MessageAction::SetInference(Inference::Other),
    ] {
        does(&graph, &first, action).await;
    }
    let changed = fetch(&graph, &first).await;
    assert!(!changed.is_read, "{slot}");
    assert_eq!(changed.importance, Importance::High, "{slot}");
    assert_eq!(
        changed.categories.as_slice(),
        std::slice::from_ref(&name),
        "{slot}"
    );
    does(&graph, &first, MessageAction::SetFlag(FlagChange::Complete)).await;
    does(&graph, &first, MessageAction::SetFlag(FlagChange::Clear)).await;

    let marked = graph
        .mark_all_read(
            &folder.id,
            Timestamp::from_unix_millis(Timestamp::now().unix_millis() + 60_000),
        )
        .await;
    assert!(
        marked.stopped.is_none() && marked.failed.is_empty(),
        "{slot}: {marked:?}"
    );
    assert!(fetch(&graph, &first).await.is_read, "{slot}");

    let ActionOutcome::Copied(Some(copy)) = does(
        &graph,
        &first,
        MessageAction::Copy(folder.id.clone().into()),
    )
    .await
    else {
        panic!("{slot}: the copy has no id")
    };
    assert_ne!(copy, first, "{slot}");
    forever(slot, &raw, &graph, &copy, &folder.id, &inbox).await;

    folders(slot, &graph, &folder.id, &name).await;
    late_mail(slot, &raw, &graph).await;
}

/// Renames, deletes and deletes for good, with a name that is taken in Deleted Items.
async fn folders(slot: LiveTestSlot, graph: &GraphClient<Live>, folder: &FolderId, name: &str) {
    let renamed = graph
        .rename_folder(folder, &format!("{name} b"))
        .await
        .unwrap();
    assert_eq!(&renamed.id, folder, "{slot}");
    let twin = graph
        .create_folder(None, &format!("{name} b"))
        .await
        .unwrap();
    graph
        .move_folder(folder, &WellKnownFolder::Root.into())
        .await
        .expect_err("the name is taken there");
    let deleted = graph.delete_folder(&twin.id).await.unwrap();
    let second = graph.delete_folder(folder).await.unwrap();
    assert_eq!(second.parent_id, deleted.parent_id, "{slot}");
    assert_ne!(second.display_name, deleted.display_name, "{slot}");
    for id in [&twin.id, folder] {
        assert!(erase_folder(graph, id).await, "{slot}");
        assert!(!erase_folder(graph, id).await, "{slot}: it is gone");
    }
}

/// Mail that comes into an empty folder in Deleted Items at the last moment. What is assumed (`deletion.rs`):
/// a plain `DELETE` takes the folder away for good, and what is in it to where Outlook recovers it from.
async fn late_mail(slot: LiveTestSlot, raw: &Raw, graph: &GraphClient<Live>) {
    let name = unique();
    let made = graph.create_folder(None, &name).await.unwrap();
    let folder = graph.delete_folder(&made.id).await.unwrap();
    let late = graph
        .create_draft(&key(), &draft(&name, vec![]))
        .await
        .unwrap()
        .message
        .id;
    let into = MessageAction::Move(folder.id.clone().into());
    does(graph, &late, into).await;
    assert!(erase_folder(graph, &folder.id).await, "{slot}");
    let bin = graph
        .well_known_folder(WellKnownFolder::DeletedItems)
        .await
        .unwrap()
        .unwrap();
    for place in [bin.as_str(), "msgfolderroot"] {
        let children = raw
            .get(&format!(
                "/me/mailFolders/{place}/childFolders?includeHiddenFolders=true&$select=displayName&$top=250"
            ))
            .await;
        let mut children = children["value"].as_array().unwrap().iter();
        assert!(
            !children.any(|folder| folder["displayName"] == name.as_str()),
            "{slot}: the folder is still in {place}"
        );
    }
    let recoverable = raw
        .get(&format!(
            "/me/mailFolders/recoverableitemsdeletions/messages?$select=id,subject&$filter=subject eq '{name}'"
        ))
        .await;
    let found = recoverable["value"].as_array().unwrap();
    assert_eq!(found.len(), 1, "{slot}: the late message can be recovered");
    let id = found[0]["id"].as_str().unwrap();
    raw.post(&format!("/me/messages/{id}/permanentDelete"), json!({}))
        .await;
}

/// A draft with a small, an inline and a large attachment, sent to the account itself.
async fn writing(slot: LiveTestSlot) {
    let tokens = session(slot).await;
    let raw = Raw::new(tokens.clone());
    raw.delete_leftover_drafts().await;
    let graph = client(&tokens, 50);
    let me = raw.get("/me?$select=mail,userPrincipalName").await;
    let address = me["mail"]
        .as_str()
        .or_else(|| me["userPrincipalName"].as_str())
        .unwrap();
    let myself = Mailbox {
        name: "my-mail test".into(),
        address: address.to_owned(),
    };

    let subject = unique();
    let mut text = draft(&subject, vec![myself]);
    let id = graph.create_draft(&key(), &text).await.unwrap().message.id;
    text.body = BodyContent::Html("<p>Changed. <img src=\"cid:dot@my-mail\"></p>".into());
    graph.update_draft(&id, &text).await.unwrap();

    let large = 3_500_000;
    for (name, size, content_id) in [
        ("small.txt", 10, None),
        ("dot.png", 20, Some("dot@my-mail".to_owned())),
        ("large.bin", large, None),
    ] {
        let mut upload = AttachmentUpload::new(
            id.clone(),
            NewAttachment {
                name: name.into(),
                media_type: None,
                size: u64::try_from(size).unwrap(),
                content_id,
            },
        )
        .unwrap();
        let made = graph
            .attach(
                &mut upload,
                &mut Cursor::new(vec![b'x'; size]),
                |_| {},
                pending(),
            )
            .await
            .unwrap();
        assert!(made.is_some(), "{slot}: {name} has no id in the answer");
    }
    let attached = graph.attachments(&id).await.unwrap();
    assert_eq!(attached.len(), 3, "{slot}");

    // Cancelled after the first range: nothing stays behind.
    let mut upload = AttachmentUpload::new(
        id.clone(),
        NewAttachment {
            name: "cancelled.bin".into(),
            media_type: None,
            size: u64::try_from(large).unwrap(),
            content_id: None,
        },
    )
    .unwrap();
    let cancel = tokio::sync::Notify::new();
    let cancelled = graph
        .attach(
            &mut upload,
            &mut Cursor::new(vec![b'x'; large]),
            |_| cancel.notify_one(),
            cancel.notified(),
        )
        .await
        .unwrap_err();
    assert_eq!(cancelled.kind(), ErrorKind::Cancelled, "{slot}");
    assert_eq!(graph.attachments(&id).await.unwrap().len(), 3, "{slot}");

    assert_eq!(graph.send_state(&id).await.unwrap(), SendState::StillDraft);
    graph.send_draft(&id, soon()).await.unwrap();
    assert_eq!(
        graph.settle_send(&id, SEND_PATIENCE).await.unwrap(),
        SendState::Sent,
        "{slot}: the sent message is found under the draft's id"
    );
    let again = graph.send_draft(&id, soon()).await;
    assert!(again.is_err(), "{slot}: a sent message was sent again");

    answers(slot, &raw, &graph, &subject).await;
    erase(&graph, &id).await;
}

/// Waits for the mail in the Inbox and answers it with drafts that are not sent.
async fn answers(slot: LiveTestSlot, raw: &Raw, graph: &GraphClient<Live>, subject: &str) {
    let started = Instant::now();
    let arrived = loop {
        let inbox = raw
            .get("/me/mailFolders/inbox/messages?$select=id,subject&$top=50")
            .await;
        let mut mine = inbox["value"].as_array().unwrap().iter();
        if let Some(message) = mine.find(|message| message["subject"] == subject) {
            break MessageId::from_stored(message["id"].as_str().unwrap()).unwrap();
        }
        assert!(
            started.elapsed() < Duration::from_mins(3),
            "{slot}: the mail did not arrive"
        );
        tokio::time::sleep(Duration::from_secs(5)).await;
    };
    assert_eq!(
        graph.attachments(&arrived).await.unwrap().len(),
        3,
        "{slot}"
    );
    for kind in [AnswerKind::Reply, AnswerKind::ReplyAll, AnswerKind::Forward] {
        let answer = graph.create_answer(&arrived, kind).await.unwrap();
        assert!(answer.message.is_draft, "{slot}: {kind:?}");
        assert!(
            matches!(&answer.body.content, BodyContent::Html(html) if html.contains("Changed.")),
            "{slot}: {kind:?} quotes the original"
        );
        graph.discard_draft(&answer.message.id).await.unwrap();
        erase(graph, &answer.message.id).await;
    }
    erase(graph, &arrived).await;
}

/// The category list, a sender's instruction and the automatic replies.
async fn settings(slot: LiveTestSlot) {
    let tokens = session(slot).await;
    let raw = Raw::new(tokens.clone());
    let graph = client(&tokens, 50);
    for category in graph.categories().await.unwrap() {
        if category.name.starts_with(PREFIX) {
            graph.delete_category(&category.id).await.unwrap();
        }
    }
    let blue = CategoryColor::preset(7).unwrap();
    let made = graph.create_category(&unique(), blue).await.unwrap();
    assert_eq!(made.color, blue, "{slot}");
    let plain = graph
        .recolor_category(&made.id, CategoryColor::NONE)
        .await
        .unwrap();
    assert_eq!(plain.color, CategoryColor::NONE, "{slot}");
    graph.delete_category(&made.id).await.unwrap();

    let sender = Mailbox {
        name: PREFIX.into(),
        address: "my-mail-live-test@example.com".into(),
    };
    let first = graph
        .set_sender_inference(&sender, Inference::Other)
        .await
        .unwrap();
    let second = graph
        .set_sender_inference(&sender, Inference::Focused)
        .await
        .unwrap();
    assert_eq!(first.id, second.id, "{slot}: setting it again changes it");
    let known = graph.sender_inferences().await.unwrap();
    assert!(known.contains(&second), "{slot}");
    graph.forget_sender_inference(&second.id).await.unwrap();

    // Far in the future, so that nobody is answered; then as it was.
    let before = raw.get("/me/mailboxSettings/automaticRepliesSetting").await;
    let wanted = AutomaticReplies {
        period: ReplyPeriod::Between {
            start: WallTime::new((2035, 1, 1), (9, 0, 0), "UTC").unwrap(),
            end: WallTime::new((2035, 1, 2), (9, 0, 0), "UTC").unwrap(),
        },
        outside: OutsideAudience::Nobody,
        inside_reply: "<p>my-mail live test</p>".into(),
        outside_reply: String::new(),
    };
    let set = graph.change_automatic_replies(&wanted.clone().into()).await;
    let read = graph.automatic_replies().await;
    // A part alone: the documentation says that the others stay, and shows all of them in the answer.
    let later = ReplyPeriod::Between {
        start: WallTime::new((2035, 2, 1), (9, 0, 0), "UTC").unwrap(),
        end: WallTime::new((2035, 2, 2), (9, 0, 0), "UTC").unwrap(),
    };
    let parts = [
        AutomaticRepliesChange {
            period: Some(ReplyPeriod::Off),
            ..AutomaticRepliesChange::default()
        },
        AutomaticRepliesChange {
            period: Some(later),
            ..AutomaticRepliesChange::default()
        },
        AutomaticRepliesChange {
            outside_reply: Some("<p>my-mail live test, outside</p>".into()),
            ..AutomaticRepliesChange::default()
        },
    ];
    let mut after = Vec::new();
    for part in parts {
        let answer = graph.change_automatic_replies(&part).await;
        after.push((part, answer, graph.automatic_replies().await));
    }
    let mut back = before;
    back.as_object_mut()
        .unwrap()
        .retain(|name, _| !name.starts_with('@'));
    raw.patch(
        "/me/mailboxSettings",
        json!({ "automaticRepliesSetting": back }),
    )
    .await;
    assert_eq!(set.unwrap().period, wanted.period, "{slot}");
    let read = read.unwrap();
    assert_eq!(read.period, wanted.period, "{slot}");
    assert!(read.inside_reply.contains("my-mail live test"), "{slot}");
    let mut expected = read;
    for (part, answer, stored) in after {
        if let Some(period) = &part.period {
            expected.period = period.clone();
        }
        let stored = stored.unwrap();
        if part.outside_reply.is_some() {
            assert!(stored.outside_reply.contains("outside"), "{slot}");
            expected.outside_reply.clone_from(&stored.outside_reply);
        }
        assert_eq!(stored, expected, "{slot}: {part:?} changed something else");
        assert_eq!(
            answer.unwrap(),
            stored,
            "{slot}: {part:?} has all in its answer"
        );
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the work test account (live-sign-in work)"]
async fn live_actions_work() {
    if live() {
        actions(LiveTestSlot::Work).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the personal test account (live-sign-in personal)"]
async fn live_actions_personal() {
    if live() {
        actions(LiveTestSlot::Personal).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the work test account (live-sign-in work)"]
async fn live_writing_work() {
    if live() {
        writing(LiveTestSlot::Work).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the personal test account (live-sign-in personal)"]
async fn live_writing_personal() {
    if live() {
        writing(LiveTestSlot::Personal).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the work test account (live-sign-in work)"]
async fn live_settings_work() {
    if live() {
        settings(LiveTestSlot::Work).await;
    }
}

#[tokio::test]
#[ignore = "live: needs MY_MAIL_LIVE=1 and the personal test account (live-sign-in personal)"]
async fn live_settings_personal() {
    if live() {
        settings(LiveTestSlot::Personal).await;
    }
}
