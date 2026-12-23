//! What changed since the last time, at every level of what servers can do.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod common;

use std::collections::{BTreeMap, BTreeSet};

use common::{BARE, CONDSTORE, EVERYTHING, Fake, PLAIN, Trick, inbox, uid, uids, validity};
use my_mail_imap::{
    Connection, FolderChanges, FolderCheck, KnownFolder, ModSeq, SyncLevel, Uid, UidSet,
};
use proptest::prelude::*;

/// What a program that uses the client keeps of a folder.
#[derive(Default)]
struct Copy {
    flags: BTreeMap<u32, BTreeSet<&'static str>>,
    next: Option<Uid>,
    modseq: Option<ModSeq>,
}

const FLAGS: [&str; 2] = ["\\Seen", "\\Flagged"];

fn seen(flags: &my_mail_imap::Flags) -> BTreeSet<&'static str> {
    [(flags.seen, FLAGS[0]), (flags.flagged, FLAGS[1])]
        .into_iter()
        .filter_map(|(set, name)| set.then_some(name))
        .collect()
}

impl Copy {
    async fn check(&mut self, connection: &mut Connection) -> FolderChanges {
        let inbox = inbox();
        let uids: UidSet = self.flags.keys().copied().filter_map(Uid::new).collect();
        let check = connection
            .check_folder(KnownFolder {
                name: &inbox,
                validity: validity(7),
                uid_next: self.next,
                modseq: self.modseq,
                uids: &uids,
            })
            .await
            .unwrap();
        let FolderCheck::Changes(changes) = check else {
            panic!("numbered anew");
        };
        let folder = common::at(&inbox);
        self.flags
            .retain(|known, _| !changes.removed.contains(uid(*known)));
        for changed in &changes.flags {
            self.flags.insert(changed.uid.get(), seen(&changed.flags));
        }
        let mut left = changes.arrived.clone();
        while !left.is_empty() {
            let batch = connection.messages(folder, &left).await.unwrap();
            for message in batch.found {
                self.flags.insert(message.uid.get(), seen(&message.flags));
            }
            left = batch.left;
        }
        if !changes.flags_complete {
            let known: UidSet = self.flags.keys().copied().filter_map(Uid::new).collect();
            let all = connection.flags(folder, &known).await.unwrap();
            assert!(all.left.is_empty() && all.unreadable.is_empty());
            for changed in all.found {
                self.flags.insert(changed.uid.get(), seen(&changed.flags));
            }
            self.flags
                .retain(|known, _| !all.gone.contains(uid(*known)));
        }
        self.next = changes.folder.uid_next;
        self.modseq = changes.seen_up_to;
        *changes
    }
}

fn truth(fake: &Fake) -> BTreeMap<u32, BTreeSet<&'static str>> {
    fake.inbox(|inbox| {
        inbox
            .mails
            .iter()
            .map(|mail| {
                let flags = FLAGS.into_iter().filter(|flag| mail.flags.contains(*flag));
                (mail.uid, flags.collect())
            })
            .collect()
    })
}

#[tokio::test]
async fn every_level_finds_arrivals_removals_and_flags() {
    for (capabilities, level) in [
        (EVERYTHING, SyncLevel::QResync),
        (CONDSTORE, SyncLevel::CondStore),
        (PLAIN, SyncLevel::Plain),
        (BARE, SyncLevel::Plain),
    ] {
        let fake = Fake::with_mails(capabilities, 6);
        let mut connection = fake.connect().await;
        assert_eq!(connection.sync_level(), level);
        let mut copy = Copy::default();
        let first = copy.check(&mut connection).await;
        assert_eq!(first.arrived, uids(1..=6));
        assert_eq!(first.level, SyncLevel::Plain);
        assert_eq!(copy.flags, truth(&fake));

        fake.inbox(|inbox| {
            inbox.remove(2);
            inbox.remove(6);
            inbox.flag(3, "\\Seen", true);
            inbox.add(&common::mail(7));
            // Came and went between two looks.
            let short = inbox.add(&common::mail(8));
            inbox.remove(short);
        });
        let changes = copy.check(&mut connection).await;
        assert_eq!(changes.level, level);
        assert_eq!(
            (changes.arrived, changes.removed),
            (uids([7]), uids([2, 6]))
        );
        assert_eq!(changes.flags_complete, level != SyncLevel::Plain);
        if changes.flags_complete {
            assert_eq!(changes.flags.len(), 1);
        }
        assert_eq!(copy.flags, truth(&fake));

        // Nothing happened, and it costs one command where the server counts changes.
        let before = fake.state().commands.len();
        let changes = copy.check(&mut connection).await;
        assert!(changes.arrived.is_empty() && changes.removed.is_empty());
        assert_eq!(changes.flags, []);
        let asked = fake.state().commands.len() - before;
        assert!(
            asked == 1 || level == SyncLevel::Plain,
            "{level:?}: {asked}"
        );
    }
}

#[tokio::test]
async fn a_folder_numbered_anew_starts_over() {
    for capabilities in [EVERYTHING, PLAIN] {
        let fake = Fake::with_mails(capabilities, 3);
        let mut connection = fake.connect().await;
        let mut copy = Copy::default();
        copy.check(&mut connection).await;
        fake.inbox(|inbox| inbox.validity = 8);
        let inbox = inbox();
        let known = uids(1..=3);
        let check = connection
            .check_folder(KnownFolder {
                name: &inbox,
                validity: validity(7),
                uid_next: copy.next,
                modseq: copy.modseq,
                uids: &known,
            })
            .await
            .unwrap();
        assert!(matches!(check, FolderCheck::Renumbered(folder) if folder.validity == validity(8)));
    }
}

#[tokio::test]
async fn a_server_that_tells_wrong_is_checked_by_counting() {
    let fake = Fake::with_mails(EVERYTHING, 4);
    let mut connection = fake.connect().await;
    let mut copy = Copy::default();
    copy.check(&mut connection).await;
    // One is gone and one is new, and the server mentions neither.
    fake.inbox(|inbox| {
        inbox.remove(1);
        inbox.vanished.clear();
        let new = inbox.add(&common::mail(5));
        inbox.mails.last_mut().unwrap().modseq = 1;
        inbox.remove(2);
        assert_eq!(new, 5);
    });
    let changes = copy.check(&mut connection).await;
    assert_eq!(
        (changes.arrived, changes.removed),
        (uids([5]), uids([1, 2]))
    );
}

#[tokio::test]
async fn a_count_of_changes_that_went_back_is_not_believed() {
    let fake = Fake::with_mails(CONDSTORE, 4);
    let mut connection = fake.connect().await;
    let mut copy = Copy::default();
    copy.check(&mut connection).await;
    fake.inbox(|inbox| {
        inbox.flag(1, "\\Seen", true);
        inbox.modseq = 3;
    });
    let changes = copy.check(&mut connection).await;
    assert_eq!(changes.level, SyncLevel::Plain);
    assert!(!changes.flags_complete);
    assert_eq!(copy.flags, truth(&fake));
}

#[tokio::test]
async fn news_of_the_folder_that_was_open_before_are_not_mixed_in() {
    let fake = Fake::with_mails(EVERYTHING, 4);
    let mut connection = fake.connect().await;
    let mut copy = Copy::default();
    copy.check(&mut connection).await;
    connection.open(&common::named("Archive")).await.unwrap();
    fake.trick(
        "SELECT",
        Trick::First("* VANISHED 1:3\r\n* 9 FETCH (UID 4 FLAGS (\\Seen))\r\n".to_owned()),
    );
    let changes = copy.check(&mut connection).await;
    assert!(
        changes.removed.is_empty() && changes.flags.is_empty(),
        "{changes:?}"
    );
}

#[derive(Debug, Clone)]
enum Step {
    Add,
    Remove(usize),
    Flag(usize, bool, bool),
    Check,
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        2 => Just(Step::Add),
        2 => (0_usize..20).prop_map(Step::Remove),
        3 => (0_usize..20, any::<bool>(), any::<bool>()).prop_map(|(at, which, set)| Step::Flag(at, which, set)),
        2 => Just(Step::Check),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    /// Whatever another program does and whatever the server can do, the copy ends the same.
    #[test]
    fn a_copy_ends_like_the_server(steps in proptest::collection::vec(step(), 0..40)) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        for capabilities in [EVERYTHING, CONDSTORE, PLAIN, BARE] {
            runtime.block_on(async {
                let fake = Fake::with_mails(capabilities, 5);
                let mut connection = fake.connect().await;
                let mut copy = Copy::default();
                for step in &steps {
                    let pick = |at: usize| fake.inbox(|inbox| {
                        let uids = inbox.uids();
                        (!uids.is_empty()).then(|| uids[at % uids.len()])
                    });
                    match step {
                        Step::Add => { fake.inbox(|inbox| inbox.add(&common::mail(1))); }
                        Step::Remove(at) => if let Some(uid) = pick(*at) {
                            fake.inbox(|inbox| inbox.remove(uid));
                        },
                        Step::Flag(at, which, set) => if let Some(uid) = pick(*at) {
                            fake.inbox(|inbox| inbox.flag(uid, FLAGS[usize::from(*which)], *set));
                        },
                        Step::Check => {
                            copy.check(&mut connection).await;
                            assert_eq!(copy.flags, truth(&fake), "{capabilities}");
                        }
                    }
                }
                copy.check(&mut connection).await;
                assert_eq!(copy.flags, truth(&fake), "{capabilities}");
            });
        }
    }
}
