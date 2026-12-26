//! What is written, encrypted and signed by the real helper, and opened again by it.
//!
//! `me.p12.b64`, `mateo.cer.b64` and `company.cer.b64` were made for these tests with `openssl` and are of nobody.

use std::sync::Arc;
use std::time::SystemTime;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use my_mail_compose::Recipient;
use my_mail_mime::{Attached, Outgoing, Readers, Seed, SentTime};
use my_mail_model::{Subject, Timestamp};
use my_mail_store::{
    KeyKind, KeyRef, KeySource, KeyStore, KeyWord, NewPeerKey, OwnKeyId, Protection,
};
use tokio::sync::Mutex;

use super::bench::{ME, WORDS, secret};
use crate::accounts::tests::support::{Door, FakeVault};
use crate::keys::entries::Entries;
use crate::keys::locksmith::{Helper, Locksmith};
use crate::keys::own::{Keys, addresses};
use crate::keys::workshop::Workshop as _;
use crate::keys::{NoPassphrase, key_address};
use crate::protection::{
    NotProtected, OwnState, Protecting, Protects, Reading, Unsure, Wish, WithoutKeys,
};

const PROGRAM: &str = env!("MY_MAIL_SEAL");
const MATEO: &str = "mateo@example.org";
const PRIYA: &str = "priya@example.net";
const TEXT: &str = "The plan stays between us.";

fn decoded(text: &str) -> Vec<u8> {
    STANDARD.decode(text.replace('\n', "")).unwrap()
}

struct Desk {
    folder: tempfile::TempDir,
    vault: Arc<FakeVault>,
    keys: Keys<FakeVault, Helper>,
    protecting: Protecting<FakeVault>,
}

impl Desk {
    async fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let store = KeyStore::open(folder.path()).await.unwrap();
        let vault = Arc::new(FakeVault::default());
        let entries = Entries::new(Arc::clone(&vault), Arc::new(Mutex::new(())));
        let smith = Locksmith::new(store.clone(), entries, Helper::at(PROGRAM));
        let keys = Keys::new(store, Arc::new(smith));
        Self {
            folder,
            vault,
            protecting: Protecting::new(keys.clone()),
            keys,
        }
    }

    async fn with_pgp() -> (Self, OwnKeyId) {
        let desk = Self::new().await;
        let key = desk.keys.make("Alex", ME, None).await.unwrap();
        (desk, key)
    }

    async fn with_certificate() -> Self {
        let desk = Self::new().await;
        let file = decoded(include_str!("me.p12.b64"))[..].into();
        let mine = addresses([ME]);
        let words = secret(WORDS);
        let came = desk.keys.bring_in(&file, &words, None, &mine);
        assert_eq!(came.await.unwrap().keys.len(), 1);
        desk
    }

    async fn keep(&self, address: &str, key: KeyRef, public: Vec<u8>, at: i64) -> KeyRef {
        let new = NewPeerKey {
            key: key.clone(),
            public,
            above: Vec::new(),
            from: None,
            addresses: vec![key_address(address).unwrap()],
            source: KeySource::Mail,
            at: Timestamp::from_unix_millis(at),
        };
        self.keys.store.keep_peer_key(new).await.unwrap();
        key
    }

    /// Somebody writes to us for the first time, with a key of OpenPGP.
    async fn meets(&self, address: &str, at: i64) -> KeyRef {
        let (words, now) = (secret(WORDS), SystemTime::now());
        let helper = Helper::at(PROGRAM);
        let made = helper.make("Somebody", address, &words, now).await.unwrap();
        self.keep(address, made.key, made.form.public, at).await
    }

    /// From now on this table can't be read.
    fn hide(&self, table: &str) {
        let place = self.folder.path().join("keys/keys.db");
        let there = rusqlite::Connection::open(place).unwrap();
        let sql = format!("ALTER TABLE {table} RENAME TO hidden_{table}");
        there.execute_batch(&sql).unwrap();
    }

    async fn reading(&self, people: &[&str]) -> Reading {
        self.protecting
            .standing(wish(people))
            .await
            .unwrap()
            .reading
    }

    /// A mail to these, made whole and as text.
    async fn makes(
        &self,
        protection: Protection,
        (to, bcc): (&[&str], &[&str]),
        cover: Readers,
        readers: &[&str],
    ) -> Result<String, NotProtected> {
        let all: Vec<_> = [to, bcc].concat();
        let ready = self.protecting.prepare(wish(&all), protection, Vec::new());
        let ready = ready.await?;
        let readers = readers.iter().map(|one| (*one).to_owned()).collect();
        let made = self
            .protecting
            .protect(&ready, mail(to, bcc), cover, readers);
        Ok(String::from_utf8(made.await?).unwrap())
    }
}

fn wish(people: &[&str]) -> Wish {
    Wish {
        account: ME.to_owned(),
        people: people.iter().map(|one| (*one).to_owned()).collect(),
        answers: None,
    }
}

fn person(address: &str) -> Recipient {
    Recipient::new("", address.parse::<my_mail_model::EmailAddress>().unwrap())
}

fn mail(to: &[&str], bcc: &[&str]) -> Outgoing {
    let people = |all: &[&str]| all.iter().map(|one| person(one)).collect::<Vec<_>>();
    let mut draft = my_mail_compose::Draft::new(
        my_mail_compose::Sender {
            account: my_mail_model::AccountId::from_bytes([7; 16]).unwrap(),
            address: person(ME),
        },
        my_mail_compose::DraftSignature::None,
    );
    draft.to = people(to)
        .into_iter()
        .map(my_mail_compose::RecipientEntry::from)
        .collect();
    draft.bcc = people(bcc)
        .into_iter()
        .map(my_mail_compose::RecipientEntry::from)
        .collect();
    draft.subject = Subject::new("Salary bands");
    draft.written = my_mail_compose::Fragment::from_text(TEXT);
    let body = draft.body();
    let time = SentTime::new(Timestamp::now(), 0);
    let none = |_: &_| Attached::File(my_mail_mime::FileContent::Bytes(Vec::new()));
    Outgoing::from_draft(&draft, body, time, Seed::random().unwrap(), none).unwrap()
}

#[tokio::test]
async fn a_draft_is_closed_for_its_writer_and_opens_with_either_kind_of_key() {
    for desk in [Desk::with_pgp().await.0, Desk::with_certificate().await] {
        let closed = desk.protecting.close(ME.to_owned(), TEXT.into()).await;
        let closed = closed.unwrap().bytes;
        assert!(!closed.windows(8).any(|some| some == &TEXT.as_bytes()[..8]));
        let opened = desk.protecting.open(closed.clone()).await.unwrap();
        assert_eq!(opened, TEXT.as_bytes());
        // Nobody else opens it, and neither do we when our key is gone.
        let other = Desk::with_pgp().await.0;
        let opened = other.protecting.open(closed).await;
        assert!(matches!(opened, Err(NotProtected::Unreadable)));
    }
    let desk = Desk::new().await;
    let closed = desk.protecting.close(ME.to_owned(), TEXT.into()).await;
    assert!(matches!(closed, Err(NotProtected::NoKeyOfOurs)));
    let opened = desk.protecting.open(b"anything".to_vec()).await;
    assert!(matches!(opened, Err(NotProtected::Unreadable)));
}

#[tokio::test]
async fn who_can_read_it_is_told_for_each_kind_of_key() {
    let (desk, key) = Desk::with_pgp().await;
    let none = desk.protecting.standing(wish(&[])).await.unwrap();
    assert_eq!(none.own, OwnState::Ready { key, waits: None });
    assert!(matches!(none.reading, Reading::Nobody));
    let missing = |who: &str| Reading::Missing(vec![who.to_owned()]);
    assert!(desk.reading(&[MATEO]).await == missing(MATEO));

    let first = desk.meets(MATEO, 1).await;
    let everybody = |ask_first| Reading::Everybody {
        way: KeyKind::OpenPgp,
        ask_first,
    };
    assert!(desk.reading(&[MATEO]).await == everybody(Vec::new()));
    assert!(desk.reading(&[MATEO, PRIYA]).await == missing(PRIYA));

    // Compared, and then another one comes: nobody knows whose that is.
    let mateo = key_address(MATEO).unwrap();
    let (word, now) = (KeyWord::Same, Timestamp::now());
    let said = desk
        .keys
        .store
        .say_of_peer_key(mateo.clone(), first, word, now);
    said.await.unwrap();
    desk.meets(MATEO, 5).await;
    let reading = desk.reading(&[MATEO]).await;
    let Reading::Everybody { ask_first, .. } = reading else {
        panic!("he has a key");
    };
    assert_eq!(ask_first[0].0, MATEO);
    let refused = desk
        .protecting
        .prepare(wish(&[MATEO]), Protection::Encrypted, Vec::new());
    assert!(matches!(refused.await, Err(NotProtected::AskFirst(who)) if who == [MATEO]));
    let agreed = vec![ask_first[0].1.clone()];
    let ready = desk
        .protecting
        .prepare(wish(&[MATEO]), Protection::Encrypted, agreed);
    assert!(ready.await.is_ok());

    // Always, only when it is so of everybody.
    desk.keys.store.always_encrypt(mateo, true).await.unwrap();
    let one = desk.protecting.standing(wish(&[MATEO])).await.unwrap();
    let two = desk
        .protecting
        .standing(wish(&[MATEO, PRIYA]))
        .await
        .unwrap();
    assert!(one.always && !two.always);
}

/// However an address is written, its key is found: whoever has one doesn't count as without.
#[tokio::test]
async fn an_address_that_is_written_in_another_way_has_the_same_key() {
    let desk = Desk::new().await;
    let own = "J\u{f6}rg@M\u{fc}nchen.example";
    let key = desk.keys.make("J\u{f6}rg", own, None).await.unwrap();
    desk.meets("zo\u{eb}@b\u{fc}cher.example", 1).await;
    for (account, person) in [
        (own, "ZO\u{cb}@B\u{dc}CHER.example"),
        (
            "J\u{d6}RG@xn--mnchen-3ya.example",
            "zoe\u{308}@xn--bcher-kva.example",
        ),
    ] {
        let wish = |who: &str| Wish {
            account: account.to_owned(),
            people: vec![who.to_owned()],
            answers: None,
        };
        let standing = desk.protecting.standing(wish(person)).await.unwrap();
        assert_eq!(standing.own, OwnState::Ready { key, waits: None });
        assert!(
            matches!(standing.reading, Reading::Everybody { .. }),
            "{person}"
        );
        // One that only looks the same is somebody else.
        let other = "zoe@b\u{fc}cher.example";
        let standing = desk.protecting.standing(wish(other)).await.unwrap();
        assert!(standing.reading == Reading::Missing(vec![other.to_owned()]));
    }
}

/// "Send it along with my messages", on and off.
#[tokio::test]
async fn our_key_goes_along_only_if_the_user_wants_it() {
    let (desk, key) = Desk::with_pgp().await;
    desk.meets(MATEO, 1).await;
    for goes_along in [true, false] {
        let set = desk
            .keys
            .store
            .choose_for_own_key(key, move |choices| choices.goes_along = goes_along);
        set.await.unwrap();
        for protection in [Protection::Signed, Protection::Encrypted] {
            let made = desk.makes(protection, (&[MATEO], &[]), Readers::ToAndCc, &[MATEO]);
            let has_it = made.await.unwrap().contains("\r\nAutocrypt:");
            assert_eq!(has_it, goes_along, "{protection:?}");
        }
    }
}

/// The version of an encrypted draft for its server, by the real program.
#[tokio::test]
async fn a_draft_for_the_server_can_be_read_by_its_writer_alone() {
    for desk in [Desk::with_pgp().await.0, Desk::with_certificate().await] {
        let message = mail(&[MATEO], &[PRIYA]);
        let id = message.message_id().unwrap().as_str().to_owned();
        let made = desk
            .protecting
            .draft(ME.to_owned(), message, [0xab; 16], b"a note".to_vec());
        let made = made.await.unwrap();
        let text = String::from_utf8(made.clone()).unwrap();
        assert!(text.contains(MATEO) && text.contains(&id), "{text}");
        assert!(text.contains("Subject: [...]"), "{text}");
        assert!(text.contains(&"ab".repeat(16)), "{text}");
        let note = STANDARD.encode("a note");
        for inside in [PRIYA, "Salary", TEXT, "\r\nBcc", "Autocrypt", note.as_str()] {
            assert!(!text.contains(inside), "{inside}: {text}");
        }

        let mime = my_mail_mime::Mime::read(made).unwrap();
        let data = match mime.message().protection().unwrap() {
            my_mail_mime::Protection::PgpEncrypted { data }
            | my_mail_mime::Protection::Smime { data, .. } => data.decode(),
            my_mail_mime::Protection::Signed { .. } => panic!("it is encrypted"),
        };
        let other = Desk::with_pgp().await.0;
        assert!(other.protecting.open(data.clone()).await.is_err());
        let opened = desk.protecting.open(data).await.unwrap();
        let inside = String::from_utf8(opened).unwrap();
        for part in [
            MATEO,
            PRIYA,
            "Salary bands",
            TEXT,
            id.as_str(),
            note.as_str(),
        ] {
            assert!(inside.contains(part), "{part}: {inside}");
        }
    }
    let desk = Desk::new().await;
    let made = desk
        .protecting
        .draft(ME.to_owned(), mail(&[MATEO], &[]), [1; 16], Vec::new());
    assert!(matches!(made.await, Err(NotProtected::NoKeyOfOurs)));
}

#[tokio::test]
async fn a_certificate_counts_when_somebody_vouches_for_it_and_not_beside_a_key() {
    let desk = Desk::with_certificate().await;
    let public = decoded(include_str!("mateo.cer.b64"));
    let identity = my_mail_cms_envelope::Identity::of_certificate(&public).unwrap();
    let key = KeyRef::smime(&identity.key, &public);
    desk.keep(MATEO, key, public, 1).await;
    // It stands there, and nobody says that it is his.
    assert!(desk.reading(&[MATEO]).await == Reading::Missing(vec![MATEO.to_owned()]));
    let company = decoded(include_str!("company.cer.b64"));
    let trusted = desk.keys.store.trust_company(company, Timestamp::now());
    trusted.await.unwrap();
    let everybody = Reading::Everybody {
        way: KeyKind::Smime,
        ask_first: Vec::new(),
    };
    assert!(desk.reading(&[MATEO]).await == everybody);

    let made = desk.makes(
        Protection::Encrypted,
        (&[MATEO], &[]),
        Readers::ToAndCc,
        &[MATEO],
    );
    let made = made.await.unwrap();
    assert!(made.contains("application/pkcs7-mime") && made.contains("Subject: Salary bands"));
    assert!(!made.contains(TEXT));
    let signed = desk.makes(Protection::Signed, (&[MATEO], &[]), Readers::ToAndCc, &[]);
    let signed = signed.await.unwrap();
    assert!(signed.contains("multipart/signed") && signed.contains(TEXT));

    // Priya has a key and no certificate, and we have only one of these.
    desk.meets(PRIYA, 1).await;
    let ours = Reading::NoCommonWay {
        certificate: Vec::new(),
        key: vec![PRIYA.to_owned()],
    };
    assert!(desk.reading(&[PRIYA]).await == ours);
    let made = desk.makes(
        Protection::Encrypted,
        (&[PRIYA], &[]),
        Readers::ToAndCc,
        &[PRIYA],
    );
    assert!(matches!(made.await, Err(NotProtected::NoCommonWay)));
}

#[tokio::test]
async fn what_is_made_names_nobody_in_bcc_to_the_others() {
    let (desk, _) = Desk::with_pgp().await;
    desk.meets(MATEO, 1).await;
    desk.meets(PRIYA, 1).await;
    let (all, one) = ((&[MATEO][..], &[PRIYA][..]), person(PRIYA));
    let first = desk.makes(Protection::Encrypted, all, Readers::ToAndCc, &[MATEO]);
    let first = first.await.unwrap();
    assert!(first.contains("multipart/encrypted") && first.contains("Autocrypt:"));
    assert!(!first.contains(PRIYA) && !first.contains("Salary") && !first.contains(TEXT));
    let second = desk.makes(Protection::Encrypted, all, Readers::OneOfBcc(one), &[PRIYA]);
    let second = second.await.unwrap();
    assert!(second.contains(PRIYA) && !second.contains(MATEO));

    // Each has as many keys in it as people read it: the one in Bcc doesn't stand in the key list of the first.
    for made in [&first, &second] {
        let from = made.find("-----BEGIN PGP MESSAGE").unwrap();
        let sealed = made[from..]
            .split_inclusive("-----END PGP MESSAGE-----")
            .next();
        let read = my_mail_seal::pgp::Message::read(sealed.unwrap().as_bytes()).unwrap();
        assert_eq!(read.readers(), 2);
    }
    // Priya's key is removed: all of it stops.
    let priya = key_address(PRIYA).unwrap();
    desk.keys.store.remove_peer(priya).await.unwrap();
    let made = desk
        .makes(Protection::Encrypted, all, Readers::ToAndCc, &[MATEO])
        .await;
    assert!(matches!(made, Err(NotProtected::Missing(who)) if who == [PRIYA]));
}

#[tokio::test]
async fn without_the_credential_store_nothing_is_made_and_it_is_said_why() {
    let (desk, key) = Desk::with_pgp().await;
    desk.meets(MATEO, 1).await;
    desk.vault.set_door(Door::Locked);
    let standing = desk.protecting.standing(wish(&[MATEO])).await.unwrap();
    assert!(matches!(
        standing.own,
        OwnState::Ready { key: one, waits: Some(NoPassphrase::Store(_)) } if one == key
    ));
    let made = desk.makes(
        Protection::Encrypted,
        (&[MATEO], &[]),
        Readers::ToAndCc,
        &[MATEO],
    );
    assert!(matches!(made.await, Err(NotProtected::Locked(..))));
    let closed = desk.protecting.close(ME.to_owned(), TEXT.into()).await;
    assert!(matches!(closed, Err(NotProtected::Locked(..))));
}

#[tokio::test]
async fn a_passphrase_that_is_asked_for_stays_while_a_mail_needs_it() {
    let desk = Desk::new().await;
    let words = secret(WORDS);
    let rule = my_mail_store::AskPassphrase::EveryTime;
    desk.keys.ask_when(rule, None).await.unwrap();
    let key = desk.keys.make("Alex", ME, Some(&words)).await.unwrap();
    let asks = |state: &OwnState| {
        matches!(
            state,
            OwnState::Ready {
                waits: Some(NoPassphrase::Ask),
                ..
            }
        )
    };
    let standing = async || desk.protecting.standing(wish(&[])).await.unwrap().own;
    assert!(asks(&standing().await));
    let wrong = desk
        .protecting
        .unlock(key, Some((secret("another one"), false)));
    assert!(matches!(
        wrong.await,
        Err(NotProtected::Locked(its, NoPassphrase::Ask)) if its == key
    ));
    desk.protecting
        .unlock(key, Some((words, false)))
        .await
        .unwrap();
    // Used again and again, though the setting is "every time": it is one mail.
    for _ in 0..3 {
        let closed = desk.protecting.close(ME.to_owned(), TEXT.into());
        closed.await.unwrap();
    }
    desk.protecting.needed(true);
    assert!(!asks(&standing().await));
    desk.protecting.needed(false);
    assert!(asks(&standing().await));
    // Nor does it lie anywhere else, for the next message.
    let left = desk
        .keys
        .smith
        .passphrase(key, None, my_mail_auth::Ask::Nobody)
        .await;
    assert!(matches!(left, Err(NoPassphrase::Ask)));
}

/// An account may have a key and a certificate. What is shut is what the people can read, not simply the first that it has.
#[tokio::test]
async fn of_two_keys_the_one_that_is_used_is_named_and_opened() {
    let desk = Desk::with_certificate().await;
    let certificate = desk.keys.store.own_keys().await.unwrap()[0].id;
    // The certificate's stays with the system: nobody typed one for it.
    let rule = my_mail_store::AskPassphrase::EveryTime;
    desk.keys.ask_when(rule, None).await.unwrap();
    let words = secret(WORDS);
    let pgp = desk.keys.make("Alex", ME, Some(&words)).await.unwrap();
    desk.meets(MATEO, 1).await;
    // Mateo has only a key of OpenPGP, so ours of that kind signs.
    let standing = desk.protecting.standing(wish(&[MATEO])).await.unwrap();
    assert!(matches!(
        standing.own,
        OwnState::Ready { key, waits: Some(NoPassphrase::Ask) } if key == pgp
    ));
    let makes = || {
        desk.makes(
            Protection::Encrypted,
            (&[MATEO], &[]),
            Readers::ToAndCc,
            &[MATEO],
        )
    };
    let shut = makes().await;
    assert!(matches!(shut, Err(NotProtected::Locked(key, NoPassphrase::Ask)) if key == pgp));
    // The right passphrase is right for that one, and for no other.
    let open = desk
        .protecting
        .unlock(certificate, Some((secret(WORDS), false)));
    assert!(open.await.is_err());
    let open = desk.protecting.unlock(pgp, Some((secret(WORDS), false)));
    open.await.unwrap();
    makes().await.unwrap();
}

/// A key that is to be removed closes nothing any more, and is used again when it stays.
#[tokio::test]
async fn a_key_that_goes_closes_no_draft() {
    let desk = Desk::with_certificate().await;
    let certificate = desk.keys.store.own_keys().await.unwrap()[0].id;
    let key_for_drafts = async || desk.protecting.closes_with(ME.to_owned()).await;
    assert!(matches!(key_for_drafts().await, Ok(key) if key == certificate));
    let going = desk.keys.goes(certificate);
    assert!(matches!(
        key_for_drafts().await,
        Err(NotProtected::NoKeyOfOurs)
    ));
    let pgp = desk.keys.make("Alex", ME, None).await.unwrap();
    assert!(matches!(key_for_drafts().await, Ok(key) if key == pgp));
    let closed = desk.protecting.close(ME.to_owned(), TEXT.into()).await;
    let closed = closed.unwrap();
    assert_eq!(closed.key, pgp);
    drop(going);
    assert!(key_for_drafts().await.is_ok());
    let open = desk.protecting.open(closed.bytes).await;
    assert_eq!(open.unwrap(), TEXT.as_bytes());
}

/// Whatever goes wrong, whoever is marked "Always encrypt" stays so, and whoever may be marked counts as marked.
#[tokio::test]
async fn an_error_does_not_take_the_mark_of_anybody() {
    let (desk, _) = Desk::with_pgp().await;
    let mateo = key_address(MATEO).unwrap();
    desk.keys.store.always_encrypt(mateo, true).await.unwrap();
    let always = async |who: &str| match desk.protecting.standing(wish(&[who])).await {
        Ok(_) => panic!("the keys can't be read"),
        Err(Unsure { always, .. }) => always,
    };
    desk.hide("peer_records");
    assert!(always(MATEO).await);
    assert!(!always(PRIYA).await, "it is known that she is not marked");
    desk.hide("peer_choices");
    assert!(always(MATEO).await && always(PRIYA).await);
}

/// Mails about meetings can't be encrypted: each of their people is asked about by itself, and an error is not a no.
#[tokio::test]
async fn who_is_marked_is_said_person_by_person() {
    let desk = Desk::new().await;
    let marked = async |people: &[&str]| {
        let people = people.iter().map(|one| (*one).to_owned()).collect();
        desk.protecting.marked(people).await
    };
    assert_eq!(marked(&[MATEO, PRIYA]).await.unwrap(), [] as [&str; 0]);
    let mateo = key_address(MATEO).unwrap();
    desk.keys.store.always_encrypt(mateo, true).await.unwrap();
    // As they stand in the mail, whatever they are compared by.
    let loud = MATEO.to_uppercase();
    assert_eq!(marked(&[&loud, PRIYA]).await.unwrap(), [loud.as_str()]);
    // One that no key can be for can't be marked.
    assert_eq!(marked(&["nobody"]).await.unwrap(), [] as [&str; 0]);
    assert_eq!(marked(&[]).await.unwrap(), [] as [&str; 0]);
    desk.hide("peer_choices");
    assert!(matches!(marked(&[PRIYA]).await, Err(NotProtected::Passing)));
}

/// The mark counts for an account without a key too: then nothing goes until the user decides.
#[tokio::test]
async fn the_mark_counts_without_a_key_of_our_own() {
    let desk = Desk::new().await;
    let mateo = key_address(MATEO).unwrap();
    desk.keys.store.always_encrypt(mateo, true).await.unwrap();
    let standing = desk.protecting.standing(wish(&[MATEO])).await.unwrap();
    assert!(standing.always && standing.own == OwnState::None);
    let none = desk.protecting.standing(wish(&[])).await.unwrap();
    assert!(!none.always);
}

#[tokio::test]
async fn when_the_keys_cannot_be_opened_nobody_counts_as_unmarked() {
    let standing = async |people: &[&str]| WithoutKeys.standing(wish(people)).await;
    let nobody = standing(&[]).await;
    assert!(matches!(nobody, Err(Unsure { always: false, .. })));
    let somebody = standing(&[MATEO]).await;
    assert!(matches!(
        somebody,
        Err(Unsure {
            why: NotProtected::NotHere,
            always: true
        })
    ));
    let closed = WithoutKeys.close(ME.to_owned(), TEXT.into()).await;
    assert!(matches!(closed, Err(NotProtected::NotHere)));
    let ready = WithoutKeys.prepare(wish(&[MATEO]), Protection::None, Vec::new());
    assert!(matches!(ready.await, Err(NotProtected::NotHere)));
}
