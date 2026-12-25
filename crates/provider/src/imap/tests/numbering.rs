//! The server numbers a folder anew at any moment: after every command there is, the numbers known until then mean nothing, or mean
//! another message. Nothing may be lost by that, and nothing taken for something else.

use my_mail_store::{Answer, DeletionResult, Send, Sent};
use proptest::prelude::*;

use super::acting::{deletion, id, there as numbers, to, who, work};
use super::common::{BARE, EVERYTHING, Trick, mail};
use super::keeping::{WAYS, copy, draft, file, name, placed, save, there};
use super::sent::{look, ours};
use super::*;
use crate::changes::Told;

/// Every way a move goes.
const MOVES: [&str; 4] = [
    EVERYTHING,
    "IMAP4rev1 MOVE",
    "IMAP4rev1 UIDPLUS CONDSTORE",
    BARE,
];

/// Gives the messages of a folder new numbers from `1 + shift` on, so that an old number is often another message's now.
fn renumber(fake: &Fake, folder: &str, shift: u32) {
    fake.folder(folder, |folder| {
        folder.validity += 1;
        folder.vanished.clear();
        folder.next = 1 + shift;
        for mail in &mut folder.mails {
            mail.uid = folder.next;
            folder.next += 1;
        }
    });
}

/// Does this, and numbers the folders anew once `after` more commands were answered. A connection that has one of them open is ended
/// by that. Whether it came to it is the second answer.
async fn renumbered_after<T>(
    (fake, mailbox): (&Fake, &ImapMailbox),
    folders: &[&'static str],
    shift: u32,
    after: usize,
    doing: impl Future<Output = T>,
) -> (T, bool) {
    let at = fake.state().commands.len() + after;
    let server = fake.clone();
    let folders = folders.to_vec();
    let watcher = tokio::spawn(async move {
        // The clock of these tests stands still while anybody has something to do.
        let mut turns = 0_u32;
        let mut rest = async || {
            turns += 1;
            if turns.is_multiple_of(500) {
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            } else {
                tokio::task::yield_now().await;
            }
        };
        while server.state().commands.len() < at {
            rest().await;
        }
        for folder in &folders {
            renumber(&server, folder, shift);
        }
        let is_open = {
            let state = server.state();
            let open = state.commands.iter().rfind(|one| one.starts_with("SELECT"));
            open.is_some_and(|open| folders.iter().any(|folder| open.contains(folder)))
        };
        if is_open {
            server.trick("UID ", Trick::Cut);
            while !server.state().commands[at..]
                .iter()
                .any(|one| one.starts_with("SELECT") || one.starts_with("UID "))
            {
                rest().await;
            }
            server.state().tricks.clear();
        }
    });
    let done = doing.await;
    let happened = fake.state().commands.len() >= at;
    if happened {
        // Also when it was the last command.
        while fake.folder("Archive", |folder| folder.validity) == 7
            && fake.folder("INBOX", |folder| folder.validity) == 7
            && fake.folder("Trash", |folder| folder.validity) == 7
        {
            tokio::task::yield_now().await;
        }
    }
    watcher.abort();
    fake.state().tricks.clear();
    // One that was not used since does not see the old numbering any longer either.
    mailbox.client().reset();
    (done, happened)
}

/// The message an id names now; `None` for an id of an earlier numbering, which names none.
fn named_by(fake: &Fake, folder: &str, id: &ServerId) -> Option<Vec<u8>> {
    let at = MessageAt::read(id).unwrap();
    fake.folder(folder, |folder| {
        (folder.validity == at.validity.get()).then(|| {
            let mail = folder.mails.iter().find(|mail| mail.uid == at.uid.get());
            mail.map(|mail| mail.raw.clone()).unwrap_or_default()
        })
    })
}

/// A folder with other mail around our draft, of which version 1 is there.
async fn with_draft(capabilities: &str) -> (Fake, ImapMailbox, ServerId, OwnCopy) {
    let (fake, mailbox, holder, old) = with_draft_and_paths(capabilities).await;
    (fake, mailbox, holder.token("Archive"), old)
}

async fn with_draft_and_paths(capabilities: &str) -> (Fake, ImapMailbox, Holder, OwnCopy) {
    let fake = Fake::new(capabilities);
    fake.folder("Archive", |folder| {
        for number in 1..=3 {
            folder.add(&mail(number));
        }
        folder.remove(1);
    });
    let (mailbox, holder, _) = ready(&fake).await;
    let folder = holder.token("Archive");
    let first = save(&mailbox, &folder, None, 1, false).await.unwrap();
    let old = copy(&placed(&first.new), 1);
    fake.folder("Archive", |folder| folder.add(&mail(4)));
    (fake, mailbox, holder, old)
}

/// The versions of our draft that are there; nobody else's mail may ever be missing.
fn versions(fake: &Fake) -> Vec<u32> {
    let all = there(fake);
    for number in 2..=4 {
        assert!(all.contains(&mail(number)), "a stranger's mail went");
    }
    (1..=9)
        .flat_map(|version| {
            let count = all.iter().filter(|raw| **raw == draft(version)).count();
            std::iter::repeat_n(version, count)
        })
        .collect()
}

#[tokio::test(start_paused = true)]
async fn the_same_draft_saved_again_is_never_the_old_one_to_remove() {
    for capabilities in WAYS {
        for (was_tried, shift) in [(false, 0), (false, 1), (true, 0), (true, 1)] {
            for after in 0.. {
                let context = format!("{capabilities}, {was_tried}, {shift}, {after}");
                let (fake, mailbox, folder, old) = with_draft(capabilities).await;
                let attempt = save(&mailbox, &folder, Some(&old), 1, was_tried);
                let (saved, happened) =
                    renumbered_after((&fake, &mailbox), &["Archive"], shift, after, attempt).await;
                assert_eq!(versions(&fake), [1], "{context}");
                if let Ok(saved) = saved {
                    // What whoever attempt it does with one that is still there.
                    if saved.old == OldDraft::Left {
                        mailbox.remove_draft(&old).await.unwrap();
                    }
                    assert_eq!(versions(&fake), [1], "{context}: {saved:?}");
                    assert_ne!(saved.old, OldDraft::Left, "{context}");
                    if let Some(raw) = named_by(&fake, "Archive", &placed(&saved.new)) {
                        assert_eq!(raw, draft(1), "{context}");
                    }
                }
                if !happened {
                    break;
                }
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_new_version_is_there_before_the_old_one_goes() {
    for capabilities in WAYS {
        for shift in [0, 1] {
            for after in 0.. {
                let context = format!("{capabilities}, {shift}, {after}");
                let (fake, mailbox, folder, old) = with_draft(capabilities).await;
                let attempt = save(&mailbox, &folder, Some(&old), 2, false);
                let (mut saved, happened) =
                    renumbered_after((&fake, &mailbox), &["Archive"], shift, after, attempt).await;
                assert!(!versions(&fake).is_empty(), "{context}: {saved:?}");
                for _ in 0..3 {
                    if matches!(&saved, Ok(saved) if matches!(saved.new, Kept::There(_))) {
                        break;
                    }
                    saved = save(&mailbox, &folder, Some(&old), 2, true).await;
                    assert!(!versions(&fake).is_empty(), "{context}: {saved:?}");
                }
                let saved = saved.unwrap();
                let new = copy(&placed(&saved.new), 2);
                if saved.old == OldDraft::Left {
                    assert_eq!(versions(&fake), [1, 2], "{context}");
                    let removed = mailbox.remove_old(&old, &new).await.unwrap();
                    assert_eq!(removed, OldDraft::Removed, "{context}");
                }
                assert_eq!(versions(&fake), [2], "{context}: {saved:?}");
                if !happened {
                    break;
                }
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn an_old_version_goes_only_beside_the_new_one() {
    for capabilities in WAYS {
        for after in 0.. {
            let (fake, mailbox, _, old) = with_draft(capabilities).await;
            let uid = fake.folder("Archive", |folder| folder.add(&draft(2)));
            let folder = MessageAt::read(&old.server_id).unwrap().folder;
            let new = copy(&id(&folder, uid), 2);
            let attempt = mailbox.remove_old(&old, &new);
            let (removed, happened) =
                renumbered_after((&fake, &mailbox), &["Archive"], 1, after, attempt).await;
            assert!(versions(&fake).contains(&2), "{capabilities}, {after}");
            if matches!(removed, Ok(OldDraft::Removed)) {
                assert_eq!(versions(&fake), [2]);
            } else {
                assert_eq!(versions(&fake), [1, 2]);
            }
            if !happened {
                break;
            }
        }
        // One message under two ids, and a new one that is gone.
        let (fake, mailbox, folder, old) = with_draft(capabilities).await;
        renumber(&fake, "Archive", 1);
        mailbox.client().reset();
        let uid = fake.folder("Archive", |folder| {
            let ours = folder.mails.iter().find(|mail| mail.raw == draft(1));
            ours.unwrap().uid
        });
        let same = copy(&format!("{folder}.8.{uid}").parse().unwrap(), 1);
        let said = mailbox.remove_old(&old, &same).await.unwrap();
        assert_eq!(said, OldDraft::Same);
        let gone = copy(&format!("{folder}.8.90").parse().unwrap(), 2);
        let said = mailbox.remove_old(&old, &gone).await.unwrap();
        assert_eq!(said, OldDraft::Left);
        assert_eq!(versions(&fake), [1]);
        // And one that is asked to go for itself goes.
        assert_eq!(mailbox.remove_draft(&old).await.unwrap(), OldDraft::Removed);
        assert_eq!(
            mailbox.remove_old(&same, &gone).await.unwrap(),
            OldDraft::Gone
        );
    }
}

// shadow: begin
#[tokio::test(start_paused = true)]
async fn a_draft_that_is_there_is_never_said_to_be_gone() {
    for capabilities in WAYS {
        for shift in [0, 1] {
            for after in 0.. {
                let context = format!("{capabilities}, {shift}, {after}");
                let (fake, mailbox, folder, old) = with_draft(capabilities).await;
                let asks = mailbox.is_there(&old);
                let (first, happened) =
                    renumbered_after((&fake, &mailbox), &["Archive"], shift, after, asks).await;
                let mut found = Vec::new();
                match first {
                    Ok(StillThere::There(copy)) => found.push(copy),
                    Ok(StillThere::Gone) => panic!("{context}"),
                    Ok(StillThere::CannotTell) | Err(_) => {}
                }
                let (fake_2, mailbox_2, folder_2, _) = with_draft(capabilities).await;
                let name = name(1);
                let looks = mailbox_2.find_own(&folder_2, &name, draft(1).len() as u64);
                let (look, happened_2) =
                    renumbered_after((&fake_2, &mailbox_2), &["Archive"], shift, after, looks)
                        .await;
                if let Ok(OwnLook::There(copy)) = look
                    && let Some(raw) = named_by(&fake_2, "Archive", &copy.server_id)
                {
                    assert_eq!(raw, draft(1), "{context}");
                }
                for copy in found {
                    if let Some(raw) = named_by(&fake, "Archive", &copy.server_id) {
                        assert_eq!(raw, draft(1), "{context}");
                    }
                }
                // Afterwards it is found under its number of now.
                let again = mailbox.is_there(&old).await.unwrap();
                let StillThere::There(copy) = again else {
                    panic!("{context}: {again:?}");
                };
                assert_eq!(named_by(&fake, "Archive", &copy.server_id), Some(draft(1)));
                let look = mailbox.find_own(&folder, &name, draft(1).len() as u64);
                assert_eq!(look.await.unwrap(), OwnLook::There(copy), "{context}");
                if !happened && !happened_2 {
                    break;
                }
            }
        }
    }
}

/// The server's search can be behind, so a draft it does not find in the new numbering is not a draft that is gone.
#[tokio::test(start_paused = true)]
async fn one_the_search_does_not_find_in_a_new_numbering_is_not_gone() {
    let (fake, mailbox, _, old) = with_draft(BARE).await;
    renumber(&fake, "Archive", 0);
    fake.folder("Archive", |folder| {
        // Beyond those that are looked at one by one.
        for number in 10..260 {
            folder.add(&mail(number));
        }
    });
    mailbox.client().reset();
    let behind = || Trick::Say("* SEARCH\r\n{tag} OK done\r\n".to_owned());
    fake.trick("HEADER Message-ID", behind());
    let said = mailbox.is_there(&old).await.unwrap();
    assert_eq!(said, StillThere::CannotTell);
    fake.trick("HEADER Message-ID", behind());
    let said = mailbox.remove_draft(&old).await.unwrap();
    assert_eq!(said, OldDraft::Unseen);
    let said = mailbox.remove_draft(&old).await.unwrap();
    assert_eq!(
        said,
        OldDraft::Removed,
        "it is found when the search is not behind any more"
    );
}
// shadow: end

#[tokio::test(start_paused = true)]
async fn a_copy_in_sent_is_put_there_once() {
    for capabilities in WAYS {
        for shift in [0, 1] {
            for after in 0.. {
                let context = format!("{capabilities}, {shift}, {after}");
                let fake = Fake::new(capabilities);
                fake.folder("Archive", |folder| {
                    folder.add(&mail(1));
                    folder.add(&mail(2));
                    folder.remove(1);
                });
                let (mailbox, holder, _) = ready(&fake).await;
                let folder = holder.token("Archive");
                let since = mailbox.position(&folder).await.unwrap();
                let files = file(&mailbox, &folder, false);
                let (mut kept, happened) =
                    renumbered_after((&fake, &mailbox), &["Archive"], shift, after, files).await;
                for _ in 0..3 {
                    if matches!(kept, Ok(Kept::There(_))) {
                        break;
                    }
                    kept = file(&mailbox, &folder, true).await;
                }
                let at = placed(&kept.unwrap());
                if let Some(raw) = named_by(&fake, "Archive", &at) {
                    assert_eq!(raw, draft(1), "{context}");
                }
                assert_eq!(there(&fake), [mail(2), draft(1)], "{context}");

                // The position from before says from where on it can be, in that numbering only.
                fake.folder("Archive", |folder| folder.add(&ours()));
                let looks = look(&mailbox, &folder, Some(since));
                let (look, happened_2) =
                    renumbered_after((&fake, &mailbox), &["Archive"], shift, after, looks).await;
                if let Ok(look) = look {
                    let SentLook::Copy(at) = look else {
                        panic!("{context}: {look:?}");
                    };
                    if let Some(raw) = named_by(&fake, "Archive", &at) {
                        assert_eq!(raw, ours(), "{context}");
                    }
                }
                if !happened && !happened_2 {
                    break;
                }
            }
        }
    }
}

/// Goes on with a move as the store does, until it is known where the message is.
async fn finish_the_move(
    mailbox: &ImapMailbox,
    archive: &ServerId,
    mut at: ServerId,
    mut results: Vec<Sent>,
) -> ServerId {
    for _ in 0..12 {
        match results.first() {
            Some(Sent::Moved(new)) => return new.clone(),
            Some(Sent::Done) => return at,
            _ => {}
        }
        // Without a clear answer it is asked for before anything is sent again.
        let asked = vec![(at.clone(), Some(who(1)))];
        if let Ok(answers) = mailbox.ask(asked).await
            && let Told::Is(Answer::There(message, _)) = &answers[0].1
        {
            at = message.server_id.clone();
            if MessageAt::read(&at).unwrap().folder == *archive {
                return at;
            }
        }
        let sent = mailbox.act(vec![work(&at, vec![to(archive)])]).await;
        results = sent.map_or_else(|_| Vec::new(), |sent| sent.report[0].1.clone());
    }
    panic!("it never came to an end");
}

#[tokio::test(start_paused = true)]
async fn a_moved_message_is_there_once() {
    let places: [&[&str]; 3] = [&["Archive"], &["INBOX"], &["INBOX", "Archive"]];
    for capabilities in MOVES {
        for folders in places {
            for shift in [0, 1] {
                for after in 0.. {
                    let context = format!("{capabilities}, {folders:?}, {shift}, {after}");
                    let fake = Fake::with_mails(capabilities, 3);
                    fake.folder("Archive", |folder| {
                        for number in 4..=7 {
                            folder.add(&mail(number));
                        }
                        folder.remove(1);
                        folder.remove(2);
                    });
                    let (mailbox, holder, inbox) = ready(&fake).await;
                    let archive = holder.token("Archive");
                    let first = id(&inbox, 1);
                    let moves = mailbox.act(vec![work(&first, vec![to(&archive)])]);
                    let (sent, happened) =
                        renumbered_after((&fake, &mailbox), folders, shift, after, moves).await;
                    let all = || [numbers(&fake, "INBOX"), numbers(&fake, "Archive")].concat();
                    assert!(all().contains(&1), "{context}: {sent:?}");
                    let results = sent.map_or_else(
                        |_| Vec::new(),
                        |mut sent| std::mem::take(&mut sent.report[0].1),
                    );
                    let at = finish_the_move(&mailbox, &archive, first, results).await;
                    if let Some(raw) = named_by(&fake, "Archive", &at) {
                        assert_eq!(raw, mail(1), "{context}");
                    }
                    assert_eq!(numbers(&fake, "INBOX"), [2, 3], "{context}");
                    assert_eq!(numbers(&fake, "Archive"), [6, 7, 1], "{context}");
                    if !happened {
                        break;
                    }
                }
            }
        }
    }
}

/// The copy was made and the original is still to go, when the copy gets another number, or somebody takes it away.
#[tokio::test(start_paused = true)]
async fn an_original_goes_only_when_its_copy_is_seen() {
    for capabilities in ["IMAP4rev1 UIDPLUS", BARE] {
        for (is_renumbered, is_removed) in [(true, false), (false, true), (true, true)] {
            for command in ["UID COPY", "UID STORE"] {
                let context = format!("{capabilities}, {is_renumbered}, {is_removed}, {command}");
                let fake = Fake::with_mails(capabilities, 2);
                fake.folder("Archive", |folder| {
                    for number in 3..=6 {
                        folder.add(&mail(number));
                    }
                    for uid in 1..=3 {
                        folder.remove(uid);
                    }
                });
                let (mailbox, holder, inbox) = ready(&fake).await;
                let archive = holder.token("Archive");
                let first = id(&inbox, 1);
                // The copy is made, and the answer is lost; or it came, and the mark on the original did not arrive.
                fake.trick(
                    command,
                    if command == "UID COPY" {
                        Trick::DoAndCut
                    } else {
                        Trick::Cut
                    },
                );
                mailbox
                    .act(vec![work(&first, vec![to(&archive)])])
                    .await
                    .unwrap();
                assert_eq!(numbers(&fake, "INBOX"), [1, 2], "{context}");
                assert_eq!(numbers(&fake, "Archive"), [6, 1], "{context}");
                if is_removed {
                    fake.folder("Archive", |folder| folder.remove(5));
                }
                if is_renumbered {
                    renumber(&fake, "Archive", 0);
                }
                mailbox.client().reset();
                let answers = mailbox.ask(vec![(first.clone(), Some(who(1)))]).await;
                let answers = answers.unwrap();
                let Told::Is(Answer::There(message, _)) = &answers[0].1 else {
                    panic!("{context}: {answers:?}");
                };
                if is_removed {
                    assert_eq!(message.server_id, first, "{context}");
                    assert_eq!(numbers(&fake, "INBOX"), [1, 2], "{context}");
                } else {
                    let at = format!("{archive}.8.2").parse().unwrap();
                    assert_eq!(message.server_id, at, "{context}");
                    assert_eq!(numbers(&fake, "INBOX"), [2], "{context}");
                }
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn only_what_was_chosen_is_changed_or_deleted() {
    for capabilities in MOVES {
        for shift in [0, 1] {
            for after in 0.. {
                let context = format!("{capabilities}, {shift}, {after}");
                let fake = Fake::new(capabilities);
                fake.folder("Trash", |bin| {
                    for number in 1..=4 {
                        bin.add(&mail(number));
                    }
                    bin.remove(1);
                });
                let (mailbox, holder, _) = ready(&fake).await;
                let bin = holder.token("Trash");
                let chosen = id(&bin, 3);
                let reads = mailbox.act(vec![work(&chosen, vec![Send::Read(true)])]);
                let (_, happened) =
                    renumbered_after((&fake, &mailbox), &["Trash"], shift, after, reads).await;
                let read: Vec<Vec<u8>> = fake.folder("Trash", |bin| {
                    let read = bin.mails.iter().filter(|one| one.flags.contains("\\Seen"));
                    read.map(|one| one.raw.clone()).collect()
                });
                assert!(read.iter().all(|raw| *raw == mail(3)), "{context}");

                let fake = Fake::new(capabilities);
                fake.folder("Trash", |bin| {
                    for number in 1..=4 {
                        bin.add(&mail(number));
                    }
                    bin.remove(1);
                });
                let (mailbox, holder, _) = ready(&fake).await;
                let bin = holder.token("Trash");
                let attempt = mailbox.delete_forever(vec![deletion(chosen, &bin, Some(&bin))]);
                let (deleted, happened_2) = Box::pin(renumbered_after(
                    (&fake, &mailbox),
                    &["Trash"],
                    shift,
                    after,
                    attempt,
                ))
                .await;
                let left = numbers(&fake, "Trash");
                assert!(left == [2, 3, 4] || left == [2, 4], "{context}: {left:?}");
                if deleted
                    .results
                    .iter()
                    .any(|(_, one)| *one == DeletionResult::Gone)
                {
                    assert_eq!(left, [2, 4], "{context}");
                }
                if !happened && !happened_2 {
                    break;
                }
            }
        }
    }
}

/// What somebody does with a draft, and after how many commands the folder is numbered anew.
#[derive(Debug, Clone)]
struct Step {
    deed: Deed,
    after: usize,
    shift: u32,
}

#[derive(Debug, Clone, Copy)]
enum Deed {
    SaveAgain,
    SaveNew,
    /// The number known is of a version before.
    ForgetTheNumber,
    Ask,
    StartAnew,
}

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let deed = prop_oneof![
        3 => Just(Deed::SaveAgain),
        4 => Just(Deed::SaveNew),
        1 => Just(Deed::ForgetTheNumber),
        2 => Just(Deed::Ask),
        1 => Just(Deed::StartAnew),
    ];
    let step =
        (deed, 0_usize..25, 0_u32..3).prop_map(|(deed, after, shift)| Step { deed, after, shift });
    prop::collection::vec(step, 1..8)
}

async fn play(capabilities: &str, steps: &[Step]) {
    let (fake, mut mailbox, paths, mut current) = with_draft_and_paths(capabilities).await;
    let folder = paths.token("Archive");
    let mut version = 1;
    let mut earlier = current.server_id.clone();
    for step in steps {
        let (after, shift) = (step.after, step.shift);
        match step.deed {
            Deed::SaveAgain | Deed::SaveNew => {
                if matches!(step.deed, Deed::SaveNew) {
                    version += 1;
                }
                let attempt = save(&mailbox, &folder, Some(&current), version, false);
                let (mut saved, _) =
                    renumbered_after((&fake, &mailbox), &["Archive"], shift, after, attempt).await;
                for _ in 0..4 {
                    let is_there = versions(&fake);
                    assert!(!is_there.is_empty(), "{steps:?}: {saved:?}");
                    if matches!(&saved, Ok(saved) if matches!(saved.new, Kept::There(_))) {
                        break;
                    }
                    saved = save(&mailbox, &folder, Some(&current), version, true).await;
                }
                let saved = saved.unwrap();
                let new = copy(&placed(&saved.new), version);
                assert!(versions(&fake).contains(&version), "{steps:?}: {saved:?}");
                if saved.old == OldDraft::Left {
                    let attempt = mailbox.remove_old(&current, &new);
                    let _ =
                        renumbered_after((&fake, &mailbox), &["Archive"], shift, after, attempt)
                            .await;
                    assert!(versions(&fake).contains(&version), "{steps:?}");
                    mailbox.remove_old(&current, &new).await.unwrap();
                }
                earlier = std::mem::replace(&mut current, new).server_id;
            }
            Deed::ForgetTheNumber => current.server_id = earlier.clone(),
            Deed::Ask => {
                // shadow: begin
                let asks = mailbox.is_there(&current);
                let (said, _) =
                    renumbered_after((&fake, &mailbox), &["Archive"], shift, after, asks).await;
                if let Ok(StillThere::There(copy)) = said {
                    current = copy;
                }
                // shadow: end
            }
            Deed::StartAnew => {
                mailbox = super::mailbox(&fake).await;
                mailbox.paths().renew(paths.paths.clone());
            }
        }
        assert!(versions(&fake).contains(&version), "{steps:?}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn whenever_a_folder_is_numbered_anew_our_draft_is_there(way in 0..WAYS.len(), steps in steps()) {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .build()
            .unwrap();
        runtime.block_on(play(WAYS[way], &steps));
    }
}
