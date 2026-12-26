//! Messages that are really signed and encrypted, opened with the real helper and our own keys ([`Opening`]).

use std::sync::Arc;
use std::time::SystemTime;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use my_mail_cms_envelope::Identity;
use my_mail_model::{MessageId, MessageProtection, Timestamp};
use my_mail_seal::OwnPgp;
use my_mail_seal::pgp::PublicKeys;
use my_mail_seal::protocol::Locked;
use my_mail_store::{
    AskPassphrase, BodyKind, KeptBody, KeyKind, KeyRef, KeySource, KeyStore, KeyWithdrawal,
    KeyWord, OwnKeyId, WhyWithdrawn,
};
use my_mail_trust::Kept;
use tokio::sync::Mutex;

use super::bench::{ME, WORDS, secret};
use crate::accounts::tests::support::{Door, FakeVault};
use crate::keys::entries::Entries;
use crate::keys::key_address;
use crate::keys::locksmith::{Helper, Locksmith, fingerprint, subkey};
use crate::keys::own::{Keys, addresses};
use crate::keys::workshop::{Forged, Workshop as _};
use crate::protection::{
    Again, Asked, CannotOpen, Doubt, EncryptionMark, FrameState, HowKnown, LookedUp, Opened,
    Opening, Opens as _, People, Protecting, ProtectionNotice as Notice, ProtectionView,
    Protects as _, Reading, SignatureMark as Mark, SubjectInside, ToKeep, Trying, Wish,
};

const PROGRAM: &str = env!("MY_MAIL_SEAL");
const MATEO: &str = "mateo@example.org";
/// What nobody but the reader sees.
const INSIDE: &str = "The code is 4711.";

/// Us with a key, and Mateo who writes.
struct Desk {
    _folder: tempfile::TempDir,
    vault: Arc<FakeVault>,
    keys: Keys<FakeVault, Helper>,
    opening: Opening<FakeVault>,
    me: OwnKeyId,
    mateo: Forged,
}

fn crlf(text: &str) -> String {
    text.replace('\n', "\r\n")
}

fn multipart(kind: &str, boundary: &str, parts: &[&str]) -> String {
    let parts: Vec<_> = parts
        .iter()
        .map(|part| format!("--{boundary}\n{part}\n"))
        .collect();
    let parts = parts.concat();
    format!("Content-Type: multipart/{kind}; boundary={boundary}\n\n{parts}--{boundary}--\n")
}

/// Mateo's mail around this.
fn mail(headers: &str, content: &str) -> String {
    let head = format!(
        "From: Mateo Ruiz <{MATEO}>\nTo: me@example.com\nSubject: ...\nMIME-Version: 1.0\n{headers}"
    );
    crlf(&(head + content))
}

fn encrypted(sealed: &[u8]) -> String {
    let data = String::from_utf8(sealed.to_vec()).unwrap();
    let version = "Content-Type: application/pgp-encrypted\n\nVersion: 1";
    let data = format!(
        "Content-Type: application/octet-stream\n\n{}",
        data.replace("\r\n", "\n")
    );
    multipart("encrypted", "enc", &[version, &data])
}

fn locked(key: &Forged) -> Locked {
    Locked {
        key: key.form.sealed.clone().into(),
        passphrase: secret(WORDS),
    }
}

impl Desk {
    async fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let store = KeyStore::open(folder.path()).await.unwrap();
        let vault = Arc::new(FakeVault::default());
        let entries = Entries::new(Arc::clone(&vault), Arc::new(Mutex::new(())));
        let smith = Locksmith::new(store.clone(), entries, Helper::at(PROGRAM));
        let keys = Keys::new(store, Arc::new(smith));
        let me = keys.make("Alex", ME, None).await.unwrap();
        let helper = Helper::at(PROGRAM);
        let now = SystemTime::now();
        let mateo = helper.make("Mateo", MATEO, &secret(WORDS), now).await;
        Self {
            _folder: folder,
            opening: Opening::new(Some(keys.clone()), helper),
            vault,
            keys,
            me,
            mateo: mateo.unwrap(),
        }
    }

    /// What Mateo encrypts for `readers` and himself, and signs.
    async fn seals_for(&self, content: &str, readers: &[u8], is_signed: bool) -> Vec<u8> {
        let mine = PublicKeys::read(&self.mateo.form.public).unwrap();
        let theirs = PublicKeys::read(readers).unwrap();
        let back = OwnPgp {
            own: locked(&self.mateo),
            parts: self.mateo.form.parts.iter().filter_map(subkey).collect(),
        };
        let all = PublicKeys::together([&mine, &theirs]);
        let own = is_signed.then(|| locked(&self.mateo));
        let (helper, now, content) = (Helper::at(PROGRAM), SystemTime::now(), crlf(content));
        let sealed = helper
            .seals()
            .seal_pgp(content.as_bytes(), own, &all, back, now);
        sealed.await.unwrap()
    }

    async fn seal(&self, content: &str, is_signed: bool) -> Vec<u8> {
        let form = self.keys.store.own_key(self.me).await.unwrap().form;
        self.seals_for(content, &form.public, is_signed).await
    }

    /// The header with which mail programs send their key along.
    fn brings_key(&self) -> String {
        let key = PublicKeys::read(&self.mateo.form.public).unwrap();
        let data = STANDARD.encode(key.all().concat());
        format!("Autocrypt: addr={MATEO}; keydata={data}\n")
    }

    /// A message with a subject of its own inside, a text and a file, with Mateo's key.
    async fn letter(&self) -> String {
        let text = format!("Content-Type: text/plain\n\n{INSIDE}");
        let file =
            "Content-Type: text/plain\nContent-Disposition: attachment; filename=codes.txt\n\n1234";
        let inside = format!(
            "From: Mateo Ruiz <{MATEO}>\nTo: me@example.com\nSubject: The new code\n{}",
            multipart("mixed", "in", &[&text, file]).replacen(
                "multipart/mixed;",
                "multipart/mixed; protected-headers=v1;",
                1
            )
        );
        mail(
            &self.brings_key(),
            &encrypted(&self.seal(&inside, true).await),
        )
    }

    async fn open(&self, asked: Asked) -> (Opened, ToKeep) {
        self.opening.open(asked).await.expect("it is protected")
    }

    async fn read(&self, source: &str) -> (Opened, ToKeep) {
        self.open(asked(source)).await
    }

    async fn say(&self, of: &Forged, word: KeyWord) {
        let (person, now) = (key_address(MATEO).unwrap(), Timestamp::now());
        let store = &self.keys.store;
        let said = store.say_of_peer_key(person, of.key.clone(), word, now);
        said.await.unwrap();
    }

    async fn said_now(&self, opened: &Opened) -> crate::protection::ProtectionView {
        match self.opening.say_again(opened).await {
            Again::Said(view) => *view,
            Again::Reopen => panic!("it is open"),
        }
    }
}

fn outer(content: &str) -> Arc<KeptBody> {
    Arc::new(KeptBody {
        kind: BodyKind::Text,
        content: content.to_owned(),
        reply_to: Vec::new(),
        bcc: Vec::new(),
        web_link: None,
        attachments: Vec::new(),
        meeting: None,
    })
}

fn asked(source: &str) -> Asked {
    Asked {
        message: MessageId::from_raw(1).unwrap(),
        source: Some(Arc::new(source.as_bytes().to_vec())),
        outer: outer(""),
        arrived: Timestamp::now(),
        account: ME.to_owned(),
        shown_from: None,
        chosen: Vec::new(),
        trying: None,
        wanted: Vec::new(),
    }
}

fn text(opened: &Opened) -> &str {
    opened.body.as_ref().expect("it is open").content.trim_end()
}

fn notice(opened: &Opened) -> &Notice {
    assert!(opened.view.is_closed && opened.body.is_none());
    opened.view.notice.as_ref().expect("it says why")
}

#[tokio::test]
async fn an_encrypted_message_opens_and_its_key_is_known_from_then_on() {
    let desk = Desk::new().await;
    let letter = desk.letter().await;
    let (opened, keep) = desk.read(&letter).await;
    assert_eq!(text(&opened), INSIDE);
    let view = &opened.view;
    assert_eq!(view.encryption, Some(EncryptionMark::Whole));
    assert_eq!(view.signature, Some(Mark::NotCompared { is_first: true }));
    assert_eq!(view.notice, Some(Notice::FirstKey));
    assert_eq!(view.details.kind, Some(KeyKind::OpenPgp));
    let signer = view.details.signer.as_ref().unwrap();
    assert_eq!(signer.key, desk.mateo.key);
    assert_eq!(signer.fingerprint, desk.mateo.facts.fingerprint);
    assert!(opened.is_encrypted() && opened.rules.is_offline);
    assert_eq!(view.other_sender, None);

    // Its file is in memory, under a name no server has.
    let body = opened.body.as_ref().unwrap();
    let file = &body.attachments[0].server_id;
    assert_eq!(body.attachments[0].name, "codes.txt");
    assert!(crate::protection::is_inside(file) && opened.has(file));
    assert_eq!(opened.file(file).as_deref(), Some(&b"1234"[..]));

    assert_eq!(keep.protection, MessageProtection::Encrypted);
    let subject = keep.subject.unwrap();
    assert_eq!(
        (subject.subject.as_str(), subject.is_hidden),
        ("The new code", true)
    );
    assert!(keep.key.is_some() && keep.chosen.is_empty());

    // The next one isn't the first any more.
    let (again, _) = desk.read(&letter).await;
    assert_eq!(
        again.view.signature,
        Some(Mark::NotCompared { is_first: false })
    );
    assert_eq!(again.view.notice, None);

    // What the user says of the key is seen without opening it again.
    desk.say(&desk.mateo, KeyWord::Same).await;
    let view = desk.said_now(&again).await;
    let Some(Mark::SignedBy { who, how, .. }) = &view.signature else {
        panic!("{:?}", view.signature);
    };
    assert_eq!((who.as_str(), *how), (MATEO, HowKnown::Compared));
    assert!(view.details.is_compared);
    desk.say(&desk.mateo, KeyWord::Other).await;
    let view = desk.said_now(&again).await;
    assert_eq!(view.signature, Some(Mark::NotTheirKey));
    assert_eq!(view.notice, Some(Notice::NotTheirKey));
}

#[tokio::test]
async fn a_new_key_in_place_of_a_compared_one_is_a_warning_with_its_day() {
    let mut desk = Desk::new().await;
    desk.read(&desk.letter().await).await;
    desk.say(&desk.mateo, KeyWord::Same).await;
    let words = secret(WORDS);
    let made = Helper::at(PROGRAM)
        .make("Mateo", MATEO, &words, SystemTime::now())
        .await;
    desk.mateo = made.unwrap();
    let (opened, _) = desk.read(&desk.letter().await).await;
    assert_eq!(opened.view.signature, Some(Mark::NewKey));
    let Some(Notice::KeyChanged { until: Some(_) }) = opened.view.notice else {
        panic!("{:?}", opened.view.notice);
    };
}

/// The key's own word that it was taken back came with a mail, and is known from then on. Made once with GnuPG, and its private key
/// thrown away.
#[tokio::test]
async fn what_a_mail_says_of_a_key_that_is_here_is_kept() {
    let desk = Desk::new().await;
    let signed = include_str!("withdrawn-signed.eml");
    let before = include_str!("withdrawn-before.b64").replace('\n', "");
    let before = STANDARD.decode(before).unwrap();
    let before = PublicKeys::read(&before).unwrap();
    let name = before.names()[0].unwrap();
    // As my-mail writes it.
    let before = before.all().concat();
    let key = my_mail_store::KeyRef::openpgp(my_mail_store::KeyName::new(name.bytes()).unwrap());
    // Nobody knows the key: it isn't kept for that.
    let (opened, _) = desk.read(signed).await;
    assert!(!matches!(
        opened.view.signature,
        Some(Mark::SignedBy { .. })
    ));
    assert!(
        desk.keys
            .store
            .peer_key(key.clone())
            .await
            .unwrap()
            .is_none()
    );

    let new = my_mail_store::NewPeerKey {
        key: key.clone(),
        public: before.clone(),
        above: Vec::new(),
        from: None,
        addresses: vec![key_address(MATEO).unwrap()],
        source: my_mail_store::KeySource::Mail,
        at: Timestamp::now(),
    };
    desk.keys.store.keep_peer_key(new).await.unwrap();
    desk.read(signed).await;
    let kept = desk.keys.store.peer_key(key.clone()).await.unwrap();
    let kept = kept.unwrap().public;
    assert!(kept.len() > before.len());
    // The same mail as it was sent before that brings the old copy, and nothing is forgotten.
    let start = signed.find("keydata=").unwrap();
    let end = start + signed[start..].find('\n').unwrap();
    let old = format!("keydata={}", STANDARD.encode(&before));
    let old = format!("{}{old}{}", &signed[..start], &signed[end..]);
    let (opened, _) = desk.read(&old).await;
    assert!(!matches!(
        opened.view.signature,
        Some(Mark::SignedBy { .. } | Mark::NotCompared { .. })
    ));
    let again = desk.keys.store.peer_key(key).await.unwrap().unwrap();
    assert_eq!(again.public, kept);
}

/// Whoever has a stolen key sends an old copy of it along.
#[tokio::test]
async fn a_key_that_was_taken_back_stays_so_when_an_old_copy_comes() {
    let desk = Desk::new().await;
    let letter = desk.letter().await;
    desk.read(&letter).await;
    desk.say(&desk.mateo, KeyWord::Same).await;
    let (before, _) = desk.read(&letter).await;
    assert!(matches!(before.view.signature, Some(Mark::SignedBy { .. })));
    let withdrawal = my_mail_store::KeyWithdrawal {
        key: desk.mateo.key.clone(),
        why: my_mail_store::WhyWithdrawn::Unsafe,
        since: None,
        source: my_mail_store::KeySource::PublicList,
        learnt_at: Timestamp::now(),
    };
    desk.keys.store.withdraw_key(withdrawal).await.unwrap();
    let (after, _) = desk.read(&letter).await;
    let was_good = matches!(after.view.signature, Some(Mark::SignedBy { .. }));
    assert!(!was_good, "{:?}", after.view.signature);
}

/// A server can find another address in the same `From` than we do. What stands on the screen is what the signature has to be of.
#[tokio::test]
async fn a_signature_of_another_than_the_one_shown_is_not_good() {
    let desk = Desk::new().await;
    desk.read(&desk.letter().await).await;
    desk.say(&desk.mateo, KeyWord::Same).await;
    let letter = desk.letter().await;
    let shown = |from: &str| Asked {
        shown_from: Some(from.to_owned()),
        ..asked(&letter)
    };
    let (same, _) = desk.open(shown(MATEO)).await;
    assert!(matches!(same.view.signature, Some(Mark::SignedBy { .. })));
    let (other, _) = desk.open(shown("the.boss@example.com")).await;
    let view = desk.said_now(&other).await;
    for said in [&other.view, &view] {
        assert!(
            said.signature == Some(Mark::SomebodyElse)
                && matches!(&said.notice, Some(Notice::OtherSigner(who)) if *who == [MATEO]),
            "{:?} {:?}",
            said.signature,
            said.notice
        );
    }
}

#[tokio::test]
async fn without_a_signature_nothing_is_said_of_one() {
    let desk = Desk::new().await;
    let inside = format!("Content-Type: text/plain\n\n{INSIDE}");
    let sealed = desk.seal(&inside, false).await;
    let (opened, _) = desk.read(&mail("", &encrypted(&sealed))).await;
    assert_eq!(text(&opened), INSIDE);
    assert_eq!(
        (&opened.view.signature, &opened.view.notice),
        (&None, &None)
    );
}

/// The same without a signature: Mara's encrypted text comes to somebody who sends it on, and the server names him. Quoted in an answer it
/// would go to him, readable.
#[tokio::test]
async fn nothing_goes_back_to_another_than_the_one_who_wrote_it() {
    let desk = Desk::new().await;
    for has_headers in [false, true] {
        let headers = if has_headers {
            format!("From: Mateo Ruiz <{MATEO}>\nCc: {ME}\nReply-To: {MATEO}\n")
        } else {
            String::new()
        };
        let kind = "Content-Type: text/plain; protected-headers=v1";
        let inside = format!("{headers}{kind}\n\n{INSIDE}");
        let letter = mail("", &encrypted(&desk.seal(&inside, false).await));
        let shown = |from: &str| Asked {
            shown_from: Some(from.to_owned()),
            ..asked(&letter)
        };
        // As it says itself.
        let (same, _) = desk.open(shown(MATEO)).await;
        assert!(!same.rules.is_never_quoted);
        assert_eq!(same.view.other_sender, None);
        assert_ne!(same.people, Some(People::default()));

        let (other, _) = desk.open(shown("mallory@example.net")).await;
        assert_eq!(text(&other), INSIDE);
        assert!(other.rules.is_never_quoted && other.rules.is_quoted_encrypted);
        assert_eq!(other.people, Some(People::default()));
        assert_eq!(other.body.as_ref().unwrap().reply_to, []);
        for view in [&other.view, &desk.said_now(&other).await] {
            assert_eq!(view.signature, None);
            assert_eq!(view.other_sender.as_deref(), Some(MATEO));
        }
    }
}

#[tokio::test]
async fn another_sender_inside_is_named() {
    let desk = Desk::new().await;
    let inside = format!(
        "From: The Bank <pay@bank.example>\nContent-Type: text/plain; protected-headers=v1\n\n{INSIDE}"
    );
    let source = mail("", &encrypted(&desk.seal(&inside, true).await));
    let (opened, _) = desk.read(&source).await;
    let named = opened.view.other_sender.unwrap();
    assert!(named.contains("pay@bank.example"), "{named}");
}

#[tokio::test]
async fn a_passphrase_is_asked_for_and_then_it_opens() {
    let desk = Desk::new().await;
    let letter = desk.letter().await;
    let words = secret(WORDS);
    let left = desk
        .keys
        .ask_when(AskPassphrase::AtStart, Some(&words))
        .await;
    assert!(left.unwrap().is_empty());
    let (opened, keep) = desk.read(&letter).await;
    let me = desk.me;
    assert_eq!(
        notice(&opened),
        &Notice::Unlock {
            key: me,
            is_wrong: false
        }
    );
    // What it hides is said by nothing that is kept.
    assert_eq!((keep.subject, keep.key), (None, None));
    let wrong = desk.keys.unlock(me, &secret("something else"), true).await;
    assert!(wrong.is_err());
    desk.keys.unlock(me, &words, true).await.unwrap();
    assert_eq!(text(&desk.read(&letter).await.0), INSIDE);
}

#[tokio::test]
async fn the_keyring_has_to_be_open() {
    let desk = Desk::new().await;
    let letter = desk.letter().await;
    desk.vault.set_door(Door::Locked);
    assert_eq!(notice(&desk.read(&letter).await.0), &Notice::KeyringLocked);
    // Opening a message shows no window of the system.
    assert_eq!(desk.vault.windows(), 0);
    desk.vault.set_door(Door::Missing);
    assert_eq!(notice(&desk.read(&letter).await.0), &Notice::KeyringMissing);
    desk.vault.set_door(Door::Open);
    assert_eq!(text(&desk.read(&letter).await.0), INSIDE);
}

#[tokio::test]
async fn a_message_for_somebody_else_opens_when_their_key_comes() {
    let desk = Desk::new().await;
    let form = desk.keys.store.own_key(desk.me).await.unwrap().form;
    let folder = tempfile::tempdir().unwrap();
    let backup = folder.path().join("key.asc");
    let words = secret(WORDS);
    desk.keys
        .back_up(desk.me, &words, backup.clone())
        .await
        .unwrap();
    desk.keys.remove(desk.me).await.unwrap();
    let inside = format!("Content-Type: text/plain\n\n{INSIDE}");
    let sealed = desk.seals_for(&inside, &form.public, true).await;
    let source = mail("", &encrypted(&sealed));
    let (opened, _) = desk.read(&source).await;
    assert_eq!(notice(&opened), &Notice::NoKey);

    let file = std::fs::read(&backup).unwrap()[..].into();
    let mine = crate::keys::own::addresses([ME]);
    desk.keys
        .bring_in(&file, &words, None, &mine)
        .await
        .unwrap();
    assert!(matches!(
        desk.opening.say_again(&opened).await,
        Again::Reopen
    ));
    assert_eq!(text(&desk.read(&source).await.0), INSIDE);
}

/// The message with one byte of what is encrypted changed, and one for which it isn't said for whom it is.
fn changed(armored: &[u8], change: impl FnOnce(&mut Vec<u8>)) -> Vec<u8> {
    let text = std::str::from_utf8(armored).unwrap().replace("\r\n", "\n");
    let (_, rest) = text.split_once("\n\n").unwrap();
    let data: String = rest
        .lines()
        .take_while(|line| !line.starts_with('=') && !line.starts_with('-'))
        .collect();
    let mut packets = STANDARD.decode(data).unwrap();
    change(&mut packets);
    let data = STANDARD.encode(packets);
    format!("-----BEGIN PGP MESSAGE-----\n\n{data}\n-----END PGP MESSAGE-----\n").into_bytes()
}

#[tokio::test]
async fn a_message_that_was_altered_stays_closed() {
    let desk = Desk::new().await;
    let inside = format!("Content-Type: text/plain\n\n{INSIDE}");
    let sealed = desk.seal(&inside, true).await;
    let sealed = changed(&sealed, |packets| {
        let near_the_end = packets.len() - 40;
        packets[near_the_end] ^= 1;
    });
    let (opened, keep) = desk.read(&mail("", &encrypted(&sealed))).await;
    assert_eq!(notice(&opened), &Notice::Damaged);
    assert!(keep.subject.is_none());
}

#[tokio::test]
async fn a_message_that_hides_for_whom_it_is_asks_for_the_key_once() {
    let desk = Desk::new().await;
    let other = desk
        .keys
        .make("Alex", "alex@example.org", None)
        .await
        .unwrap();
    let inside = format!("Content-Type: text/plain\n\n{INSIDE}");
    let sealed = desk.seal(&inside, true).await;
    let form = desk.keys.store.own_key(desk.me).await.unwrap().form;
    let sealed = changed(&sealed, |packets| {
        // Only the entries for us; the names of the keys stand in them as they are.
        for part in &form.parts {
            let name = fingerprint(&part.name).unwrap();
            let name = &name.bytes()[name.bytes().len() - 8..];
            let at = packets.windows(8).position(|eight| eight == name);
            if let Some(at) = at {
                packets[at..at + 8].fill(0);
            }
        }
    });
    let source = mail("", &encrypted(&sealed));
    let (opened, _) = desk.read(&source).await;
    let Notice::WhichKey { choices, tried } = notice(&opened) else {
        panic!("{:?}", opened.view.notice);
    };
    assert_eq!(tried.as_slice(), []);
    // That of the account comes first.
    let keys: Vec<_> = choices.iter().map(|choice| choice.key).collect();
    assert_eq!(keys, [desk.me, other]);
    let choice = &choices[0];
    assert_eq!(choice.address.as_deref(), Some(ME));
    assert!(choice.is_used && choice.made.is_some() && !choice.fingerprint.is_empty());

    let wrong = Trying {
        part: String::new(),
        key: other,
        choices: choices.clone(),
        tried: Vec::new(),
    };
    let asked_with = Asked {
        trying: Some(wrong),
        ..asked(&source)
    };
    let (still, _) = desk.open(asked_with).await;
    let Notice::WhichKey { tried, .. } = notice(&still) else {
        panic!("{:?}", still.view.notice);
    };
    assert_eq!(*tried, [other]);

    let trying = Trying {
        part: String::new(),
        key: desk.me,
        choices: choices.clone(),
        tried: Vec::new(),
    };
    let asked_with = Asked {
        trying: Some(trying),
        ..asked(&source)
    };
    let (opened, keep) = desk.open(asked_with).await;
    assert_eq!(text(&opened), INSIDE);
    // It is remembered, so that it isn't asked again.
    assert_eq!(keep.chosen.len(), 1);
    let next = Asked {
        chosen: keep.chosen,
        ..asked(&source)
    };
    assert_eq!(text(&desk.open(next).await.0), INSIDE);
}

#[tokio::test]
async fn an_encrypted_part_stands_in_a_frame() {
    let desk = Desk::new().await;
    let inside = |is_signed| {
        let desk = &desk;
        async move {
            let part = format!("Content-Type: text/plain\n\n{INSIDE}");
            encrypted(&desk.seal(&part, is_signed).await)
        }
    };
    let open = "Content-Type: text/plain\n\nAs agreed:";
    let parts = [&*inside(false).await, &*inside(true).await];
    let content = multipart("mixed", "out", &[open, parts[0], parts[1]]);
    let (opened, keep) = desk.read(&mail(&desk.brings_key(), &content)).await;
    assert_eq!(text(&opened), "As agreed:");
    assert_eq!(opened.view.encryption, Some(EncryptionMark::Partly));
    assert_eq!(
        (opened.view.is_closed, opened.is_encrypted()),
        (false, false)
    );
    assert_eq!(keep.protection, MessageProtection::Partly);
    let frames = &opened.view.frames;
    let said: Vec<_> = frames
        .iter()
        .map(|frame| match &frame.state {
            FrameState::Text(body) => (body.text.trim_end(), frame.is_signed),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(said, [(INSIDE, false), (INSIDE, true)]);
    // The closed forms aren't files beside them.
    assert_eq!(opened.body.as_ref().unwrap().attachments.as_slice(), []);
}

/// Signed as a whole, with one part in it that is encrypted: both are said, and the lock is not that of a whole message.
#[tokio::test]
async fn a_signed_message_with_an_encrypted_part_is_partly_encrypted() {
    let desk = Desk::new().await;
    let part = format!("Content-Type: text/plain\n\n{INSIDE}");
    let part = encrypted(&desk.seal(&part, false).await);
    let open = "Content-Type: text/plain\n\nAs agreed:";
    let entity = multipart("mixed", "in", &[open, &part]);
    let (helper, own, now) = (Helper::at(PROGRAM), locked(&desk.mateo), SystemTime::now());
    let bytes = crlf(&entity);
    let made = helper.seals().sign_pgp(bytes.as_bytes(), own, now).await;
    let made = String::from_utf8(made.unwrap()).unwrap();
    let signature = format!(
        "Content-Type: application/pgp-signature\n\n{}",
        made.replace("\r\n", "\n")
    );
    let kind = "signed; micalg=pgp-sha512; protocol=\"application/pgp-signature\"";
    let content = multipart(kind, "out", &[&entity, &signature]);
    let (opened, keep) = desk.read(&mail(&desk.brings_key(), &content)).await;
    assert_eq!(text(&opened), "As agreed:");
    assert_eq!(opened.view.encryption, Some(EncryptionMark::Partly));
    assert_eq!(
        opened.view.signature,
        Some(Mark::NotCompared { is_first: true })
    );
    assert_eq!(keep.protection, MessageProtection::Partly);
    assert!(!opened.is_encrypted() && !opened.view.is_closed);
    let [frame] = &opened.view.frames[..] else {
        panic!("one frame");
    };
    assert!(matches!(&frame.state, FrameState::Text(body) if body.text.trim_end() == INSIDE));
    // Said again after a word about the key, it is still so.
    let again = desk.said_now(&opened).await;
    assert_eq!(again.encryption, Some(EncryptionMark::Partly));
    assert_eq!(again.frames.len(), 1);
}

#[tokio::test]
async fn what_is_written_into_a_text_opens_when_it_is_asked_for() {
    let desk = Desk::new().await;
    let sealed = String::from_utf8(desk.seal(INSIDE, false).await).unwrap();
    let written = Asked {
        source: None,
        outer: outer(&format!("Here it is:\n{sealed}\nBye")),
        ..asked("")
    };
    let (opened, _) = desk.open(written.clone()).await;
    let [frame] = &opened.view.frames[..] else {
        panic!("one frame");
    };
    assert_eq!(frame.state, FrameState::Asks);
    assert!(!text(&opened).contains("BEGIN PGP"));
    let wanted = Asked {
        wanted: vec![frame.part.clone()],
        ..written
    };
    let (opened, _) = desk.open(wanted).await;
    let FrameState::Text(body) = &opened.view.frames[0].state else {
        panic!("{:?}", opened.view.frames[0].state);
    };
    assert_eq!(body.text.trim_end(), INSIDE);
}

/// Signed with S/MIME by a certificate that nobody vouches for: made once with OpenSSL, and its private key thrown away.
#[tokio::test]
async fn a_certificate_counts_when_the_user_compared_it() {
    let desk = Desk::new().await;
    let data = include_str!("signed-smime.b64");
    let source = mail(
        "",
        &format!(
            "Content-Type: application/pkcs7-mime; smime-type=signed-data\nContent-Transfer-Encoding: base64\n\n{data}"
        ),
    );
    let (opened, keep) = desk.read(&source).await;
    assert_eq!(text(&opened), "The minutes are final.");
    assert_eq!(
        opened.view.signature,
        Some(Mark::Doubtful(Doubt::Untrusted))
    );
    assert_eq!(keep.protection, MessageProtection::Signed);
    assert!(!opened.rules.is_offline && !opened.is_encrypted());
    let details = &opened.view.details;
    let signer = details.signer.as_ref().unwrap();
    assert_eq!(signer.name, "Mateo Ruiz García");
    assert_eq!(signer.addresses, [MATEO]);
    assert!(signer.until.is_some() && !details.can_look_up);
    assert_eq!(details.kind, Some(KeyKind::Smime));
    // Nobody is asked about it, whoever presses.
    assert!(!desk.opening.look_up(&opened).await);
}

/// "It isn't theirs" outlives the certificate, which is here again with the next mail.
#[tokio::test]
async fn a_certificate_that_is_not_theirs_stays_so_after_it_was_removed() {
    let desk = Desk::new().await;
    let data = include_str!("signed-smime.b64");
    let source = mail(
        "",
        &format!(
            "Content-Type: application/pkcs7-mime; smime-type=signed-data\nContent-Transfer-Encoding: base64\n\n{data}"
        ),
    );
    let (opened, _) = desk.read(&source).await;
    let key = opened.view.details.signer.as_ref().unwrap().key.clone();
    let public = include_str!("signed-smime.cer.b64").replace('\n', "");
    let mateo = crate::keys::key_address(MATEO).unwrap();
    let store = &desk.keys.store;
    let new = my_mail_store::NewPeerKey {
        key: key.clone(),
        public: STANDARD.decode(public).unwrap(),
        above: Vec::new(),
        from: None,
        addresses: vec![mateo.clone()],
        source: my_mail_store::KeySource::Mail,
        at: Timestamp::now(),
    };
    store.keep_peer_key(new).await.unwrap();
    let said = store.say_of_peer_key(mateo.clone(), key, KeyWord::Other, Timestamp::now());
    said.await.unwrap();
    let (opened, _) = desk.read(&source).await;
    assert_eq!(opened.view.signature, Some(Mark::NotTheirKey));
    store.remove_peer(mateo.clone()).await.unwrap();
    for _ in 0..2 {
        let (opened, _) = desk.read(&source).await;
        assert_eq!(opened.view.signature, Some(Mark::NotTheirKey));
        // The mail that brings it once more doesn't put it back.
        assert_eq!(store.peer_keys_of(mateo.clone()).await.unwrap(), []);
    }
}

#[tokio::test]
async fn without_the_helper_nothing_opens_and_it_is_said() {
    let desk = Desk::new().await;
    let letter = desk.letter().await;
    let gone = "/nowhere/my-mail-seal";
    let entries = Entries::new(Arc::clone(&desk.vault), Arc::new(Mutex::new(())));
    let smith = Locksmith::new(desk.keys.store.clone(), entries, Helper::at(gone));
    let keys = Keys::new(desk.keys.store.clone(), Arc::new(smith));
    let none = Opening::new(Some(keys), Helper::at(gone));
    let (opened, _) = none.open(asked(&letter)).await.unwrap();
    assert_eq!(notice(&opened), &Notice::CannotOpen(CannotOpen::NotHere));
}

/// By the name with which the words of a message are kept.
#[tokio::test]
async fn a_key_is_there_until_it_is_removed() {
    let desk = Desk::new().await;
    let (_, keep) = desk.read(&desk.letter().await).await;
    let name = keep.key.expect("a key opened it");
    assert!(desk.opening.has_key(name.clone()).await);
    assert!(!desk.opening.has_key(vec![1, 2, 3]).await);
    desk.keys.remove(desk.me).await.unwrap();
    assert!(!desk.opening.has_key(name.clone()).await);
    // Where no key can be opened there is none.
    let none = Opening::<FakeVault>::new(None, Helper::at(PROGRAM));
    assert!(!none.has_key(name).await);
}

#[tokio::test]
async fn an_ordinary_message_is_left_alone() {
    let desk = Desk::new().await;
    let plain = mail("", "Content-Type: text/plain\n\nHello");
    assert!(desk.opening.open(asked(&plain)).await.is_none());
    let text = Asked {
        source: None,
        outer: outer("Hello"),
        ..asked("")
    };
    assert!(desk.opening.open(text).await.is_none());
}

/// Whom an answer goes to and what the message is about, as `inside` says it: the headers in front of the text. Outside a server wrote
/// itself into `Reply-To` and `Cc`.
async fn answered(inside: &str, kind: &str) -> (Opened, ToKeep) {
    let desk = Desk::new().await;
    let inside = format!("{inside}Content-Type: text/plain; {kind}\n\n{INSIDE}");
    let sealed = desk.seal(&inside, true).await;
    let around = "Reply-To: thief@example.net\nCc: thief@example.net\n";
    let mut outside = KeptBody::clone(&outer(""));
    outside.reply_to = vec![person("thief@example.net")];
    let asked = Asked {
        outer: Arc::new(outside),
        ..asked(&mail(around, &encrypted(&sealed)))
    };
    desk.open(asked).await
}

fn person(address: &str) -> my_mail_model::Mailbox {
    my_mail_model::Mailbox {
        name: my_mail_model::DisplayName::default(),
        address: my_mail_model::ClaimedAddress::new(address),
    }
}

/// `[Reply-To, To, Cc]`, each address by itself.
fn named(opened: &Opened) -> Option<[Vec<&str>; 3]> {
    let people = opened.people.as_ref()?;
    let all = [&people.reply_to, &people.to, &people.cc];
    Some(all.map(|all| all.iter().map(|one| one.address.as_str()).collect()))
}

#[tokio::test]
async fn whom_an_answer_goes_to_is_what_the_message_says_inside() {
    let from = format!("From: Mateo Ruiz <{MATEO}>\nTo: {ME}\nCc: ines@example.org\n");
    let (opened, _) = answered(&from, "hp=\"cipher\"").await;
    assert_eq!(
        named(&opened),
        Some([vec![], vec![ME], vec!["ines@example.org"]])
    );
    // The text goes where the message says, too: nowhere else than to its sender.
    assert_eq!(opened.body.unwrap().reply_to, []);

    let elsewhere = format!("{from}Reply-To: office@example.org\n");
    let (opened, _) = answered(&elsewhere, "hp=\"cipher\"").await;
    assert_eq!(named(&opened).unwrap()[0], ["office@example.org"]);
    assert_eq!(
        opened.body.unwrap().reply_to,
        [person("office@example.org")]
    );

    // Another sender: nobody of those it names, and not the one a server wrote outside.
    let (opened, _) = answered(&from.replace(MATEO, "pay@bank.example"), "hp=\"cipher\"").await;
    assert_eq!(named(&opened), Some([vec![], vec![], vec![]]));
    assert_eq!(opened.body.unwrap().reply_to, []);

    // Only the subject was protected, as some programs did, or nothing: then there is only what stands outside.
    for (headers, kind) in [
        ("Subject: The code\n", "protected-headers=v1"),
        ("", "charset=utf-8"),
    ] {
        let (opened, _) = answered(headers, kind).await;
        assert_eq!(named(&opened), None);
        assert_eq!(opened.body.unwrap().reply_to, [person("thief@example.net")]);
    }
}

/// What it is about is known from inside whether the sender hid it or not. Encrypted, that one is shown; signed alone, only when the
/// signature is good, as nobody knows who wrote it before.
#[tokio::test]
async fn the_subject_inside_counts_and_only_a_hidden_one_is_hidden() {
    let inside = |is_hidden| {
        Some(SubjectInside {
            subject: my_mail_model::Subject::new("The code"),
            is_hidden,
        })
    };
    let headers = format!("From: {MATEO}\nSubject: The code\n");
    let (opened, keep) = answered(&headers, "hp=\"cipher\"").await;
    assert_eq!((opened.subject, keep.subject), (inside(true), inside(true)));
    // He wrote it outside as well, and a server changed that on the way.
    let open = format!("{headers}HP-Outer: Subject: The code\n");
    let (opened, keep) = answered(&open, "hp=\"cipher\"").await;
    assert_eq!(
        (opened.subject, keep.subject),
        (inside(false), inside(false))
    );
    // Signed alone it hides nothing.
    let desk = Desk::new().await;
    let entity = format!("{headers}Content-Type: text/plain; hp=\"clear\"\n\n{INSIDE}");
    let bytes = crlf(&entity);
    let helper = Helper::at(PROGRAM);
    let made = helper
        .seals()
        .sign_pgp(bytes.as_bytes(), locked(&desk.mateo), SystemTime::now());
    let made = String::from_utf8(made.await.unwrap()).unwrap();
    let signature = format!(
        "Content-Type: application/pgp-signature\n\n{}",
        made.replace("\r\n", "\n")
    );
    let kind = "signed; micalg=pgp-sha512; protocol=\"application/pgp-signature\"";
    let content = multipart(kind, "out", &[&entity, &signature]);
    let signed = mail(&desk.brings_key(), &content);
    let (opened, keep) = desk.read(&signed).await;
    assert!(!opened.view.signature.as_ref().unwrap().is_good());
    assert_eq!((&opened.subject, keep.subject), (&inside(false), None));
    // Once the key was compared it is, for the message that is open and for one that is opened then.
    desk.say(&desk.mateo, KeyWord::Same).await;
    let now = desk.said_now(&opened).await;
    assert!(now.signature.as_ref().unwrap().is_good());
    assert_eq!(opened.subject_beside(&now), inside(false).as_ref());
    assert_eq!(desk.read(&signed).await.1.subject, inside(false));
    // Where nothing inside says it, the one outside is not taken for it.
    let (opened, _) = answered("", "charset=utf-8").await;
    assert_eq!(opened.subject, None);
}

// ----- A company's certificates -----
//
// Made once with OpenSSL, and every private key thrown away: Example Company made the certificate of Example Office, and that one Mateo's.
// Both say where their lists are.

const OFFICE_LIST: &str = "http://lists.example.org/office.crl";
const COMPANY_LIST: &str = "http://lists.example.org/company.crl";
/// 5 December 2026: since then somebody has the key, by the list that says so.
const TAKEN_BACK: i64 = 1_796_428_800;
const STOLEN: Option<Mark> = Some(Mark::Doubtful(Doubt::WithdrawnUnsafe(Some(TAKEN_BACK))));

fn decoded(text: &str) -> Vec<u8> {
    STANDARD.decode(text.replace('\n', "")).unwrap()
}

/// Mateo's mail, signed with his certificate. The office's is in it, the company's isn't.
fn from_the_office() -> String {
    let data = include_str!("authority/signed.b64");
    mail(
        "",
        &format!(
            "Content-Type: application/pkcs7-mime; smime-type=signed-data\nContent-Transfer-Encoding: base64\n\n{data}"
        ),
    )
}

fn company() -> Vec<u8> {
    decoded(include_str!("authority/company.cer.b64"))
}

/// Nobody is taken back in it, and it is older than [`office_back`].
fn office_old() -> Vec<u8> {
    decoded(include_str!("authority/office-old.crl.b64"))
}

/// Somebody has Mateo's key.
fn office_back() -> Vec<u8> {
    decoded(include_str!("authority/office-back.crl.b64"))
}

fn company_good() -> Vec<u8> {
    decoded(include_str!("authority/company-good.crl.b64"))
}

/// Somebody has the office's key.
fn company_back() -> Vec<u8> {
    decoded(include_str!("authority/company-back.crl.b64"))
}

fn news(office: Vec<u8>, company: Vec<u8>) -> Kept {
    let mut news = Kept::default();
    news.put_list(OFFICE_LIST.to_owned(), office);
    news.put_list(COMPANY_LIST.to_owned(), company);
    news
}

/// Whether it is in order, and what is known of whether its certificate was taken back.
fn looked_up(view: &ProtectionView) -> Option<LookedUp> {
    match &view.signature {
        Some(Mark::SignedBy { looked_up, .. }) => Some(*looked_up),
        _ => None,
    }
}

impl Desk {
    async fn trusts_the_company(&self) -> my_mail_store::CompanyId {
        let store = &self.keys.store;
        let id = store.trust_company(company(), Timestamp::now()).await;
        id.unwrap()
    }

    /// We have a certificate too, so that one can write to who has only that.
    async fn has_a_certificate(&self) {
        let file = decoded(include_str!("me.p12.b64"))[..].into();
        let (words, mine) = (secret(WORDS), addresses([ME]));
        let came = self.keys.bring_in(&file, &words, None, &mine).await;
        assert_eq!(came.unwrap().keys.len(), 1);
    }

    /// Whether a mail to Mateo could be encrypted now. If not, it is because he has no key.
    async fn can_write_to_mateo(&self, by: &Protecting<FakeVault>) -> bool {
        let wish = Wish {
            account: ME.to_owned(),
            people: vec![MATEO.to_owned()],
            answers: None,
        };
        match by.standing(wish).await.unwrap().reading {
            Reading::Everybody { way, ask_first } => {
                assert!(way == KeyKind::Smime && ask_first.is_empty());
                true
            }
            Reading::Missing(who) => {
                assert_eq!(who, [MATEO]);
                false
            }
            _ => panic!("he has a certificate or none"),
        }
    }

    /// The same folder after my-mail was closed: nothing that was only in memory is there.
    fn started_again(&self) -> Opening<FakeVault> {
        Opening::new(Some(self.keys.clone()), Helper::at(PROGRAM))
    }
}

/// Whom the user trusts counts for the mail that is read, at once, and no longer once he takes that back.
#[tokio::test]
async fn a_company_the_user_trusts_vouches_for_who_signed() {
    let desk = Desk::new().await;
    let source = from_the_office();
    let (before, _) = desk.read(&source).await;
    assert_eq!(text(&before), "The minutes are final.");
    let nobody = Some(Mark::Doubtful(Doubt::Untrusted));
    assert_eq!(before.view.signature, nobody);
    assert!(!before.view.details.can_look_up);

    let id = desk.trusts_the_company().await;
    let now = desk.said_now(&before).await;
    let Some(Mark::SignedBy { who, how, .. }) = &now.signature else {
        panic!("{:?}", now.signature);
    };
    assert_eq!((who.as_str(), *how), (MATEO, HowKnown::Certified));
    assert_eq!(looked_up(&now), Some(LookedUp::NotYet));
    assert!(now.details.can_look_up);
    let (after, _) = desk.read(&source).await;
    assert_eq!(after.view.signature, now.signature);

    desk.keys.store.distrust_company(id).await.unwrap();
    assert_eq!(desk.said_now(&after).await.signature, nobody);
    assert_eq!(desk.read(&source).await.0.view.signature, nobody);
}

/// What was said while the user looked at the message is known for good, also when my-mail was closed since.
#[tokio::test]
async fn a_certificate_that_was_taken_back_stays_so_after_a_restart() {
    let desk = Desk::new().await;
    desk.trusts_the_company().await;
    let source = from_the_office();
    let (opened, _) = desk.read(&source).await;
    assert_eq!(looked_up(&opened.view), Some(LookedUp::NotYet));

    let back = news(office_back(), company_good());
    assert!(desk.opening.take(&opened, &back).await);
    let now = desk.said_now(&opened).await;
    assert_eq!(now.signature, STOLEN);
    let signer = now.details.signer.expect("it is still said whose it is");
    let kept = desk.keys.store.key_withdrawal(signer.key.clone()).await;
    let kept = kept.unwrap().unwrap();
    assert_eq!(
        (kept.why, kept.source),
        (WhyWithdrawn::Unsafe, KeySource::Authority)
    );
    assert_eq!(
        kept.since,
        Some(Timestamp::from_unix_millis(TAKEN_BACK * 1000))
    );

    let next = desk.started_again();
    let (again, _) = next.open(asked(&source)).await.unwrap();
    assert_eq!(again.view.signature, STOLEN);
    assert_eq!(again.view.details.signer.as_ref(), Some(&signer));
    assert!(!again.view.details.can_look_up);
    // Whoever sits on the way gives the list from before that day, which is a good one. It takes nothing away.
    next.take(&again, &news(office_old(), company_good())).await;
    let Again::Said(view) = next.say_again(&again).await else {
        panic!("it can be judged");
    };
    assert_eq!(view.signature, STOLEN);
}

/// The one above it was taken back, and that is written down of that one: whoever else has a certificate from there isn't believed
/// either, and Mateo's own isn't called stolen.
#[tokio::test]
async fn one_above_that_was_taken_back_counts_after_a_restart() {
    let desk = Desk::new().await;
    desk.trusts_the_company().await;
    let source = from_the_office();
    let (opened, _) = desk.read(&source).await;
    let back = news(office_old(), company_back());
    assert!(desk.opening.take(&opened, &back).await);
    let next = desk.started_again();
    let (again, _) = next.open(asked(&source)).await.unwrap();
    assert_eq!(again.view.signature, STOLEN);
    let signer = again.view.details.signer.unwrap();
    let store = &desk.keys.store;
    assert_eq!(
        store.key_withdrawal(signer.key.clone()).await.unwrap(),
        None
    );
    let back = store.withdrawn_certificates().await.unwrap();
    let [(office, WhyWithdrawn::Unsafe)] = &back[..] else {
        panic!("one was taken back");
    };
    assert_ne!(*office, signer.key);
}

/// By the office's word Mateo's certificate is his. Once the office's own was taken back nobody says so any more, and no mail is encrypted
/// for that key: at once, and after a restart.
#[tokio::test]
async fn nobody_is_written_to_by_the_word_of_one_that_was_taken_back() {
    let desk = Desk::new().await;
    desk.has_a_certificate().await;
    let protecting = Protecting::new(desk.keys.clone());
    assert!(!desk.can_write_to_mateo(&protecting).await);
    desk.trusts_the_company().await;
    let (opened, _) = desk.read(&from_the_office()).await;
    assert!(desk.can_write_to_mateo(&protecting).await);
    // It was looked up, and all is well.
    let good = news(office_old(), company_good());
    assert!(desk.opening.take(&opened, &good).await);
    assert!(desk.can_write_to_mateo(&protecting).await);

    let desk = Desk::new().await;
    desk.has_a_certificate().await;
    desk.trusts_the_company().await;
    let protecting = Protecting::new(desk.keys.clone());
    let (opened, _) = desk.read(&from_the_office()).await;
    assert!(desk.can_write_to_mateo(&protecting).await);
    let back = news(office_old(), company_back());
    assert!(desk.opening.take(&opened, &back).await);
    assert!(!desk.can_write_to_mateo(&protecting).await);
    let next = Protecting::new(desk.keys.clone());
    assert!(!desk.can_write_to_mateo(&next).await);
}

/// Somebody renews with the same key, and the old certificate is taken back without a word about the key: the new one is as good as before,
/// for what he signs, for those he vouches for, and for whom one writes to. Only that somebody else has the key is said of both.
#[tokio::test]
async fn a_certificate_counts_though_another_with_its_key_was_taken_back() {
    for is_the_office in [false, true] {
        let desk = Desk::new().await;
        desk.has_a_certificate().await;
        desk.trusts_the_company().await;
        let protecting = Protecting::new(desk.keys.clone());
        let source = from_the_office();
        let (opened, _) = desk.read(&source).await;
        let signer = opened.view.details.signer.unwrap();
        let store = &desk.keys.store;
        let kept = store.peer_key(signer.key).await.unwrap().unwrap();
        let of = if is_the_office {
            &kept.above[0]
        } else {
            &kept.public
        };
        let key = Identity::of_certificate(of).unwrap().key;
        let older = KeyRef::smime(&key, b"the certificate before this one");
        for (why, is_good) in [
            (WhyWithdrawn::Retired, true),
            (WhyWithdrawn::Other, true),
            (WhyWithdrawn::Unsafe, false),
        ] {
            let withdrawal = KeyWithdrawal {
                key: older.clone(),
                why,
                since: Some(Timestamp::from_unix_millis(TAKEN_BACK * 1000)),
                source: KeySource::Authority,
                learnt_at: Timestamp::now(),
            };
            store.withdraw_key(withdrawal).await.unwrap();
            let (now, _) = desk.read(&source).await;
            assert_eq!(looked_up(&now.view).is_some(), is_good, "{why:?}");
            assert_eq!(now.view.signature == STOLEN, !is_good, "{why:?}");
            let can_write = desk.can_write_to_mateo(&protecting).await;
            assert_eq!(can_write, is_good, "{why:?} {is_the_office}");
        }
    }
}

/// Nothing that is no word of the authority is an answer, and none takes the place of one.
#[tokio::test]
async fn what_is_no_answer_leaves_the_question_open() {
    let desk = Desk::new().await;
    desk.trusts_the_company().await;
    let source = from_the_office();
    for bad in [
        Kept::default(),
        // An empty sequence, and good lists in the wrong places.
        news(vec![0x30, 0], company_good()),
        news(company_good(), company_good()),
        news(office_old(), office_old()),
    ] {
        let opening = desk.started_again();
        let (opened, _) = opening.open(asked(&source)).await.unwrap();
        assert!(!opening.take(&opened, &bad).await);
        let Again::Said(now) = opening.say_again(&opened).await else {
            panic!("it can be judged");
        };
        assert_eq!(looked_up(&now), Some(LookedUp::NotYet));
        assert!(now.details.can_look_up && now.details.looked_up_at.is_none());
    }
    let (opened, _) = desk.read(&source).await;
    // What is good of it is kept, and with the rest there is an answer.
    let half = news(vec![0x30, 0], company_good());
    assert!(!desk.opening.take(&opened, &half).await);
    let rest = news(office_old(), vec![0x30, 0]);
    assert!(desk.opening.take(&opened, &rest).await);
    let now = desk.said_now(&opened).await;
    assert_eq!(looked_up(&now), Some(LookedUp::NotWithdrawn));
    assert!(now.details.looked_up_at.is_some());
    // Rubbish afterwards changes nothing.
    let rubbish = news(vec![0x30, 0], vec![0x30, 0]);
    assert!(desk.opening.take(&opened, &rubbish).await);
    let now = desk.said_now(&opened).await;
    assert_eq!(looked_up(&now), Some(LookedUp::NotWithdrawn));
    let store = &desk.keys.store;
    assert_eq!(store.withdrawn_certificates().await.unwrap(), []);
}

/// One that is only no longer used still counts for what it signed before that.
#[tokio::test]
async fn a_key_that_was_retired_after_it_signed_still_counts() {
    let desk = Desk::new().await;
    let letter = desk.letter().await;
    desk.read(&letter).await;
    desk.say(&desk.mateo, KeyWord::Same).await;
    let withdrawn = async |since: i64| {
        let withdrawal = KeyWithdrawal {
            key: desk.mateo.key.clone(),
            why: WhyWithdrawn::Retired,
            since: Some(Timestamp::from_unix_millis(since)),
            source: KeySource::PublicList,
            learnt_at: Timestamp::now(),
        };
        desk.keys.store.withdraw_key(withdrawal).await.unwrap();
        desk.read(&letter).await.0.view.signature
    };
    let now = Timestamp::now().unix_millis();
    let after = withdrawn(now + 86_400_000).await;
    assert!(matches!(after, Some(Mark::SignedBy { .. })), "{after:?}");
    let before = withdrawn(now - 30 * 86_400_000).await;
    let is_retired = matches!(
        before,
        Some(Mark::Doubtful(Doubt::WithdrawnRetired(Some(_))))
    );
    assert!(is_retired, "{before:?}");
}
