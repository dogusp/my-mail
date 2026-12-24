//! The [`Office`] itself, before anything of my-mail's writing leans on it: every fault it is asked for happens, at the moment it was
//! asked for, and what it says afterwards is what its servers did. The hand here is the provider's own, over the ways the hub gets.

use std::future::{pending, ready};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};

use my_mail_model::{InternetId, ServerId};
use my_mail_provider::imap::{
    ImapMailbox, Kept, KeptDraft, OldDraft, OwnCopy, OwnMessage, StillThere,
};
use my_mail_provider::post::{Delivery, Envelope, MessageFacts, Sealed};
use my_mail_provider::{Client, ProviderError};

use super::super::*;
use super::desk::Desk;
use super::office::{DRAFTS, INBOX, Office, SENT, written};
use super::post_office::imap::{BARE, EVERYTHING};
use super::post_office::{Keeps, Moment as Step, Trouble};
use super::support::{Act, Bench, Mail, PATIENCE, Refusal};
use super::wire::Spot;
use super::world::{Moment, World, Wrong};

const EACH: [Wrong; 6] = [
    Wrong::Lost,
    Wrong::NotDone,
    Wrong::Late,
    Wrong::Busy,
    Wrong::Conflict,
    Wrong::Refused,
];

/// Whoever writes, without the hub.
struct Hand<const IS_MIXED: bool> {
    office: Office<IS_MIXED>,
    bench: Bench,
    mailbox: ImapMailbox,
    drafts: ServerId,
    sent: ServerId,
    is_marked: AtomicBool,
}

/// A mail with this word in it, as it lies in Drafts or as it goes out.
fn letter(word: &str) -> Mail {
    // One that is long does not fit on the way to the server: its end has not left while the server waits.
    let rest = "z".repeat(if word == "long" { 3_000_000 } else { 0 });
    Mail {
        subject: "Lunch".to_owned(),
        html: format!("<p>{word}{rest}</p>"),
        to: vec!["bo@example.org".to_owned()],
        internet_id: Some(format!("{word}@example.org")),
        ..Mail::default()
    }
}

impl<const IS_MIXED: bool> Hand<IS_MIXED> {
    async fn new(capabilities: &str, keeps: Keeps) -> Self {
        let (office, bench) = Office::with(capabilities, keeps).await;
        // As the hub gets it.
        let client = bench.client_of(bench.account(), &office.mailbox(1));
        office.post(1).takes(10_000_000, true, true);
        let Client::Imap(mailbox) = client else {
            panic!("the first account is at a mail server")
        };
        Self {
            drafts: office.token(1, DRAFTS),
            sent: office.token(1, SENT),
            office,
            bench,
            mailbox,
            is_marked: AtomicBool::new(false),
        }
    }

    async fn save(&self, old: Option<&OwnCopy>, word: &str) -> Result<KeptDraft, ProviderError> {
        let bytes = written(&letter(word));
        let own = OwnMessage {
            internet_id: &InternetId::new(&format!("{word}@example.org")).unwrap(),
            source: &mut bytes.as_slice(),
            size: bytes.len() as u64,
            date: None,
            was_tried: false,
        };
        self.mailbox.save_draft(&self.drafts, old, own).await
    }

    /// Saves one, and nothing goes wrong.
    async fn saved(&self, old: Option<&OwnCopy>, word: &str) -> OwnCopy {
        let kept = self.save(old, word).await.unwrap();
        let Kept::There(copy) = kept.new else {
            panic!("{kept:?}")
        };
        copy
    }

    async fn file(&self, word: &str) -> Result<Kept, ProviderError> {
        let bytes = written(&letter(word));
        let own = OwnMessage {
            internet_id: &InternetId::new(&format!("{word}@example.org")).unwrap(),
            source: &mut bytes.as_slice(),
            size: bytes.len() as u64,
            date: None,
            was_tried: false,
        };
        self.mailbox.file_sent(&self.sent, own).await
    }

    async fn send_to(&self, word: &str, to: &[&str]) -> Delivery {
        self.is_marked.store(false, Ordering::SeqCst);
        let bytes = written(&letter(word));
        let to: Vec<_> = to.iter().map(|one| one.parse().unwrap()).collect();
        let envelope = Envelope::new(&"ann@example.org".parse().unwrap(), &to).unwrap();
        let mut connection = match self.office.outlet(1).connect().await {
            Ok(connection) => connection,
            Err(error) => return Delivery::NotSent(error),
        };
        let message = Sealed {
            envelope: &envelope,
            facts: MessageFacts::read(bytes.as_slice()).unwrap(),
            source: bytes.as_slice(),
        };
        let mark = || {
            self.is_marked.store(true, Ordering::SeqCst);
            ready(Ok(()))
        };
        connection.send(message, mark, pending()).await
    }

    async fn send(&self, word: &str) -> Delivery {
        self.send_to(word, &["bo@example.org", "di@example.org"])
            .await
    }

    /// The words of the drafts that are there.
    fn there(&self) -> Vec<String> {
        let drafts = self.office.drafts();
        drafts.into_iter().map(|mail| mail.html).collect()
    }

    /// Waits until what is late is there.
    async fn until(&self, is_so: impl Fn(&Self) -> bool) {
        let end = tokio::time::Instant::now() + PATIENCE;
        while !is_so(self) {
            assert!(tokio::time::Instant::now() < end, "it never comes");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    fn went(&self) -> usize {
        let record = self.office.record();
        record.went.iter().filter(|(is_ours, _)| *is_ours).count()
    }
}

/// Whether it is done though the answer is no yes: at once, later or never.
fn is_done(how: Wrong) -> (bool, bool) {
    (how == Wrong::Lost, how == Wrong::Late)
}

#[tokio::test]
async fn a_draft_that_goes_wrong_is_there_or_not_as_was_asked() {
    for capabilities in [EVERYTHING, BARE] {
        for how in EACH {
            let at = format!("{capabilities} {how:?}");
            let hand = Hand::<false>::new(capabilities, Keeps::Nothing).await;
            hand.office.fail(Moment::Make, how);
            let first = hand.save(None, "one").await;
            let (now, later) = is_done(how);
            assert!(
                !matches!(&first, Ok(kept) if matches!(kept.new, Kept::There(_)) && !now),
                "{at}: {first:?}"
            );
            assert_eq!(hand.there().len(), usize::from(now), "{at}");
            hand.office.heal();
            if later {
                hand.until(|hand| hand.there().len() == 1).await;
            }

            // The version after it is another message there, and what is wrong with it leaves the first alone.
            let hand = Hand::<false>::new(capabilities, Keeps::Nothing).await;
            let old = hand.saved(None, "one").await;
            hand.office.fail(Moment::Write, how);
            let next = hand.save(Some(&old), "two").await;
            assert!(
                !matches!(&next, Ok(kept) if kept.old == OldDraft::Removed),
                "{at}: {next:?}"
            );
            let there = hand.there();
            assert!(!there.is_empty(), "{at}: neither is there");
            assert_eq!(there.contains(&letter("two").html), now, "{at}: {there:?}");
            hand.office.heal();
            if later {
                hand.until(|hand| hand.there().contains(&letter("two").html))
                    .await;
            }
        }
    }
}

#[tokio::test]
async fn taking_a_draft_away_goes_wrong_and_a_look_too() {
    for how in EACH {
        let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
        let copy = hand.saved(None, "one").await;
        hand.office.fail(Moment::Bin, how);
        let _ = hand.mailbox.remove_draft(&copy).await;
        let (now, later) = is_done(how);
        assert_eq!(hand.there().is_empty(), now, "{how:?}");
        hand.office.heal();
        if later {
            hand.until(|hand| hand.there().is_empty()).await;
        }
        // What is gone is remembered, as something my-mail did.
        if now || later {
            let gone = hand.office.record().moved;
            assert_eq!(gone, [copy.server_id.as_str()], "{how:?}");
            let mails = hand.office.mails();
            let mail = mails.iter().find(|mail| mail.id == gone[0]);
            assert!(mail.is_some_and(|mail| mail.is_gone), "{how:?}");
        }

        let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
        let copy = hand.saved(None, "one").await;
        let asked = hand.office.log().len();
        for _ in 0..3 {
            hand.office.fail(Moment::Look, how);
        }
        let look = hand.mailbox.is_there(&copy).await;
        // One that is refused says nothing of the draft either.
        assert!(
            matches!(look, Err(_) | Ok(StillThere::CannotTell)),
            "{how:?}: {look:?}"
        );
        assert!(hand.office.log().len() > asked);
        hand.office.heal();
        let look = hand.mailbox.is_there(&copy).await.unwrap();
        assert_eq!(look, StillThere::There(copy), "{how:?}");
    }
}

#[tokio::test]
async fn a_sending_that_goes_wrong_is_out_or_not_as_was_asked() {
    for how in EACH {
        let hand = Hand::<false>::new(EVERYTHING, Keeps::AtOnce).await;
        hand.office.fail(Moment::Send, how);
        let delivery = hand.send("one").await;
        let (now, later) = is_done(how);
        let is_refused = matches!(how, Wrong::Busy | Wrong::Conflict | Wrong::Refused);
        assert_eq!(
            matches!(delivery, Delivery::NotSent(_)),
            is_refused,
            "{how:?}: {delivery:?}"
        );
        assert!(!matches!(delivery, Delivery::Accepted), "{how:?}");
        assert_eq!(hand.went(), usize::from(now), "{how:?}");
        hand.office.heal();
        if later {
            // The office has the mail first, and notes a moment later that nobody heard of it.
            hand.until(|hand| hand.went() == 1 && hand.office.record().unanswered == 1)
                .await;
        }
        let record = hand.office.record();
        assert_eq!(record.unanswered, usize::from(!is_refused), "{how:?}");
        for (_, mail) in &record.went {
            assert_eq!((mail.owner, &mail.html), (1, &letter("one").html));
            assert_eq!(mail.bcc, ["di@example.org"]);
            let copy = hand.office.copy_of(mail).unwrap();
            assert_eq!((copy.html, copy.to), (mail.html.clone(), mail.to.clone()));
        }
        // It is wrong once.
        let again = hand.send("two").await;
        assert!(matches!(again, Delivery::Accepted), "{how:?}: {again:?}");
        World::check(&hand.office, false);
    }
}

/// Once the first happened and not before, as often as the client tries.
#[tokio::test]
async fn one_goes_wrong_after_another() {
    let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
    hand.office
        .fail_after(Moment::Make, Moment::Send, Wrong::Busy);
    assert!(matches!(hand.send("one").await, Delivery::Accepted));
    hand.saved(None, "two").await;
    for _ in 0..2 {
        assert!(matches!(hand.send("three").await, Delivery::NotSent(_)));
    }
    assert!(matches!(hand.send("four").await, Delivery::Accepted));
}

#[tokio::test]
async fn another_device_does_each_thing_to_a_draft() {
    for act in [
        Act::Text,
        Act::Person,
        Act::File,
        Act::Alike,
        Act::Sent,
        Act::TextAndSent,
        Act::Deleted,
    ] {
        let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
        let copy = hand.saved(None, "one").await;
        let mut id = copy.server_id.as_str().to_owned();
        if act == Act::Alike {
            // There is nothing yet that it could look like.
            hand.office.act(&id, act, "theirs1");
            assert_eq!(hand.office.record().acts, []);
            hand.office.act(&id, Act::File, "theirs2");
            id = hand.office.drafts()[0].id.clone();
        }
        hand.office.act(&id, act, "theirs3");
        let record = hand.office.record();
        assert_eq!(record.acts.last(), Some(&(act, "theirs3".to_owned())));
        // My-mail did none of it.
        assert!(record.moved.is_empty(), "{act:?}");
        assert_eq!(
            hand.mailbox.is_there(&copy).await.unwrap(),
            StillThere::Gone,
            "{act:?}"
        );
        let (drafts, sent) = (hand.office.drafts(), &record.went);
        let is_sent = matches!(act, Act::Sent | Act::TextAndSent);
        assert_eq!(
            drafts.len(),
            usize::from(!is_sent && act != Act::Deleted),
            "{act:?}"
        );
        assert_eq!(sent.len(), usize::from(is_sent), "{act:?}");
        let mail = drafts.first().or(sent.first().map(|(_, mail)| mail));
        let Some(mail) = mail else {
            continue;
        };
        assert_eq!(
            mail.html.contains("theirs3"),
            matches!(act, Act::Text | Act::TextAndSent)
        );
        assert!(mail.html.contains("one") && mail.to.contains(&"bo@example.org".to_owned()));
        assert_eq!(
            mail.to.contains(&"theirs3@example.com".to_owned()),
            act == Act::Person
        );
        let files: Vec<_> = mail
            .files
            .iter()
            .map(|file| (file.name.as_str(), file.text()))
            .collect();
        match act {
            Act::File => assert_eq!(files, [("theirs3.txt", "theirs3.txt".to_owned())]),
            Act::Alike => assert_eq!(files[1], ("theirs2.txt", "theirs3.txt".to_owned())),
            _ => assert_eq!(files, []),
        }
        if is_sent {
            assert!(!sent[0].0 && hand.office.copy_of(&sent[0].1).is_some());
        }
        // What is done to one that is gone is not done.
        hand.office
            .act(copy.server_id.as_str(), Act::Text, "theirs4");
        assert_eq!(hand.office.record().acts.len(), record.acts.len());
    }
}

/// Right before the end of a message nobody can know of it any more; right after a look, or after the end, that is no excuse.
#[tokio::test]
async fn what_happens_around_a_moment_happens_there() {
    let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
    hand.saved(None, "one").await;
    hand.office
        .act_around(Moment::Send, false, Act::Text, "theirs1".to_owned());
    assert!(matches!(hand.send("two").await, Delivery::Accepted));
    assert!(hand.there()[0].contains("theirs1"));
    assert_eq!(hand.office.record().excused, ["theirs1"]);

    let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
    hand.saved(None, "one").await;
    hand.office
        .act_around(Moment::Send, false, Act::Sent, "theirs1".to_owned());
    assert!(matches!(hand.send("two").await, Delivery::Accepted));
    let record = hand.office.record();
    assert_eq!(
        record
            .went
            .iter()
            .map(|(is_ours, _)| *is_ours)
            .collect::<Vec<_>>(),
        [false, true]
    );
    assert_eq!(record.excused, ["theirs1", record.went[0].1.id.as_str()]);

    let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
    let copy = hand.saved(None, "one").await;
    hand.office
        .act_around(Moment::Look, false, Act::Text, "theirs1".to_owned());
    assert_eq!(
        hand.mailbox.is_there(&copy).await.unwrap(),
        StillThere::Gone
    );
    hand.office
        .act_around(Moment::Send, true, Act::Person, "theirs2".to_owned());
    assert!(matches!(hand.send("two").await, Delivery::Accepted));
    let record = hand.office.record();
    assert!(record.excused.is_empty(), "{:?}", record.excused);
    assert_eq!(record.acts.len(), 2);

    // Around a save: before it the old one is gone and both stay; after it the new one is another already.
    for capabilities in [EVERYTHING, BARE] {
        let hand = Hand::<false>::new(capabilities, Keeps::Nothing).await;
        let old = hand.saved(None, "one").await;
        hand.office
            .act_around(Moment::Write, false, Act::Text, "theirs1".to_owned());
        let _ = hand.save(Some(&old), "two").await;
        let there = hand.there().concat();
        assert!(
            there.contains("theirs1") && there.contains("two"),
            "{there}"
        );

        let hand = Hand::<false>::new(capabilities, Keeps::Nothing).await;
        hand.office
            .act_around(Moment::Make, true, Act::Text, "theirs1".to_owned());
        let _ = hand.save(None, "one").await;
        assert_eq!(hand.there(), ["<p>one</p><p>theirs1</p>"]);
    }
}

/// my-mail can end at each step of a sending and of a copy, and what was sent by then is known.
#[tokio::test]
async fn a_conversation_stands_still_where_it_is_told_to() {
    for (spot, skip, is_after, went) in [
        (Spot::Sender, 0, false, 0),
        (Spot::Recipient, 1, false, 0),
        (Spot::Data, 0, true, 0),
        (Spot::Inside, 0, true, 0),
        (Spot::End, 0, false, 0),
        (Spot::End, 0, true, 1),
    ] {
        let at = format!("{spot:?} {is_after}");
        let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
        let gate = hand.office.hold(spot, skip, is_after);
        let word = if spot == Spot::Inside { "long" } else { "one" };
        tokio::select! {
            end = hand.send(word) => panic!("{at}: {end:?}"),
            () = gate.reached() => {}
        }
        // The sending is given up here, as when my-mail is killed.
        assert_eq!(hand.went(), went, "{at}");
        assert_eq!(
            hand.is_marked.load(Ordering::SeqCst),
            spot == Spot::End,
            "{at}"
        );
        gate.open();
        let is_out = spot == Spot::End;
        hand.until(|hand| hand.went() == usize::from(is_out)).await;
    }
    for (is_after, count) in [(false, 0), (true, 1)] {
        let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
        let gate = hand.office.hold(Spot::Copy, 0, is_after);
        tokio::select! {
            end = hand.file("one") => panic!("{end:?}"),
            () = gate.reached() => {}
        }
        let sent = |hand: &Hand<false>| {
            hand.office
                .post(1)
                .imap
                .folder(SENT, |sent| sent.mails.len())
        };
        assert_eq!(sent(&hand), count);
        gate.open();
        hand.until(|hand| sent(hand) == 1).await;
    }
}

/// The post office's own troubles come through the wires, before the mark and after it.
#[tokio::test]
async fn a_trouble_at_the_outgoing_server_is_heard() {
    let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
    let office = hand.office.post(1);
    for (step, trouble) in [
        (Step::Greeting, Trouble::Cut),
        (Step::Greeting, Trouble::Later),
        (Step::SignIn, Trouble::Later),
        (Step::Sender, Trouble::Never),
        (Step::Recipient(1), Trouble::Never),
        (Step::Data, Trouble::Later),
        (Step::Inside(10), Trouble::Later),
        (Step::Inside(10), Trouble::Cut),
        (Step::End, Trouble::Never),
    ] {
        office.trouble(step, trouble);
        let is_inside = matches!(step, Step::Inside(_));
        let delivery = hand.send(if is_inside { "long" } else { "one" }).await;
        assert!(
            matches!(delivery, Delivery::NotSent(_)),
            "{step:?} {trouble:?}: {delivery:?}"
        );
        assert_eq!(office.end_troubles(), 0, "{step:?} {trouble:?}");
        assert_eq!(hand.went(), 0);
    }
    office.trouble(Step::End, Trouble::DoneAndCut);
    assert!(matches!(hand.send("one").await, Delivery::Unknown));
    let record = hand.office.record();
    assert_eq!((record.went.len(), record.unanswered), (1, 1));
}

/// What a draft of another program or of ours has is found in the way the mailbox is asked for it, and half of it is not all.
#[tokio::test]
async fn a_body_can_be_read_and_can_be_cut_short() {
    let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
    let client: Client<super::support::Tokens> = hand.mailbox.clone().into();
    let id = hand
        .office
        .put("<p>Shall we?</p>", &[("given.txt", b"given.txt")]);
    let id: ServerId = id.parse().unwrap();
    let body = client.body(&id).await.unwrap().unwrap();
    assert!(body.is_whole && body.content.contains("Shall we?"));
    let files = client.attachments(&id).await.unwrap();
    assert_eq!(files.len(), 1);
    let uid = id.as_str().rsplit('.').next().unwrap().parse().unwrap();
    hand.office.cut_short(1, INBOX, uid);
    // Either it says so, or it gives nothing.
    if let Ok(Some(body)) = client.body(&id).await {
        assert!(!body.is_whole);
    }
}

/// One draft can go from a server of one kind to one of the other.
#[tokio::test]
async fn the_second_account_can_be_at_microsoft() {
    let hand = Hand::<true>::new(EVERYTHING, Keeps::Nothing).await;
    let second = hand.office.second_account(&hand.bench).await;
    let tokens = hand.office.mailbox(2);
    assert!(matches!(
        hand.bench.client_of(second, &tokens),
        Client::Graph(_)
    ));
    hand.saved(None, "one").await;
    hand.bench.graph.put("m", "<p>two</p>", true, &[]);
    assert_eq!(hand.there(), ["<p>one</p>", "<p>two</p>"]);
    hand.office.act("m", Act::Sent, "theirs1");
    assert!(matches!(hand.send("three").await, Delivery::Accepted));
    let record = hand.office.record();
    let went: Vec<_> = record
        .went
        .iter()
        .map(|(is_ours, mail)| (*is_ours, mail.html.as_str()))
        .collect();
    assert_eq!(went, [(false, "<p>two</p>"), (true, "<p>three</p>")]);
    assert_eq!(record.acts, [(Act::Sent, "theirs1".to_owned())]);
    let (_, theirs) = &record.went[0];
    assert_eq!(
        hand.office.copy_of(theirs).map(|mail| mail.id),
        Some("m".to_owned())
    );
}

/// A promise that is broken is seen.
#[tokio::test]
async fn what_must_never_be_taken_is_told() {
    let is_seen = |office: &Office<false>, is_doubled| {
        catch_unwind(AssertUnwindSafe(|| World::check(office, is_doubled))).is_err()
    };
    let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
    for _ in 0..2 {
        assert!(!is_seen(&hand.office, false));
        assert!(matches!(hand.send("one").await, Delivery::Accepted));
    }
    assert!(is_seen(&hand.office, false));
    // The user wanted it a second time.
    assert!(!is_seen(&hand.office, true));

    // Somebody in Bcc is named in the text.
    let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
    let delivery = hand
        .send_to("di", &["bo@example.org", "di@example.org"])
        .await;
    assert!(matches!(delivery, Delivery::Accepted));
    assert!(is_seen(&hand.office, false));

    // Somebody in To is not on the envelope.
    let hand = Hand::<false>::new(EVERYTHING, Keeps::Nothing).await;
    assert!(matches!(
        hand.send_to("one", &["di@example.org"]).await,
        Delivery::Accepted
    ));
    assert!(is_seen(&hand.office, false));
}

/// Each thing that is written down about a parcel can be refused alone.
#[tokio::test]
async fn the_disk_refuses_one_thing_at_a_time() {
    let mut bench = Bench::new().await;
    bench.network.send_replace(Connectivity::Offline);
    let compose = bench.written("Hello").await;
    bench.sends(compose).await;
    bench.stop().await;
    let begin = "INSERT INTO parcels (id, draft_id, position, version, account_id, files, protection, internet_id, \
        written_at, utc_offset_minutes, sender, recipients, file, size, sha256, is_8bit, is_international) \
        SELECT 1, draft_id, 0, 1, (SELECT id FROM accounts), '', 'none', 'a@example.org', 1, 0, 'ann@example.org', \
        '[]', 'a', 8, zeroblob(32), 0, 0 FROM outbox";
    // What each does, in the order a mail goes through, and what is there before.
    let steps = [
        (Refusal::Seal, "DELETE FROM parcels", begin),
        (
            Refusal::Mark,
            "SELECT 1",
            "UPDATE parcels SET marked_at = 5",
        ),
        (
            Refusal::Settle,
            "UPDATE parcels SET marked_at = 5",
            "UPDATE parcels SET marked_at = NULL",
        ),
        (
            Refusal::Settle,
            "UPDATE parcels SET marked_at = 5",
            "UPDATE parcels SET state = 'unknown'",
        ),
        (
            Refusal::Again,
            "SELECT 1",
            "UPDATE parcels SET state = 'waiting', marked_at = NULL, may_be_out = 1",
        ),
        (
            Refusal::SetCopy,
            "UPDATE parcels SET state = 'sent', marked_at = 6",
            "UPDATE parcels SET copy = 'looking'",
        ),
        (Refusal::Unseal, "SELECT 1", "DELETE FROM parcels"),
    ];
    for (which, before, what) in steps {
        bench.try_execute(before).unwrap();
        for other in Refusal::OF_PARCELS {
            if other != which {
                bench.refuse(other);
            }
        }
        // The others do not stand in its way.
        bench.refuse(which);
        assert!(bench.try_execute(what).is_err(), "{which:?}");
        bench.allow(which);
        assert!(bench.try_execute(what).is_ok(), "{which:?}");
        for other in Refusal::OF_PARCELS {
            if other != which {
                bench.allow(other);
            }
        }
    }

    bench.execute(begin);
    let file = bench.data().join("drafts").join("a");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"12345678").unwrap();
    bench.cut_parcels();
    assert_eq!(std::fs::read(&file).unwrap(), b"1234");
}

/// The beginning of an attempt is refused while the mail stays in the outbox as it was, and it goes once there is room.
#[tokio::test]
async fn the_disk_refuses_that_an_attempt_begins() {
    let mut bench = Bench::new().await;
    bench.refuse(Refusal::Begin);
    let compose = bench.written("Hello").await;
    bench.send(WritingCommand::Send {
        compose,
        anyway: true,
    });
    bench.sends(compose).await;
    bench
        .until("it is refused", async || {
            let rows = bench.store.drafts().await.unwrap();
            rows.iter()
                .any(|row| row.outbox.is_some() && row.server.is_some())
        })
        .await;
    tokio::time::sleep(bench.config.retry_after * 3).await;
    assert!(bench.graph.sent().is_empty());
    bench.allow(Refusal::Begin);
    bench
        .notice(|notice| matches!(notice, Notice::Sent { .. }))
        .await;
    assert_eq!(bench.graph.sent().len(), 1);
}

/// The desk stands there: accounts, folders, and a hub that begins and ends.
#[tokio::test]
async fn my_mail_begins_and_ends_there() {
    Desk::<Office<false>>::new().await.leave().await;
    Desk::<Office<true>>::new().await.leave().await;
}
