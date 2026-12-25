//! What the user does to messages: it is done once, whatever is lost on the way.

use my_mail_model::{
    CategoryName, Classification, FailureReason, FlagStatus, InternetId, MessageId, Whereabouts,
};
use my_mail_store::{Answer, DeletionResult, DeletionWork, MessageWork, SeenIn, Send, Sent};

use super::common::{BARE, CONDSTORE, EVERYTHING, Folder as Box_, PLAIN, Trick, mail};
use super::pages::dice_of;
use super::*;
use crate::changes::Told;
use crate::error::ErrorKind;

/// Every way a move goes: with `MOVE` and the new numbers, without the numbers, by a copy, and by a copy without the numbers.
const WAYS: [&str; 4] = [
    EVERYTHING,
    "IMAP4rev1 MOVE",
    "IMAP4rev1 UIDPLUS CONDSTORE",
    BARE,
];

pub(super) fn work(server_id: &ServerId, sends: Vec<Send>) -> MessageWork {
    MessageWork {
        message: MessageId::from_raw(1).unwrap(),
        server_id: server_id.clone(),
        sends,
    }
}

pub(super) fn to(folder: &ServerId) -> Send {
    Send::Move {
        folder: FolderId::from_raw(1).unwrap(),
        server_id: folder.clone(),
        places: None,
    }
}

fn flag(on: bool) -> Send {
    Send::Flag {
        status: if on {
            FlagStatus::Flagged
        } else {
            FlagStatus::NotFlagged
        },
        dates: None,
        clear_first: false,
    }
}

fn names(names: &[&str]) -> Vec<CategoryName> {
    names
        .iter()
        .map(|name| CategoryName::new(name).unwrap())
        .collect()
}

/// The message had the categories `old` and is to have `new`.
fn instead_of(old: &[&str], new: &[&str]) -> Send {
    Send::Categories {
        add: names(new),
        remove: names(old),
        all: names(new),
    }
}

pub(super) fn id(folder: &ServerId, uid: u32) -> ServerId {
    format!("{folder}.7.{uid}").parse().unwrap()
}

/// What the store knows of a message.
pub(super) fn who(number: u32) -> Identity {
    Identity {
        internet_id: InternetId::new(&format!("<m{number}@example.org>")).unwrap(),
        // 1 March 2026, 10:00, as the scripted server has it.
        received_at: my_mail_model::Timestamp::from_unix_millis(1_772_359_200_000),
        size: mail(number).len() as u64,
    }
}

/// The numbers of the messages in a folder, but for those marked as deleted.
pub(super) fn there(fake: &Fake, folder: &str) -> Vec<u32> {
    fake.folder(folder, |folder| {
        folder
            .mails
            .iter()
            .filter(|mail| !mail.flags.contains("\\Deleted"))
            .map(|mail| number(&mail.raw))
            .collect()
    })
}

fn number(raw: &[u8]) -> u32 {
    let text = std::str::from_utf8(raw).unwrap();
    let (_, rest) = text.split_once("<m").unwrap();
    rest.split_once('@').unwrap().0.parse().unwrap()
}

async fn only(mailbox: &ImapMailbox, work: MessageWork) -> Vec<Sent> {
    let sent = mailbox.act(vec![work]).await.unwrap();
    assert!(sent.stopped.is_none(), "{sent:?}");
    sent.report.into_iter().next().unwrap().1
}

#[tokio::test(start_paused = true)]
async fn a_message_gets_what_the_user_gave_it() {
    for capabilities in WAYS {
        let fake = Fake::with_mails(capabilities, 3);
        fake.inbox(|inbox| {
            for flag in ["Past", "Kept", "$Forwarded", "$label2"] {
                inbox.flag(2, flag, true);
            }
        });
        let (mailbox, holder, inbox) = ready(&fake).await;
        let archive = holder.token("Archive");
        let sends = vec![
            Send::Read(true),
            flag(true),
            instead_of(&["Past"], &["Kept", "Follow up"]),
            to(&archive),
        ];
        let results = only(&mailbox, work(&id(&inbox, 2), sends)).await;
        assert_eq!(results[..3], [Sent::Done, Sent::Done, Sent::Done]);
        assert_eq!(results[3], Sent::Moved(id(&archive, 1)));
        assert_eq!(there(&fake, "INBOX"), [1, 3]);
        let flags = fake.folder("Archive", |folder| folder.mails[0].flags.clone());
        let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
        // The mark of another program stays.
        assert_eq!(
            flags,
            ["$Forwarded", "Follow_up", "Kept", "\\Flagged", "\\Seen"]
        );
        // And back.
        let sends = vec![
            Send::Read(false),
            flag(false),
            instead_of(&["Kept", "Follow up"], &[]),
            to(&inbox),
        ];
        only(&mailbox, work(&id(&archive, 1), sends)).await;
        let flags = fake.inbox(|inbox| inbox.mails.last().unwrap().flags.clone());
        assert_eq!(flags.into_iter().collect::<Vec<_>>(), ["$Forwarded"]);
        assert_eq!(there(&fake, "INBOX"), [1, 3, 2]);
    }
}

#[tokio::test(start_paused = true)]
async fn what_such_a_server_cannot_do_is_refused_alone() {
    let fake = Fake::with_mails(PLAIN, 1);
    let (mailbox, _, inbox) = ready(&fake).await;
    let sends = vec![Send::Focus(Classification::Other), Send::Read(true)];
    let results = only(&mailbox, work(&id(&inbox, 1), sends)).await;
    assert!(matches!(
        results[..],
        [Sent::Refused(FailureReason::Refused, _), Sent::Done]
    ));
}

/// One message as the user wants it, and as it is believed to be.
struct Row {
    id: ServerId,
    number: u32,
    wanted: Facts,
    has: Facts,
    unsure: bool,
}

#[derive(Clone, PartialEq, Debug)]
struct Facts {
    read: bool,
    flagged: bool,
    categories: Vec<CategoryName>,
    folder: ServerId,
}

impl Row {
    /// What is left to do.
    fn sends(&self) -> Vec<Send> {
        let (wanted, has) = (&self.wanted, &self.has);
        let mut sends = Vec::new();
        if wanted.read != has.read {
            sends.push(Send::Read(wanted.read));
        }
        if wanted.flagged != has.flagged {
            sends.push(flag(wanted.flagged));
        }
        if wanted.categories != has.categories {
            let without = |these: &[CategoryName], those: &[CategoryName]| {
                let left = these.iter().filter(|name| !those.contains(name));
                left.cloned().collect()
            };
            sends.push(Send::Categories {
                add: without(&wanted.categories, &has.categories),
                remove: without(&has.categories, &wanted.categories),
                all: wanted.categories.clone(),
            });
        }
        if wanted.folder != has.folder {
            sends.push(to(&wanted.folder));
        }
        sends
    }

    fn learn(&mut self, answer: Told) {
        match answer {
            Told::Is(Answer::There(message, Whereabouts::Folder(folder))) => {
                self.id = message.server_id;
                self.has = Facts {
                    read: message.read,
                    flagged: message.flag == FlagStatus::Flagged,
                    categories: message.categories,
                    folder,
                };
                self.unsure = false;
            }
            Told::NotFound | Told::Nothing => {}
            other @ Told::Is(_) => panic!("message {} is {other:?}", self.number),
        }
    }

    fn report(&mut self, sends: &[Send], results: Vec<Sent>) {
        for (send, result) in sends.iter().zip(results) {
            match result {
                Sent::Unknown | Sent::Failing => {
                    self.unsure = true;
                    continue;
                }
                Sent::Refused(..) => panic!("message {} was {result:?}", self.number),
                Sent::Moved(id) => self.id = id,
                Sent::Done => {}
            }
            match send {
                Send::Read(read) => self.has.read = *read,
                Send::Flag { status, .. } => {
                    self.has.flagged = *status == FlagStatus::Flagged;
                }
                Send::Categories { all: names, .. } => self.has.categories.clone_from(names),
                Send::Move { server_id, .. } => {
                    self.has.folder = server_id.clone();
                    // Moved, and nobody told the new number: the engine would get it with the sync.
                    if MessageAt::read(&self.id).unwrap().folder != *server_id {
                        self.unsure = true;
                    }
                }
                Send::Focus(_) => {}
            }
        }
    }
}

/// The user changes his mind, and something is about to go wrong.
fn disturb(
    fake: &Fake,
    rows: &mut [Row],
    folders: &[ServerId; 3],
    dice: &mut impl FnMut(u32) -> u32,
) {
    for row in rows {
        match dice(12) {
            0 => row.wanted.read = dice(2) == 0,
            1 => row.wanted.flagged = dice(2) == 0,
            2 => row.wanted.categories = names(&["Follow up"][..dice(2) as usize]),
            3 | 4 => row.wanted.folder = folders[dice(3) as usize].clone(),
            _ => {}
        }
    }
    let trick = match dice(4) {
        0 => Trick::DoAndCut,
        1 => Trick::Cut,
        2 => Trick::Say("{tag} NO [INUSE] later\r\n".to_owned()),
        _ => return,
    };
    let commands = [
        "UID STORE",
        "UID MOVE",
        "UID COPY",
        "UID EXPUNGE",
        "UID FETCH",
        "UID SEARCH",
        "STATUS",
        "SELECT",
    ];
    fake.trick(commands[dice(8) as usize], trick);
}

/// The user does things, the network breaks at every command there is, answers are lost, commands are refused halfway. In the end
/// everything is as the user wanted it, and every message is there once.
#[tokio::test(start_paused = true)]
async fn whatever_is_lost_everything_is_done_once() {
    for (way, capabilities) in (0_u64..).zip(WAYS) {
        for seed in 0..40_u64 {
            let mut dice = dice_of(1_000 * (way + 1) + seed);
            let fake = Fake::with_mails(capabilities, 8);
            let (mailbox, holder, inbox) = ready(&fake).await;
            let folders = [
                inbox.clone(),
                holder.token("Archive"),
                holder.token("Trash"),
            ];
            let first = Facts {
                read: false,
                flagged: false,
                categories: Vec::new(),
                folder: inbox.clone(),
            };
            let mut rows: Vec<Row> = (1..=8)
                .map(|number| Row {
                    id: id(&inbox, number),
                    number,
                    wanted: first.clone(),
                    has: first.clone(),
                    unsure: false,
                })
                .collect();
            for round in 0..60 {
                if round < 30 {
                    disturb(&fake, &mut rows, &folders, &mut dice);
                } else {
                    fake.state().tricks.clear();
                }
                let unsure: Vec<(ServerId, Option<Identity>)> = rows
                    .iter()
                    .filter(|row| row.unsure)
                    .map(|row| (row.id.clone(), Some(who(row.number))))
                    .collect();
                if !unsure.is_empty() {
                    if let Ok(answers) = mailbox.ask(unsure).await {
                        for (id, answer) in answers {
                            rows.iter_mut()
                                .find(|row| row.id == id)
                                .unwrap()
                                .learn(answer);
                        }
                    }
                    continue;
                }
                let work: Vec<MessageWork> = rows
                    .iter()
                    .map(|row| work(&row.id, row.sends()))
                    .filter(|work| !work.sends.is_empty())
                    .collect();
                let Ok(sent) = mailbox.act(work).await else {
                    continue;
                };
                for (work, results) in sent.report {
                    let row = rows.iter_mut().find(|row| row.id == work.server_id);
                    row.unwrap().report(&work.sends, results);
                }
            }
            let names = ["INBOX", "Archive", "Trash"];
            let mut all: Vec<u32> = names.iter().flat_map(|name| there(&fake, name)).collect();
            all.sort_unstable();
            assert_eq!(all, (1..=8).collect::<Vec<_>>(), "way {way}, seed {seed}");
            for row in &rows {
                assert!(
                    !row.unsure && row.wanted == row.has,
                    "way {way}, seed {seed}"
                );
                let at = folders.iter().position(|one| *one == row.wanted.folder);
                fake.folder(names[at.unwrap()], |folder| {
                    let uid = MessageAt::read(&row.id).unwrap().uid.get();
                    let mail = folder.mails.iter().find(|mail| mail.uid == uid).unwrap();
                    assert_eq!(number(&mail.raw), row.number, "way {way}, seed {seed}");
                    assert_eq!(mail.flags.contains("\\Seen"), row.wanted.read);
                    assert_eq!(mail.flags.contains("\\Flagged"), row.wanted.flagged);
                    let has = mail.flags.contains("Follow_up");
                    assert_eq!(has, !row.wanted.categories.is_empty());
                });
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_lost_answer_is_unknown_and_found_after_a_new_start() {
    let fake = Fake::with_mails(EVERYTHING, 2);
    let (mailbox, holder, inbox) = ready(&fake).await;
    let archive = holder.token("Archive");
    fake.trick("UID MOVE", Trick::DoAndCut);
    let sent = mailbox
        .act(vec![work(&id(&inbox, 1), vec![to(&archive)])])
        .await
        .unwrap();
    assert_eq!(sent.report[0].1, [Sent::Unknown]);
    assert_eq!(sent.stopped.unwrap().kind(), ErrorKind::OutcomeUnknown);
    // Nothing is remembered but what the store has.
    let mailbox = super::mailbox(&fake).await;
    mailbox.paths().renew(holder.paths.clone());
    // Without its name nobody can tell which it is.
    let asked = vec![(id(&inbox, 1), None)];
    let answers = mailbox.ask(asked).await.unwrap();
    assert_eq!(answers[0].1, Told::Is(Answer::Gone));
    let asked = vec![(id(&inbox, 1), Some(who(1))), (id(&inbox, 2), Some(who(2)))];
    let answers = mailbox.ask(asked).await.unwrap();
    let Told::Is(Answer::There(message, place)) = &answers[0].1 else {
        panic!("{answers:?}");
    };
    assert_eq!(message.server_id, id(&archive, 1));
    assert_eq!(*place, Whereabouts::Folder(archive));
    let Told::Is(Answer::There(message, _)) = &answers[1].1 else {
        panic!("{answers:?}");
    };
    assert_eq!(message.server_id, id(&inbox, 2));
}

/// Mails a stranger sent with the name of the first one: with another date, with another size.
fn twins(fake: &Fake, folder: &str) {
    fake.folder(folder, |folder| {
        folder.add(&mail(1));
        let later = folder.mails.last_mut().unwrap();
        later.received = "02-Mar-2026 10:00:00 +0000".to_owned();
        let mut longer = mail(1);
        longer.extend_from_slice(b"Pay here\r\n");
        folder.add(&longer);
    });
}

/// Everything there is, to see that nothing changed.
pub(super) fn everything(fake: &Fake) -> Vec<(String, u32, Vec<String>)> {
    let state = fake.state();
    let all = state.folders.iter().flat_map(|(name, folder)| {
        folder.mails.iter().map(|mail| {
            let flags = mail.flags.iter().cloned().collect();
            (name.clone(), mail.uid, flags)
        })
    });
    all.collect()
}

#[tokio::test(start_paused = true)]
async fn a_strangers_twin_is_never_taken_for_the_message() {
    for capabilities in WAYS {
        let fake = Fake::with_mails(capabilities, 1);
        twins(&fake, "Archive");
        let (mailbox, _, inbox) = ready(&fake).await;
        fake.inbox(|inbox| inbox.remove(1));
        let before = everything(&fake);
        let asked = vec![(id(&inbox, 1), Some(who(1)))];
        // One of its name is there, and is another: nobody knows.
        let answers = mailbox.ask(asked.clone()).await.unwrap();
        assert_eq!(answers[0].1, Told::NotFound);
        // It itself among them.
        let real = fake.folder("Archive", |folder| folder.add(&mail(1)));
        let answers = mailbox.ask(asked.clone()).await.unwrap();
        let Told::Is(Answer::There(message, _)) = &answers[0].1 else {
            panic!("{answers:?}");
        };
        assert_eq!(MessageAt::read(&message.server_id).unwrap().uid.get(), real);
        // Two that are the same in everything.
        fake.folder("Trash", |folder| folder.add(&mail(1)));
        let answers = mailbox.ask(asked).await.unwrap();
        assert_eq!(answers[0].1, Told::NotFound);
        fake.folder("Archive", |folder| folder.remove(real));
        fake.folder("Trash", |folder| folder.remove(1));
        assert_eq!(everything(&fake), before);
    }
}

/// Here a wrong guess would take the original away, and leave the stranger's in its place.
#[tokio::test(start_paused = true)]
async fn an_original_never_goes_for_a_strangers_twin() {
    for (capabilities, twin) in [
        ("IMAP4rev1 UIDPLUS", 0),
        ("IMAP4rev1 UIDPLUS", 1),
        ("IMAP4rev1 UIDPLUS", 2),
        (BARE, 0),
        (BARE, 1),
        (BARE, 2),
    ] {
        let fake = Fake::with_mails(capabilities, 1);
        let (mailbox, holder, inbox) = ready(&fake).await;
        let archive = holder.token("Archive");
        fake.trick("UID COPY", Trick::Cut);
        let moves = vec![work(&id(&inbox, 1), vec![to(&archive)])];
        let sent = mailbox.act(moves.clone()).await.unwrap();
        assert_eq!(sent.report[0].1, [Sent::Unknown]);
        // It arrives while nobody knows whether the copy was made.
        match twin {
            0 => twins(&fake, "Archive"),
            // The same size and the same second, and another text.
            1 => {
                let other = String::from_utf8(mail(1)).unwrap();
                let other = other.replace("Subject: Number", "Subject: Viagra");
                fake.folder("Archive", |folder| folder.add(other.as_bytes()));
            }
            _ => {
                fake.folder("Archive", |folder| {
                    folder.add(&mail(1));
                    folder.add(&mail(1))
                });
            }
        }
        let before = everything(&fake);
        let asked = vec![(id(&inbox, 1), Some(who(1)))];
        let answers = mailbox.ask(asked).await.unwrap();
        if twin == 1 {
            // Another text is no copy: the message is where it was.
            assert!(matches!(&answers[0].1, Told::Is(Answer::There(_, at))
                if *at == Whereabouts::Folder(inbox.clone())));
        } else {
            assert_eq!(answers[0].1, Told::NotFound, "{twin}");
        }
        assert_eq!(everything(&fake), before);
        assert_eq!(there(&fake, "INBOX"), [1]);
    }
}

/// my-mail ends in the middle of a move, at every place it can, and does not know that when it goes on.
#[tokio::test(start_paused = true)]
async fn a_move_cut_short_by_the_end_of_my_mail_leaves_one_message() {
    for capabilities in ["IMAP4rev1 UIDPLUS", BARE] {
        for command in ["UID COPY", "UID STORE", "UID EXPUNGE"] {
            for asks in [true, false] {
                if capabilities == BARE && command == "UID EXPUNGE" {
                    continue;
                }
                let fake = Fake::with_mails(capabilities, 2);
                twins(&fake, "Archive");
                let strangers = fake.folder("Archive", |folder| folder.uids());
                let (first, holder, inbox) = ready(&fake).await;
                let archive = holder.token("Archive");
                let moves = vec![work(&id(&inbox, 1), vec![to(&archive)])];
                fake.trick(command, Trick::DoAndCut);
                first.act(moves.clone()).await.unwrap();
                drop(first);

                let again = mailbox(&fake).await;
                again.paths().renew(holder.paths.clone());
                let mut is_there = true;
                if asks {
                    let asked = vec![(id(&inbox, 1), Some(who(1)))];
                    let answers = again.ask(asked).await.unwrap();
                    let Told::Is(Answer::There(message, _)) = &answers[0].1 else {
                        panic!("{command}: {answers:?}");
                    };
                    is_there = message.server_id == id(&inbox, 1);
                    if !is_there {
                        assert_eq!(message.server_id, id(&archive, 3));
                    }
                }
                // Once it was seen at its new place nothing is sent again. Only a copy leaves the message in its old one.
                assert!(command != "UID COPY" || is_there);
                if is_there && (command == "UID COPY" || asks) {
                    let copies = fake.count("UID COPY");
                    let results = only(&again, moves[0].clone()).await;
                    assert_eq!(results, [Sent::Moved(id(&archive, 3))], "{command}");
                    assert_eq!(fake.count("UID COPY"), copies);
                }
                let context = format!("{capabilities} {command} {asks}");
                let all = fake.folder("Archive", |folder| folder.uids());
                assert_eq!(all.len(), strangers.len() + 1, "{context}");
                assert!(strangers.iter().all(|uid| all.contains(uid)));
                assert_eq!(there(&fake, "INBOX"), [2], "{context}");
                if capabilities != BARE && asks {
                    assert_eq!(fake.inbox(|inbox| inbox.uids()), [2], "{context}");
                }
            }
        }
    }
}

/// Where nobody can tell whether the copy is there, both stay, nothing is copied again, and the move is not done.
#[tokio::test(start_paused = true)]
async fn a_move_begun_before_a_new_start_leaves_what_it_cannot_tell() {
    for capabilities in ["IMAP4rev1 UIDPLUS", BARE] {
        for is_dated in [true, false] {
            let fake = Fake::with_mails(capabilities, 1);
            let (mailbox, holder, inbox) = ready(&fake).await;
            let archive = holder.token("Archive");
            fake.folder("Archive", |folder| {
                folder.add(&mail(1));
                if is_dated {
                    // Two that are the same.
                    folder.add(&mail(1));
                } else {
                    folder.mails[0].received = "02-Mar-2026 10:00:00 +0000".to_owned();
                }
            });
            let before = everything(&fake);
            let asked = vec![(id(&inbox, 1), Some(who(1)))];
            mailbox.ask(asked).await.unwrap();
            for _ in 0..2 {
                let results = only(&mailbox, work(&id(&inbox, 1), vec![to(&archive)])).await;
                assert_eq!(results, [Sent::Failing]);
                assert_eq!(everything(&fake), before);
            }
            assert_eq!(fake.count("UID COPY"), 0);
        }
    }
}

/// Where the server does not say the new number, a move that was done is done, and the message is not another one.
#[tokio::test(start_paused = true)]
async fn a_move_without_a_number_does_not_name_a_twin() {
    for capabilities in ["IMAP4rev1 MOVE", BARE] {
        let fake = Fake::with_mails(capabilities, 2);
        let (mailbox, holder, inbox) = ready(&fake).await;
        let archive = holder.token("Archive");
        twins(&fake, "Archive");
        let results = only(&mailbox, work(&id(&inbox, 1), vec![to(&archive)])).await;
        assert_eq!(results, [Sent::Moved(id(&archive, 3))]);
        // Two that are the same: which of them it is, nobody says.
        fake.inbox(|inbox| {
            inbox.add(&mail(2));
        });
        let both = [2, 3].map(|uid| work(&id(&inbox, uid), vec![to(&archive)]));
        let sent = mailbox.act(both.to_vec()).await.unwrap();
        for (_, results) in sent.report {
            assert_eq!(results, [Sent::Done]);
        }
        assert_eq!(there(&fake, "Archive"), [1, 1, 1, 2, 2]);
    }
}

/// A mail to oneself or to a list is in Sent and in the inbox, with one name. One of them is no answer for the other.
#[tokio::test(start_paused = true)]
async fn a_copy_in_sent_is_no_answer_and_one_a_page_brought_is() {
    let fake = Fake::with_mails(EVERYTHING, 2);
    fake.state()
        .folders
        .insert("Sent".to_owned(), Box_::new("\\Sent"));
    fake.folder("Sent", |sent| sent.add(&mail(1)));
    fake.folder("Archive", |archive| archive.add(&mail(2)));
    let (mailbox, mut holder, inbox) = ready(&fake).await;
    // A page brought this one already. Whether it can be ours the store sees by the order of its rows.
    let archive = holder.token("Archive");
    holder.round(&mailbox, &archive).await.unwrap();
    fake.inbox(|inbox| {
        inbox.remove(1);
        inbox.remove(2)
    });
    let asked = vec![(id(&inbox, 1), Some(who(1))), (id(&inbox, 2), Some(who(2)))];
    let answers = mailbox.ask(asked).await.unwrap();
    assert_eq!(answers[0].1, Told::Is(Answer::Gone));
    let Told::Is(Answer::There(message, _)) = &answers[1].1 else {
        panic!("{answers:?}");
    };
    assert_eq!(message.server_id, id(&archive, 1));
}

#[tokio::test(start_paused = true)]
async fn in_a_folder_numbered_anew_a_message_is_found_by_its_name() {
    let fake = Fake::with_mails(CONDSTORE, 3);
    let (mailbox, _, inbox) = ready(&fake).await;
    fake.inbox(|inbox| {
        inbox.validity = 8;
        for mail in &mut inbox.mails {
            mail.uid += 10;
        }
        inbox.next = 20;
    });
    // Nothing is done to whoever has the number now.
    let results = only(&mailbox, work(&id(&inbox, 2), vec![Send::Read(true)])).await;
    assert_eq!(results, [Sent::Unknown]);
    let answers = mailbox
        .ask(vec![(id(&inbox, 2), Some(who(2)))])
        .await
        .unwrap();
    let Told::Is(Answer::There(message, _)) = &answers[0].1 else {
        panic!("{answers:?}");
    };
    assert_eq!(message.server_id.as_str(), format!("{inbox}.8.12"));
    assert!(!message.read);
}

#[tokio::test(start_paused = true)]
async fn a_folder_that_is_gone_is_said_to_be() {
    // With a code, and as servers without codes say it.
    for refusal in [None, Some("{tag} NO no\r\n")] {
        let fake = Fake::with_mails(PLAIN, 1);
        let (mailbox, holder, inbox) = ready(&fake).await;
        fake.state().folders.remove("Archive");
        if let Some(refusal) = refusal {
            fake.trick("STATUS", Trick::Say(refusal.to_owned()));
        }
        let sends = vec![Send::Read(true), to(&holder.token("Archive"))];
        let sent = mailbox
            .act(vec![work(&id(&inbox, 1), sends)])
            .await
            .unwrap();
        assert!(sent.folder_gone && sent.stopped.is_none());
        assert!(matches!(
            sent.report[0].1[..],
            [Sent::Done, Sent::Refused(FailureReason::FolderGone, _)]
        ));
        assert_eq!(there(&fake, "INBOX"), [1]);
    }
}

#[tokio::test(start_paused = true)]
async fn a_full_mailbox_is_a_refusal_and_offline_is_none() {
    let fake = Fake::with_mails("IMAP4rev1 UIDPLUS", 1);
    let (mailbox, holder, inbox) = ready(&fake).await;
    let archive = holder.token("Archive");
    let full = "{tag} NO [OVERQUOTA] full\r\n".to_owned();
    fake.trick("UID COPY", Trick::Say(full));
    let moves = work(&id(&inbox, 1), vec![to(&archive)]);
    let results = only(&mailbox, moves.clone()).await;
    assert!(matches!(
        results[..],
        [Sent::Refused(FailureReason::MailboxFull, _)]
    ));
    // Nothing was sent, so nothing has to be asked for.
    fake.state().cut_output = Some(0);
    mailbox.client().reset();
    let error = mailbox.act(vec![moves]).await.unwrap_err();
    assert!(!matches!(error.kind(), ErrorKind::OutcomeUnknown));
}

pub(super) fn deletion(
    server_id: ServerId,
    folder: &ServerId,
    bin: Option<&ServerId>,
) -> DeletionWork {
    DeletionWork {
        server_id,
        folders: vec![SeenIn {
            folder: folder.clone(),
            bin: bin.cloned(),
        }],
        facts: None,
    }
}

#[tokio::test(start_paused = true)]
async fn only_what_the_user_saw_in_the_bin_is_deleted_for_good() {
    let fake = Fake::with_mails(EVERYTHING, 1);
    fake.state()
        .folders
        .insert("Trash/Old".to_owned(), Box_::new(""));
    for folder in ["Trash", "Trash/Old"] {
        fake.folder(folder, |folder| {
            for number in 1..=3 {
                folder.add(&mail(number));
            }
            // Another program marked it, and nobody asked for its end.
            folder.flag(3, "\\Deleted", true);
        });
    }
    let (mailbox, holder, inbox) = ready(&fake).await;
    let (bin, old) = (holder.token("Trash"), holder.token("Old"));
    let deleted = mailbox
        .delete_forever(vec![
            deletion(id(&bin, 1), &bin, Some(&bin)),
            deletion(id(&old, 1), &old, Some(&bin)),
            // In the inbox, where it was not when the user was asked.
            deletion(id(&inbox, 1), &bin, Some(&bin)),
            deletion(id(&inbox, 1), &inbox, Some(&bin)),
            deletion(id(&bin, 9), &bin, Some(&bin)),
        ])
        .await;
    assert!(deleted.stopped.is_none());
    let results: Vec<(&str, bool)> = deleted
        .results
        .iter()
        .map(|(id, result)| (id.as_str(), *result == DeletionResult::Gone))
        .collect();
    assert_eq!(results.len(), 5);
    assert_eq!(results.iter().filter(|(_, gone)| *gone).count(), 3);
    assert_eq!(there(&fake, "INBOX"), [1]);
    for folder in ["Trash", "Trash/Old"] {
        assert_eq!(fake.folder(folder, |folder| folder.uids()), [2, 3]);
    }
    // The folder was taken out of the bin.
    let folder = fake.state().folders.remove("Trash/Old").unwrap();
    fake.state().folders.insert("Old".to_owned(), folder);
    let mut paths = holder.paths.clone();
    paths.insert(old.clone(), "m2f:t:Old".to_owned());
    mailbox.paths().renew(paths);
    let deleted = mailbox
        .delete_forever(vec![deletion(id(&old, 2), &old, Some(&bin))])
        .await;
    assert!(matches!(
        deleted.results[0].1,
        DeletionResult::MovedElsewhere(_)
    ));
    assert_eq!(fake.folder("Old", |folder| folder.uids()), [2, 3]);
}

#[tokio::test(start_paused = true)]
async fn a_deletion_nobody_answered_stays_and_is_finished_later() {
    for command in ["UID STORE", "UID EXPUNGE"] {
        let fake = Fake::new(EVERYTHING);
        fake.folder("Trash", |bin| bin.add(&mail(1)));
        let (mailbox, holder, _) = ready(&fake).await;
        let bin = holder.token("Trash");
        let work = vec![deletion(id(&bin, 1), &bin, Some(&bin))];
        fake.trick(command, Trick::Cut);
        let deleted = mailbox.delete_forever(work.clone()).await;
        assert_eq!(deleted.results, []);
        assert_eq!(deleted.stopped.unwrap().kind(), ErrorKind::OutcomeUnknown);
        // It is marked by now, and still to be deleted.
        let deleted = mailbox.delete_forever(work).await;
        assert_eq!(deleted.results[0].1, DeletionResult::Gone);
        assert_eq!(fake.folder("Trash", |bin| bin.mails.len()), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn without_uidplus_nothing_is_deleted_for_good() {
    let fake = Fake::new(BARE);
    fake.folder("Trash", |bin| bin.add(&mail(1)));
    let (mailbox, holder, _) = ready(&fake).await;
    assert!(!mailbox.capabilities().delete_forever);
    let bin = holder.token("Trash");
    let deleted = mailbox
        .delete_forever(vec![deletion(id(&bin, 1), &bin, Some(&bin))])
        .await;
    assert!(matches!(
        deleted.results[0].1,
        DeletionResult::Refused(FailureReason::Refused, _, Answer::There(..))
    ));
    assert_eq!(there(&fake, "Trash"), [1]);
}

/// The server says `OK` to a change of a message that another program took away a moment ago. It is asked for, found, and what the
/// user did is not lost.
#[tokio::test(start_paused = true)]
async fn a_change_follows_a_message_that_just_went() {
    for capabilities in WAYS {
        for sends in [0, 1, 2] {
            let fake = Fake::with_mails(capabilities, 2);
            let (mailbox, holder, inbox) = ready(&fake).await;
            let (archive, trash) = (holder.token("Archive"), holder.token("Trash"));
            fake.inbox(|inbox| inbox.remove(1));
            fake.folder("Archive", |archive| archive.add(&mail(1)));
            let sends = match sends {
                0 => vec![Send::Read(true)],
                1 => vec![to(&trash)],
                _ => vec![Send::Read(true), flag(true), to(&trash)],
            };
            let results = only(&mailbox, work(&id(&inbox, 1), sends.clone())).await;
            assert!(
                results.iter().all(|sent| *sent == Sent::Unknown),
                "{results:?}"
            );
            let asked = vec![(id(&inbox, 1), Some(who(1)))];
            let answers = mailbox.ask(asked).await.unwrap();
            let Told::Is(Answer::There(message, _)) = &answers[0].1 else {
                panic!("{capabilities} {answers:?}");
            };
            assert_eq!(message.server_id, id(&archive, 1));
            only(&mailbox, work(&message.server_id, sends)).await;
            assert_eq!(
                there(&fake, "Archive").len() + there(&fake, "Trash").len(),
                1
            );
        }
    }
}

/// A folder that is only busy is not one in which nobody can tell messages apart: the store asks again, and does not give up.
#[tokio::test(start_paused = true)]
async fn a_busy_folder_is_a_server_that_failed_to_say() {
    let fake = Fake::with_mails(EVERYTHING, 1);
    let (mailbox, _, inbox) = ready(&fake).await;
    fake.inbox(|inbox| inbox.remove(1));
    let asked = vec![(id(&inbox, 1), Some(who(1)))];
    fake.trick("Trash", Trick::Say("{tag} NO [INUSE] later\r\n".to_owned()));
    let answers = mailbox.ask(asked.clone()).await.unwrap();
    assert_eq!(answers[0].1, Told::Nothing);
    let answers = mailbox.ask(asked).await.unwrap();
    assert_eq!(answers[0].1, Told::Is(Answer::Gone));
}

/// A server that is away or busy says nothing about the change: it ends the sending and is no try. An answer about this very step is,
/// unless several messages get it.
#[tokio::test(start_paused = true)]
async fn a_busy_server_is_not_a_failed_try() {
    let commands = ["UID STORE", "UID MOVE", "UID COPY"];
    let ways = [
        ("[UNAVAILABLE] x", Sent::Unknown),
        ("[INUSE] x", Sent::Unknown),
        ("Server busy, try again later", Sent::Unknown),
        ("[SERVERBUG] x", Sent::Unknown),
        ("[LIMIT] x", Sent::Failing),
        ("[CORRUPTION] x", Sent::Failing),
    ];
    for capabilities in WAYS {
        for (says, expected) in &ways {
            for (sends_a_move, count) in [(false, 1), (false, 2), (true, 1), (true, 2)] {
                let fake = Fake::with_mails(capabilities, count);
                let (mailbox, holder, inbox) = ready(&fake).await;
                let before = everything(&fake);
                // What fails for several is tried for each.
                for command in commands.repeat(6) {
                    fake.trick(command, Trick::Say(format!("{{tag}} NO {says}\r\n")));
                }
                let send = if sends_a_move {
                    to(&holder.token("Archive"))
                } else {
                    Send::Read(true)
                };
                let all = (1..=count).map(|uid| work(&id(&inbox, uid), vec![send.clone()]));
                let done = mailbox.act(all.collect()).await.unwrap();
                let results: Vec<_> = done.report.into_iter().map(|(_, one)| one).collect();
                let at = format!("{capabilities} {says} {sends_a_move} {count}");
                assert_eq!(results.len(), count as usize, "{at}");
                assert!(
                    results.iter().all(|one| one[..] == [expected.clone()]),
                    "{at}: {results:?}"
                );
                assert_eq!(done.stopped.is_some(), *expected == Sent::Unknown, "{at}");
                assert_eq!(everything(&fake), before, "{at}");
                if *expected == Sent::Failing && count == 2 {
                    // One command for both says nothing about either. Each alone is the same: it is the server.
                    let all = [1, 2].map(|uid| work(&id(&inbox, uid), vec![send.clone()]));
                    let done = mailbox.act(all.to_vec()).await.unwrap();
                    let results: Vec<_> = done.report.into_iter().map(|(_, one)| one).collect();
                    assert_eq!(results, vec![vec![Sent::Unknown]; 2], "{at}");
                    assert!(done.stopped.is_some(), "{at}");
                    assert_eq!(everything(&fake), before, "{at}");
                }
            }
        }
    }
}

/// The same for what is deleted for good: a message nobody answered about is not named, and what ended it is.
#[tokio::test(start_paused = true)]
async fn an_outage_is_no_answer_about_a_deletion() {
    let busy = |says: &str| Trick::Say(format!("{{tag}} NO {says}\r\n"));
    // While the message is looked at, while it is marked, and while it is taken away.
    for step in ["LIST", "UID FETCH", "UID STORE", "UID EXPUNGE"] {
        for (trick, is_outage) in [
            (busy("[UNAVAILABLE] x"), true),
            (busy("[INUSE] x"), true),
            (busy("Server busy, try again later"), true),
            (Trick::Cut, true),
            (Trick::DoAndCut, true),
            (busy("[SERVERBUG] x"), true),
            (busy("[SERVERBUG] one"), true),
            (busy("[LIMIT] one"), step == "LIST"),
            (busy("[LIMIT] two"), true),
        ] {
            let count = if format!("{trick:?}").contains("one") {
                1
            } else {
                2
            };
            let fake = Fake::with_mails(EVERYTHING, count);
            let (mailbox, _, inbox) = ready(&fake).await;
            let work = || -> Vec<DeletionWork> {
                let all = (1..=count).map(|uid| deletion(id(&inbox, uid), &inbox, None));
                all.collect()
            };
            // A refusal is narrowed down message by message.
            for _ in 0..12 {
                fake.trick(step, trick.clone());
            }
            let at = format!("{step}: {trick:?}");
            let mut done = mailbox.delete_forever(work()).await;
            if is_outage && done.stopped.is_none() {
                // One command for both says nothing about either. Then each goes alone.
                assert!(
                    at.contains("two") && done.results.len() == 2,
                    "{at}: {done:?}"
                );
                done = mailbox.delete_forever(work()).await;
            }
            assert_eq!(done.stopped.is_some(), is_outage, "{at}: {done:?}");
            if is_outage {
                assert_eq!(done.results, [], "{at}");
            } else {
                assert_eq!(done.results.len(), 1, "{at}");
                for (_, result) in &done.results {
                    assert!(matches!(result, DeletionResult::Failing(_)), "{at}");
                }
            }
            fake.state().tricks.clear();
            let done = mailbox.delete_forever(work()).await;
            assert!(done.stopped.is_none(), "{at}: {done:?}");
            for (_, result) in &done.results {
                assert_eq!(*result, DeletionResult::Gone, "{at}");
            }
            assert_eq!(done.results.len(), count as usize, "{at}");
        }
    }
}

/// A bug of the server ends no change, however long it lasts and however few are waiting. It is a message's own when others go through.
#[tokio::test(start_paused = true)]
async fn a_bug_of_the_server_ends_no_change() {
    let fake = Fake::with_mails(EVERYTHING, 3);
    let (mailbox, holder, inbox) = ready(&fake).await;
    let archive = holder.token("Archive");
    let bug = || Trick::Say("{tag} NO [SERVERBUG] x\r\n".to_owned());
    for _ in 0..30 {
        fake.trick("UID STORE", bug());
        let one = work(&id(&inbox, 1), vec![Send::Read(true)]);
        let done = mailbox.act(vec![one]).await.unwrap();
        assert_eq!(done.report[0].1, [Sent::Unknown]);
        assert_eq!(done.stopped.unwrap().kind(), ErrorKind::ServiceUnavailable);
        fake.trick("UID STORE", bug());
        let one = deletion(id(&inbox, 1), &inbox, None);
        let done = mailbox.delete_forever(vec![one]).await;
        assert_eq!(done.results, []);
        assert_eq!(done.stopped.unwrap().kind(), ErrorKind::ServiceUnavailable);
    }
    // The server works for another message, so this one's failure is a try.
    fake.trick("UID STORE", bug());
    let both = vec![
        work(&id(&inbox, 1), vec![Send::Read(true)]),
        work(&id(&inbox, 2), vec![to(&archive)]),
    ];
    let done = mailbox.act(both).await.unwrap();
    assert!(done.stopped.is_none());
    assert_eq!(done.report[0].1, [Sent::Failing]);
    assert!(matches!(done.report[1].1[..], [Sent::Moved(_)]));
}

/// A failure of the server's own is one message's fault until another message gets it too, at once or the next time, and nothing went
/// through in between.
#[tokio::test(start_paused = true)]
async fn a_fault_that_goes_round_is_the_servers() {
    for deletes in [false, true] {
        let fake = Fake::with_mails(EVERYTHING, 4);
        let (mailbox, _, inbox) = ready(&fake).await;
        // Whether it counted as a try, and whether it ended the sending.
        let send = async |uids: &[u32]| {
            if deletes {
                let work = uids
                    .iter()
                    .map(|uid| deletion(id(&inbox, *uid), &inbox, None));
                let done = mailbox.delete_forever(work.collect()).await;
                let failing = |one: &DeletionResult| matches!(one, DeletionResult::Failing(_));
                let counted = done.results.iter().filter(|(_, one)| failing(one)).count();
                (counted, done.stopped.is_some())
            } else {
                let work = uids
                    .iter()
                    .map(|uid| work(&id(&inbox, *uid), vec![Send::Read(true)]));
                let done = mailbox.act(work.collect()).await.unwrap();
                let failing = |one: &[Sent]| one[..] == [Sent::Failing];
                let counted = done.report.iter().filter(|(_, one)| failing(one)).count();
                (counted, done.stopped.is_some())
            }
        };
        let fails = |times: usize| {
            fake.state().tricks.clear();
            for _ in 0..times {
                let bug = Trick::Say("{tag} NO [LIMIT] x\r\n".to_owned());
                fake.trick("UID STORE", bug);
            }
        };
        fails(9);
        // The same one again and again comes to an end.
        assert_eq!(send(&[1]).await, (1, false), "{deletes}");
        assert_eq!(send(&[1]).await, (1, false), "{deletes}");
        // Another one: it is the server, and stays so.
        assert_eq!(send(&[2]).await, (0, true), "{deletes}");
        assert_eq!(send(&[1]).await, (0, true), "{deletes}");
        // One command for both, and then one for each.
        fails(9);
        assert_eq!(send(&[1, 2]).await, (2, false), "{deletes}");
        assert_eq!(send(&[1, 2]).await, (0, true), "{deletes}");
        // It does something again, so the next failure is about its message.
        fails(0);
        assert_eq!(send(&[4]).await, (0, false), "{deletes}");
        fails(9);
        assert_eq!(send(&[1]).await, (1, false), "{deletes}");
        // Each alone: the first fails and the other one does not, so it is the first one's fault.
        fails(1);
        assert_eq!(send(&[1, 2]).await, (1, false), "{deletes}");
        // One and the same under another number is not another one.
        fails(9);
        assert_eq!(send(&[3]).await, (1, false), "{deletes}");
        fake.inbox(|inbox| {
            inbox.validity = 8;
            for mail in &mut inbox.mails {
                mail.uid += 10;
            }
            inbox.next = 20;
        });
        mailbox.client().reset();
        let again: ServerId = format!("{inbox}.8.13").parse().unwrap();
        let (counted, stopped) = if deletes {
            let done = mailbox
                .delete_forever(vec![deletion(again, &inbox, None)])
                .await;
            (done.results.len(), done.stopped.is_some())
        } else {
            let done = mailbox.act(vec![work(&again, vec![Send::Read(true)])]);
            let done = done.await.unwrap();
            (
                usize::from(done.report[0].1 == [Sent::Failing]),
                done.stopped.is_some(),
            )
        };
        assert_eq!((counted, stopped), (1, false), "{deletes}");
        fake.state().tricks.clear();
    }
}

/// A server in trouble is not asked for every message of a long list, one by one.
#[tokio::test(start_paused = true)]
async fn a_round_ends_when_the_server_fails_at_everything() {
    let fake = Fake::with_mails(EVERYTHING, 50);
    let (mailbox, _, inbox) = ready(&fake).await;
    let all = || -> Vec<MessageWork> {
        let all = (1..=50).map(|uid| work(&id(&inbox, uid), vec![Send::Read(true)]));
        all.collect()
    };
    for _ in 0..80 {
        let bug = Trick::Say("{tag} NO [SERVERBUG] x\r\n".to_owned());
        fake.trick("UID STORE", bug);
    }
    mailbox.act(all()).await.unwrap();
    let before = fake.count("UID STORE");
    let done = mailbox.act(all()).await.unwrap();
    assert_eq!(fake.count("UID STORE") - before, 20);
    assert!(done.stopped.is_some());
    assert!(
        done.report
            .iter()
            .all(|(_, one)| one[..] == [Sent::Unknown])
    );
    // It is back, and everything is done.
    fake.state().tricks.clear();
    let done = mailbox.act(all()).await.unwrap();
    assert!(done.stopped.is_none());
    assert!(done.report.iter().all(|(_, one)| one[..] == [Sent::Done]));
}

/// Whatever the server answers with `OK` and does not do is a try that failed: it is counted, and nothing is lost or changed.
#[tokio::test(start_paused = true)]
async fn ok_without_the_deed_is_a_failed_try() {
    for capabilities in WAYS {
        let fake = Fake::with_mails(capabilities, 3);
        let (mailbox, holder, inbox) = ready(&fake).await;
        let archive = holder.token("Archive");
        let before = everything(&fake);
        for command in ["UID STORE", "UID MOVE", "UID COPY"] {
            for _ in 0..12 {
                fake.trick(command, Trick::Say("{tag} OK done\r\n".to_owned()));
            }
        }
        for _ in 0..3 {
            let sends = vec![
                Send::Read(true),
                flag(true),
                instead_of(&[], &["Kept"]),
                to(&archive),
            ];
            let results = only(&mailbox, work(&id(&inbox, 1), sends)).await;
            assert_eq!(results, vec![Sent::Failing; 4], "{capabilities}");
            // Asked for, it is where it was, and that ends nothing of the user's.
            let answers = mailbox
                .ask(vec![(id(&inbox, 1), Some(who(1)))])
                .await
                .unwrap();
            assert!(matches!(&answers[0].1, Told::Is(Answer::There(message, _))
                    if message.server_id == id(&inbox, 1) && !message.read));
            assert_eq!(everything(&fake), before, "{capabilities}");
        }
    }
}

/// The server can say no after half of a move, and without `UIDPLUS` it does not say what it did: that is no refusal.
#[tokio::test(start_paused = true)]
async fn a_refusal_that_may_have_done_part_of_it_is_none() {
    let fake = Fake::with_mails("IMAP4rev1 MOVE", 2);
    let (mailbox, holder, inbox) = ready(&fake).await;
    let archive = holder.token("Archive");
    fake.trick(
        "UID MOVE",
        Trick::Say("{tag} NO [OVERQUOTA] full\r\n".to_owned()),
    );
    let results = only(&mailbox, work(&id(&inbox, 1), vec![to(&archive)])).await;
    assert_eq!(results, [Sent::Failing]);
    // Some of the flags may be set, whatever the reason.
    let full = || Trick::Say("{tag} NO [OVERQUOTA] full\r\n".to_owned());
    fake.trick("UID STORE", full());
    let results = only(&mailbox, work(&id(&inbox, 1), vec![Send::Read(true)])).await;
    assert_eq!(results, [Sent::Failing]);
    // The copy is there and the original would not go: that is no move that was refused.
    for refusal in ["[OVERQUOTA] full", "[NOPERM] you may not"] {
        let fake = Fake::with_mails("IMAP4rev1 UIDPLUS", 2);
        let (mailbox, holder, inbox) = ready(&fake).await;
        let archive = holder.token("Archive");
        for _ in 0..2 {
            let no = format!("{{tag}} NO {refusal}\r\n");
            fake.trick("UID STORE", Trick::Say(no));
        }
        let results = only(&mailbox, work(&id(&inbox, 1), vec![to(&archive)])).await;
        assert_eq!(results, [Sent::Failing], "{refusal}");
        assert_eq!(there(&fake, "Archive"), [1]);
        // The next time only the original goes.
        let results = only(&mailbox, work(&id(&inbox, 1), vec![to(&archive)])).await;
        assert_eq!(results, [Sent::Moved(id(&archive, 1))]);
        assert_eq!(there(&fake, "Archive"), [1]);
        assert_eq!(there(&fake, "INBOX"), [2]);
    }
    // With it the server would have said so.
    let fake = Fake::with_mails(EVERYTHING, 2);
    let (mailbox, holder, inbox) = ready(&fake).await;
    let archive = holder.token("Archive");
    fake.trick(
        "UID MOVE",
        Trick::Say("{tag} NO [OVERQUOTA] full\r\n".to_owned()),
    );
    let results = only(&mailbox, work(&id(&inbox, 1), vec![to(&archive)])).await;
    assert!(matches!(
        results[..],
        [Sent::Refused(FailureReason::MailboxFull, _)]
    ));
}

/// It left, and in its new folder it is not to be found, or nobody can look: it is asked for, and found where it is.
#[tokio::test(start_paused = true)]
async fn a_move_whose_end_is_not_found_is_not_done() {
    let far = "* STATUS \"Archive\" (UIDNEXT 500 UIDVALIDITY 7)\r\n{tag} OK done\r\n";
    let no = "{tag} NO not now\r\n";
    for (command, answer, expected) in [
        ("STATUS", far, Sent::Unknown),
        ("UID SEARCH HEADER", no, Sent::Unknown),
    ] {
        let fake = Fake::with_mails("IMAP4rev1 MOVE", 2);
        let (mailbox, holder, inbox) = ready(&fake).await;
        let archive = holder.token("Archive");
        fake.trick(command, Trick::Say(answer.to_owned()));
        let results = only(&mailbox, work(&id(&inbox, 1), vec![to(&archive)])).await;
        assert_eq!(results, [expected], "{command}");
        assert_eq!(there(&fake, "Archive"), [1]);
        let answers = mailbox
            .ask(vec![(id(&inbox, 1), Some(who(1)))])
            .await
            .unwrap();
        assert!(matches!(&answers[0].1, Told::Is(Answer::There(message, _))
                if message.server_id == id(&archive, 1)));
    }
}

/// A message the server has and does not describe is not gone: nothing is said of it, and it is not deleted.
#[tokio::test(start_paused = true)]
async fn a_message_nobody_can_read_is_not_gone() {
    let fake = Fake::with_mails(EVERYTHING, 3);
    fake.folder("Trash", |trash| {
        trash.add(&mail(1));
    });
    let (mailbox, holder, inbox) = ready(&fake).await;
    let bin = holder.token("Trash");
    let hide = |uid: &'static str| {
        for _ in 0..12 {
            fake.trick("UID FETCH", Trick::Swap(uid, "(UID 9 "));
        }
    };
    hide("(UID 2 ");
    let answers = mailbox
        .ask(vec![(id(&inbox, 2), Some(who(2)))])
        .await
        .unwrap();
    assert_eq!(answers[0].1, Told::Nothing);
    fake.state().tricks.clear();
    hide("(UID 1 ");
    let deleted = mailbox
        .delete_forever(vec![deletion(id(&bin, 1), &bin, Some(&bin))])
        .await;
    assert_eq!(deleted.results[0].1, DeletionResult::Failing(None));
    assert_eq!(there(&fake, "Trash"), [1]);
    fake.state().tricks.clear();
    // Really gone, it is said to be.
    fake.inbox(|inbox| inbox.remove(2));
    let answers = mailbox
        .ask(vec![(id(&inbox, 2), Some(who(2)))])
        .await
        .unwrap();
    assert_eq!(answers[0].1, Told::Is(Answer::Gone));
}
