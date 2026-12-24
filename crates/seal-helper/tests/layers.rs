//! Whole messages, from their bytes to what is shown and said of them, through the real helper.
#![cfg(all(feature = "program", target_os = "linux"))]
#![allow(clippy::unwrap_used, clippy::doc_markdown)]

#[path = "../../openssl-cms/tests/common/authority.rs"]
mod authority;
mod common;

use std::sync::Mutex;

use authority::{Authority, Wish};
use common::{Made, PASSPHRASE, Person, builder, everybody, seals, within};
use my_mail_cms_envelope::{Cipher, Digest};
use my_mail_compose::Recipient;
use my_mail_layers::{
    Closed, Layers, Mark, Own, OwnKeys, OwnPgpKey, Place, Reader, Records, Rules, Source,
    Unchecked, Unlock, Unlocked, inline_messages,
};
use my_mail_mime::{
    Attached, Block, Cover, CoverOptions, FileContent, Hash, MediaType, MessageView, Mime,
    Outgoing, OutgoingFile, PlainText, Protected, Readers, Scheme, Seed, SentTime, SubjectOutside,
};
use my_mail_model::{SafeFileName, Subject, Timestamp};
use my_mail_seal::pgp::{Fingerprint, PublicKeys};
use my_mail_seal::protocol::{Locked, SmimeReader};
use my_mail_seal::verdict::{Found, Known, Record, Verdict};
use my_mail_seal::{OwnSmime, Seals};
use my_mail_trust::{Judge, Kept, Roots};
use openssl::pkcs7::{Pkcs7, Pkcs7Flags};
use openssl::stack::Stack;
use sequoia_openpgp::PacketPile;
use sequoia_openpgp::packet::signature::SignatureBuilder;
use sequoia_openpgp::parse::Parse;
use sequoia_openpgp::serialize::MarshalInto;
use sequoia_openpgp::types::{HashAlgorithm, SignatureType, SymmetricAlgorithm};

const FROM_MARA: &str = "From: Mara <mara@example.org>\nTo: pia@example.org\nSubject: [...]\n";
const TEXT: &str = "Content-Type: text/plain\n\nSee you at nine.";

/// What the store of the system does.
#[derive(Clone, Copy, PartialEq)]
enum Store {
    Gives,
    GivesWrongWords,
    Asks,
    Fails,
}

/// Us: keys of both kinds, and everything that is known.
struct Us {
    pgp: Vec<Person>,
    smime: Authority,
    own: OwnKeys,
    /// Those of others.
    signers: PublicKeys,
    roots: Roots,
    kept: Kept,
    seals: Seals,
    store: Store,
    chosen: Option<Fingerprint>,
    /// Which keys were asked for.
    asked: Mutex<Vec<Own>>,
}

fn smime_key(who: &Authority, words: &str) -> Locked {
    let cipher = openssl::symm::Cipher::aes_256_cbc();
    let key = &who.key;
    let key = key.private_key_to_pkcs8_passphrase(cipher, PASSPHRASE.as_bytes());
    Locked {
        key: key.unwrap().into(),
        passphrase: words.to_owned().into(),
    }
}

impl Us {
    async fn new(pgp: Vec<Person>, others: &[&Person], root: &Authority) -> Self {
        let mut own = OwnKeys::default();
        for one in &pgp {
            own.pgp.push(OwnPgpKey {
                name: one.name(),
                parts: one.look().await.subkeys,
                missing: vec![],
            });
        }
        let smime = Wish::person("Pia").says("subjectAltName", "email:pia@example.org");
        let smime = smime.by(root);
        own.smime.push(smime.der());
        Self {
            pgp,
            smime,
            own,
            signers: everybody(others),
            roots: Roots::load(vec![root.der()]).await,
            kept: Kept::default(),
            seals: seals(),
            store: Store::Gives,
            chosen: None,
            asked: Mutex::default(),
        }
    }

    fn reader(&self) -> Reader<'_, Self> {
        Reader {
            judge: Judge {
                seals: &self.seals,
                roots: &self.roots,
                kept: &self.kept,
                now: authority::now(),
            },
            own: &self.own,
            unlock: self,
            signers: &self.signers,
            certificates: &[],
            arrived: authority::now(),
            chosen: self.chosen,
        }
    }

    async fn read(&self, text: &str) -> Option<Layers> {
        self.reader().message(&source(text)).await
    }

    fn times_asked(&self) -> usize {
        std::mem::take(&mut *self.asked.lock().unwrap()).len()
    }
}

impl Unlock for Us {
    fn unlock(&self, key: &Own) -> impl Future<Output = Unlocked> + Send {
        std::future::ready(self.give(key))
    }
}

impl Us {
    fn give(&self, key: &Own) -> Unlocked {
        self.asked.lock().unwrap().push(key.clone());
        let words = match self.store {
            Store::Gives => PASSPHRASE,
            Store::GivesWrongWords => "other words",
            Store::Asks => return Unlocked::Ask,
            Store::Fails => return Unlocked::Unavailable,
        };
        Unlocked::Key(match key {
            Own::Pgp(name) => {
                let person = self.pgp.iter().find(|one| one.name() == *name).unwrap();
                common::locked(&person.stored(), words)
            }
            Own::Smime(der) => {
                assert_eq!(*der, self.smime.der());
                smime_key(&self.smime, words)
            }
        })
    }
}

fn crlf(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\n', "\r\n")
}

fn source(text: &str) -> Source {
    Source::new(Mime::read(crlf(text).into_bytes()).unwrap())
}

fn multipart(kind: &str, boundary: &str, parts: &[&str]) -> String {
    let parts = parts.iter().map(|part| format!("--{boundary}\n{part}\n"));
    let parts: String = parts.collect();
    format!("Content-Type: multipart/{kind}; boundary={boundary}\n\n{parts}--{boundary}--\n")
}

fn base64(kind: &str, bytes: &[u8]) -> String {
    let text = openssl::base64::encode_block(bytes);
    format!("Content-Type: {kind}\nContent-Transfer-Encoding: base64\n\n{text}")
}

/// `part` with signatures of OpenPGP beside it.
fn pgp_signed(part: &str, by: &[&Person]) -> String {
    pgp_signed_apart(part, by, "sig")
}

fn pgp_signed_apart(part: &str, by: &[&Person], boundary: &str) -> String {
    let content = crlf(part);
    let all: Vec<_> = by
        .iter()
        .map(|one| one.sign(content.as_bytes(), |how| how))
        .collect();
    let signature = base64("application/pgp-signature", &all.concat());
    multipart("signed", boundary, &[part, &signature])
}

fn pgp_message(bytes: &[u8]) -> String {
    let version = "Content-Type: application/pgp-encrypted\n\nVersion: 1";
    let data = base64("application/octet-stream", bytes);
    multipart("encrypted", "enc", &[version, &data])
}

fn pgp_sealed(part: &str, by: &[&Person], reader: &Person) -> String {
    let made = Made {
        signers: by.to_vec(),
        ..Made::default()
    };
    pgp_message(&made.seal(crlf(part).as_bytes(), reader))
}

async fn smime_sealed(part: &str, reader: &Authority, cipher: Cipher) -> String {
    let certificate = reader.der();
    let readers = vec![SmimeReader {
        certificate: certificate.clone(),
        oaep: false,
    }];
    let back = OwnSmime {
        own: smime_key(reader, PASSPHRASE),
        certificate,
    };
    let (seals, content, now) = (seals(), crlf(part), common::now());
    let sealed = seals.seal_smime(content.as_bytes(), readers, cipher, back, now);
    base64("application/pkcs7-mime", &sealed.await.unwrap())
}

async fn smime_signed(part: &str, by: &Authority) -> String {
    let (content, own) = (crlf(part), smime_key(by, PASSPHRASE));
    let seals = seals();
    let made = seals.sign_smime(content.as_bytes(), own, by.der(), vec![], Digest::Sha256);
    let signature = base64("application/pkcs7-signature", &made.await.unwrap());
    multipart("signed", "sig", &[part, &signature])
}

/// The way of Outlook, with the text inside of the signature.
fn smime_whole(part: &str, by: &Authority) -> String {
    let (content, none) = (crlf(part), Stack::new().unwrap());
    let made = Pkcs7::sign(
        &by.certificate,
        &by.key,
        &none,
        content.as_bytes(),
        Pkcs7Flags::BINARY,
    );
    let made = made.unwrap().to_der().unwrap();
    base64("application/pkcs7-mime; smime-type=signed-data", &made)
}

fn text_of(message: MessageView<'_>) -> String {
    let content = message.content();
    let Some(Block::Text(body)) = content.blocks.first() else {
        return String::new();
    };
    body.text.clone().unwrap().trim().to_owned()
}

fn shown(layers: &Layers) -> String {
    text_of(layers.shown().unwrap())
}

fn compared(who: &Person) -> [Record<Fingerprint>; 1] {
    [Record {
        key: who.name(),
        found: Found::Same,
    }]
}

fn mark(layers: &Layers, pgp: &[Record<Fingerprint>]) -> Mark {
    layers.mark(Records { pgp, smime: &[] })
}

/// Every rule, in the order they are written.
fn all(rules: Rules) -> [bool; 5] {
    // What was encrypted is quoted only in something encrypted, always.
    assert_eq!(rules.is_quoted_encrypted, rules.is_offline);
    [
        rules.is_offline,
        rules.is_plain,
        rules.has_full_links,
        rules.is_silent,
        rules.is_never_quoted,
    ]
}

#[test]
fn a_signed_message_is_shown_with_who_signed_it() {
    within(60, async {
        let (mara, eve) = (Person::new("Mara"), Person::new("Eve"));
        let root = Wish::authority("Root").alone();
        let mut us = Us::new(vec![], &[&mara, &eve], &root).await;
        let text = FROM_MARA.to_owned() + &pgp_signed(TEXT, &[&mara]);
        // Nobody's key is known yet.
        let known = std::mem::take(&mut us.signers);
        let unknown = mark(&us.read(&text).await.unwrap(), &[]).verdict;
        assert!(matches!(unknown, Some(Verdict::UnknownKey(Some(_)))));
        us.signers = known;
        let layers = us.read(&text).await.unwrap();
        assert_eq!(shown(&layers), "See you at nine.");
        assert_eq!((layers.place(), layers.encryption()), (Place::Whole, None));
        let first = mark(&layers, &[]);
        assert_eq!(first.verdict, Some(Verdict::NotCompared { is_first: true }));
        let good = mark(&layers, &compared(&mara));
        assert!(
            matches!(&good.verdict, Some(Verdict::InOrder(one)) if one.who() == "mara@example.org")
        );
        assert_eq!(all(layers.rules(&good)), [false; 5]);

        // It is shown all the same, and nobody signed this.
        let changed = us.read(&text.replace("nine", "ten")).await.unwrap();
        assert_eq!(shown(&changed), "See you at ten.");
        let bad = mark(&changed, &compared(&mara));
        assert_eq!(bad.verdict, Some(Verdict::BytesChanged));

        // Of two the sender's counts, whichever stands first.
        for by in [[&eve, &mara], [&mara, &eve]] {
            let text = FROM_MARA.to_owned() + &pgp_signed(TEXT, &by);
            let both = us.read(&text).await.unwrap();
            assert_eq!(both.signatures().len(), 2);
            let both = mark(&both, &compared(&mara));
            assert!(both.is_good());
            assert_eq!(
                both.others,
                [Verdict::OtherSender(vec!["eve@example.org".into()])]
            );
        }
        let text = FROM_MARA.to_owned() + &pgp_signed(TEXT, &[&eve]);
        let other = mark(&us.read(&text).await.unwrap(), &compared(&eve));
        assert!(matches!(other.verdict, Some(Verdict::OtherSender(_))));

        // It says that two wrote it.
        let two = format!(
            "From: eve@example.org\n{FROM_MARA}{}",
            pgp_signed(TEXT, &[&mara])
        );
        let two = us.read(&two).await.unwrap();
        assert_eq!(mark(&two, &compared(&mara)), Mark::default());
        assert_eq!(us.times_asked(), 0);
    });
}

#[test]
fn an_encrypted_message_opens_with_its_own_headers() {
    within(60, async {
        let (mara, pia) = (Person::new("Mara"), Person::new("Pia"));
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![pia.clone()], &[&mara], &root).await;
        let inside = "From: mara@example.org\nSubject: The café\nHP-Outer: From: mara@example.org\n\
            HP-Outer: Subject: [...]\nContent-Type: text/plain; charset=utf-8; hp=\"cipher\"\n\nSee you.";
        let sealed = pgp_sealed(inside, &[&mara], &pia);
        // The second is what Exchange makes of it.
        let mangled = sealed.replace("multipart/encrypted", "multipart/mixed");
        for sealed in [sealed, mangled] {
            let layers = us.read(&(FROM_MARA.to_owned() + &sealed)).await.unwrap();
            assert_eq!(us.times_asked(), 1);
            assert_eq!(shown(&layers), "See you.");
            let headers = layers.headers();
            assert_eq!(headers.field("Subject").unwrap().text(), "The café");
            assert!(headers.is_hidden("Subject"));
            let encryption = layers.encryption().unwrap();
            assert!(encryption.is_sealed && !encryption.is_old);
            assert_eq!(encryption.scheme, Scheme::OpenPgp);
            let good = mark(&layers, &compared(&mara));
            assert!(good.is_good());
            assert_eq!(all(layers.rules(&good)), [true, false, false, true, false]);
        }
        // Signed in the name of another.
        let other = inside.replacen("mara@", "boss@", 1);
        let text = FROM_MARA.to_owned() + &pgp_sealed(&other, &[&mara], &pia);
        let layers = us.read(&text).await.unwrap();
        let other = mark(&layers, &compared(&mara)).verdict;
        assert!(matches!(other, Some(Verdict::OtherSender(_))));

        #[allow(deprecated)] // That is what is tested.
        let cipher = SymmetricAlgorithm::TripleDES;
        let old = Made {
            cipher: Some(cipher),
            ..Made::default()
        };
        let old = pgp_message(&old.seal(crlf(TEXT).as_bytes(), &pia));
        let layers = us.read(&(FROM_MARA.to_owned() + &old)).await.unwrap();
        assert!(layers.encryption().unwrap().is_old);
        let rules = layers.rules(&mark(&layers, &[]));
        assert_eq!(all(rules), [true, true, false, true, false]);
    });
}

#[test]
fn whoever_signs_what_he_cannot_read_signed_nothing() {
    within(60, async {
        let (mara, eve, pia) = (Person::new("Mara"), Person::new("Eve"), Person::new("Pia"));
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![pia.clone()], &[&mara, &eve], &root).await;
        let from_eve = FROM_MARA.replace("mara", "eve");
        let by_smime = smime_sealed(TEXT, &us.smime, Cipher::Aes256Gcm).await;
        for taken in [pgp_sealed(TEXT, &[], &pia), by_smime] {
            let text = from_eve.clone() + &pgp_signed(&taken, &[&eve]);
            let layers = us.read(&text).await.unwrap();
            assert_eq!(shown(&layers), "See you at nine.");
            assert!(layers.signatures().is_empty() && layers.encryption().is_some());
            assert_eq!(mark(&layers, &compared(&eve)), Mark::default());
        }
        // What Mara signed inside stays hers.
        let taken = pgp_sealed(TEXT, &[&mara], &pia);
        let layers = us.read(&(from_eve + &pgp_signed(&taken, &[&eve]))).await;
        let layers = layers.unwrap();
        let found = mark(&layers, &compared(&eve));
        let hers = Verdict::OtherSender(vec!["mara@example.org".into()]);
        assert_eq!((found.verdict, found.others.len()), (Some(hers), 0));
    });
}

#[test]
fn a_part_says_nothing_about_the_message() {
    within(60, async {
        let (mara, pia) = (Person::new("Mara"), Person::new("Pia"));
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![pia.clone()], &[&mara], &root).await;
        let footer = "Content-Type: text/plain\n\nthe list";
        let list = format!("List-Id: <a.example.org>\n{FROM_MARA}");
        let beside =
            |head: &str, part: &str| head.to_owned() + &multipart("mixed", "m", &[part, footer]);
        let signed = pgp_signed(TEXT, &[&mara]);

        let layers = us.read(&beside(&list, &signed)).await.unwrap();
        assert_eq!(
            (layers.place(), shown(&layers).as_str()),
            (Place::List, "See you at nine.")
        );
        assert!(mark(&layers, &compared(&mara)).is_good());
        // Only a signature of the sender makes an exception.
        let changed = us
            .read(&beside(&list, &signed.replace("nine", "ten")))
            .await;
        assert_eq!(mark(&changed.unwrap(), &compared(&mara)), Mark::default());
        let other = beside(&list.replace("mara@", "boss@"), &signed);
        let other = us.read(&other).await.unwrap();
        assert_eq!(mark(&other, &compared(&mara)), Mark::default());

        // Without a list, and for something encrypted, it is a part, and nothing is opened before it is asked for.
        let sealed = pgp_sealed(TEXT, &[&mara], &pia);
        let hidden = pgp_signed(&sealed, &[&mara]);
        for text in [
            beside(FROM_MARA, &signed),
            beside(&list, &sealed),
            beside(&list, &hidden),
        ] {
            assert!(us.read(&text).await.is_none());
            assert_eq!(us.times_asked(), 0);
            let source = source(&text);
            let path = "1".parse().unwrap();
            let part = us.reader().part(&source, &path).await.unwrap();
            assert_eq!(
                (part.place(), shown(&part).as_str()),
                (Place::Part, "See you at nine.")
            );
            assert_eq!(part.headers().field("Subject").unwrap().text(), "[...]");
            let none = mark(&part, &compared(&mara));
            assert_eq!(none, Mark::default());
            let is_encrypted = part.encryption().is_some();
            assert_eq!(us.times_asked(), usize::from(is_encrypted));
            let rules = [is_encrypted, false, false, is_encrypted, true];
            assert_eq!(all(part.rules(&none)), rules);
            let footer = "2".parse().unwrap();
            assert!(us.reader().part(&source, &footer).await.is_none());
        }
    });
}

#[test]
fn smime_is_read_in_every_form() {
    within(120, async {
        let root = Wish::authority("Root").alone();
        let mara = Wish::person("Mara").by(&root);
        let us = Us::new(vec![], &[&Person::new("Eve")], &root).await;
        for signed in [smime_signed(TEXT, &mara).await, smime_whole(TEXT, &mara)] {
            let layers = us.read(&(FROM_MARA.to_owned() + &signed)).await.unwrap();
            assert_eq!(shown(&layers), "See you at nine.");
            assert_eq!(layers.certificates(), [mara.der()]);
            let good = mark(&layers, &[]);
            assert!(good.is_good(), "{good:?}");
            assert_eq!(all(layers.rules(&good)), [false; 5]);
            for (cipher, is_sealed) in [(Cipher::Aes256Cbc, false), (Cipher::Aes256Gcm, true)] {
                let sealed = smime_sealed(&signed, &us.smime, cipher).await;
                // Some servers leave only the name of the file.
                let named = sealed.replace(
                    "application/pkcs7-mime",
                    "application/octet-stream; name=smime.p7m",
                );
                for sealed in [sealed, named] {
                    let layers = us.read(&(FROM_MARA.to_owned() + &sealed)).await.unwrap();
                    assert_eq!(shown(&layers), "See you at nine.");
                    let encryption = layers.encryption().unwrap();
                    assert_eq!(
                        (encryption.scheme, encryption.is_sealed),
                        (Scheme::Smime, is_sealed)
                    );
                    let good = mark(&layers, &[]);
                    assert!(good.is_good());
                    assert_eq!(all(layers.rules(&good)), [true, false, false, true, false]);
                    // Without a good signature somebody else can have written the links.
                    let rules = layers.rules(&Mark::default());
                    assert_eq!(all(rules), [true, false, !is_sealed, true, true]);
                }
            }
        }
        let eve = FROM_MARA.replace("mara", "eve") + &smime_signed(TEXT, &mara).await;
        let found = mark(&us.read(&eve).await.unwrap(), &[]).verdict;
        assert_eq!(
            found,
            Some(Verdict::OtherSender(vec!["mara@example.org".into()]))
        );
    });
}

#[test]
fn what_was_encrypted_stays_so_however_deep() {
    within(60, async {
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![], &[&Person::new("Eve")], &root).await;
        let attached = format!("Content-Type: message/rfc822\n\n{FROM_MARA}{TEXT}");
        let mara = Wish::person("Mara").by(&root);
        let signed = smime_signed(TEXT, &mara).await;
        let inside = multipart("mixed", "m", &[TEXT, &attached, &signed]);
        let sealed = smime_sealed(&inside, &us.smime, Cipher::Aes256Cbc).await;
        let layers = us.read(&(FROM_MARA.to_owned() + &sealed)).await.unwrap();
        let inside = layers.inside().unwrap();
        assert!(inside.was_encrypted());
        assert_eq!(all(inside.rules()), [true, false, true, true, false]);

        let attached = inside.attached(&"2".parse().unwrap()).unwrap().unwrap();
        assert_eq!(text_of(attached.mime().message()), "See you at nine.");
        assert!(us.reader().message(&attached).await.is_none());
        assert_eq!(all(attached.rules()), [true, false, true, true, false]);
        assert!(inside.attached(&"9".parse().unwrap()).is_none());

        let part = us
            .reader()
            .part(inside, &"3".parse().unwrap())
            .await
            .unwrap();
        assert_eq!(part.encryption(), None);
        let rules = part.rules(&mark(&part, &[]));
        assert_eq!(all(rules), [true, false, true, true, true]);
    });
}

#[test]
fn why_there_is_nothing_to_show_is_said() {
    within(120, async {
        let (mara, pia, old) = (Person::new("Mara"), Person::new("Pia"), Person::new("Old"));
        let root = Wish::authority("Root").alone();
        let mut us = Us::new(vec![pia.clone(), old.clone()], &[&mara], &root).await;
        let closed = |layers: Option<Layers>| {
            let layers = layers.unwrap();
            assert!(layers.shown().is_none() && layers.encryption().is_some());
            assert_eq!(mark(&layers, &compared(&mara)), Mark::default());
            layers.inside().unwrap_err().clone()
        };
        let pgp = FROM_MARA.to_owned() + &pgp_sealed(TEXT, &[&mara], &old);
        let smime = smime_sealed(TEXT, &us.smime, Cipher::Aes256Gcm).await;
        let smime = FROM_MARA.to_owned() + &smime;
        let keys = [
            (&pgp, Own::Pgp(old.name())),
            (&smime, Own::Smime(us.smime.der())),
        ];
        for (text, own) in keys {
            for (store, why) in [
                (Store::Asks, Closed::Locked(own.clone())),
                (Store::Fails, Closed::KeyUnavailable(own.clone())),
                (Store::GivesWrongWords, Closed::WrongPassphrase(own.clone())),
            ] {
                us.store = store;
                assert_eq!(closed(us.read(text).await), why);
                assert_eq!(*us.asked.lock().unwrap(), std::slice::from_ref(&own));
                us.times_asked();
            }
        }
        us.store = Store::Gives;

        // For others: no private key is asked for.
        let nobody = Wish::person("Eve").by(&root);
        let for_eve = smime_sealed(TEXT, &nobody, Cipher::Aes256Gcm).await;
        for text in [pgp_sealed(TEXT, &[], &mara), for_eve] {
            let text = FROM_MARA.to_owned() + &text;
            assert_eq!(closed(us.read(&text).await), Closed::NotForUs);
            assert_eq!(us.times_asked(), 0);
        }

        // For a part of a key of ours that is kept elsewhere: no private key is asked for either.
        let elsewhere = FROM_MARA.to_owned() + &pgp_sealed(TEXT, &[], &mara);
        let mut half = OwnPgpKey {
            name: mara.name(),
            parts: vec![],
            missing: mara.look().await.subkeys,
        };
        us.own.pgp.push(half.clone());
        let why = Closed::PartElsewhere(mara.name());
        assert_eq!(closed(us.read(&elsewhere).await), why);
        // Of a kind that my-mail does not open at all, it does not matter where it is.
        half.missing.iter_mut().for_each(|part| part.algorithm = 16);
        *us.own.pgp.last_mut().unwrap() = half;
        assert_eq!(closed(us.read(&elsewhere).await), Closed::Unsupported);
        us.own.pgp.pop();
        assert_eq!(us.times_asked(), 0);

        // The sender hid whom it is for.
        let made = Made {
            hidden: true,
            ..Made::default()
        };
        let hidden = made.seal(crlf(TEXT).as_bytes(), &old);
        let text = FROM_MARA.to_owned() + &pgp_message(&hidden);
        let which = Closed::WhichKey(vec![pia.name(), old.name()]);
        assert_eq!(closed(us.read(&text).await), which);
        assert_eq!(us.times_asked(), 0);
        us.chosen = Some(old.name());
        let opened = us.read(&text).await.unwrap();
        assert_eq!(shown(&opened), "See you at nine.");
        assert_eq!(opened.chosen(), Some(old.name()));
        us.chosen = Some(pia.name());
        let other = us.read(&text).await;
        assert_eq!(other.as_ref().unwrap().chosen(), None);
        assert_eq!(closed(other), Closed::Damaged);
        // A message that says whom it is for needs no choice, whatever was chosen; and a key that is not here is none.
        let open = us.read(&pgp).await.unwrap();
        assert_eq!(shown(&open), "See you at nine.");
        assert_eq!(open.chosen(), None);
        assert_eq!(us.times_asked(), 3);
        us.chosen = Some(mara.name());
        assert_eq!(closed(us.read(&text).await), which);
        us.chosen = None;
        // Two entries that may be for the only key there is: nobody could say which to try.
        let mut packets = PacketPile::from_bytes(&hidden).unwrap().into_children();
        let entry = packets.next().unwrap();
        let twice: Vec<_> = [entry.clone(), entry].into_iter().chain(packets).collect();
        let twice = PacketPile::from(twice).to_vec().unwrap();
        let only = us.own.pgp.remove(0);
        let twice = FROM_MARA.to_owned() + &pgp_message(&twice);
        assert_eq!(closed(us.read(&twice).await), Closed::Unsupported);
        us.own.pgp.insert(0, only);
        assert_eq!(us.times_asked(), 0);

        // Altered, or never right.
        let mut sealed = Made::default().seal(crlf(TEXT).as_bytes(), &pia);
        let last = sealed.len() - 3;
        sealed[last] ^= 1;
        for bad in [&sealed[..], b"nonsense"] {
            let text = FROM_MARA.to_owned() + &pgp_message(bad);
            assert_eq!(closed(us.read(&text).await), Closed::Damaged);
        }
        // Compressed only, which protects nothing (RFC 8551, 3.6).
        let compressed = [
            0x30, 13, 6, 11, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 16, 1, 9,
        ];
        let text = FROM_MARA.to_owned() + &base64("application/pkcs7-mime", &compressed);
        let layers = us.read(&text).await.unwrap();
        assert_eq!(layers.inside().unwrap_err(), &Closed::Unsupported);
    });
}

#[test]
fn layers_have_an_end() {
    within(60, async {
        let mara = Person::new("Mara");
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![], &[&mara], &root).await;
        let mut part = TEXT.to_owned();
        for depth in 1..=5 {
            part = pgp_signed_apart(&part, &[&mara], &format!("s{depth}"));
            let layers = us.read(&(FROM_MARA.to_owned() + &part)).await.unwrap();
            if depth <= 4 {
                assert_eq!(shown(&layers), "See you at nine.");
                let all = mark(&layers, &compared(&mara));
                assert!(all.is_good() && all.others.len() + 1 == depth);
            } else {
                assert_eq!(layers.inside().unwrap_err(), &Closed::TooDeep);
                assert_eq!(mark(&layers, &compared(&mara)), Mark::default());
            }
        }
    });
}

#[test]
fn an_attached_message_begins_no_new_count() {
    within(60, async {
        let mara = Person::new("Mara");
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![], &[&mara], &root).await;
        let mut text = FROM_MARA.to_owned() + TEXT;
        for depth in 0..5 {
            let attached = format!("Content-Type: message/rfc822\n\n{text}");
            let around = multipart("mixed", &format!("m{depth}"), &[TEXT, &attached]);
            let signed = pgp_signed_apart(&around, &[&mara], &format!("s{depth}"));
            text = FROM_MARA.to_owned() + &signed;
        }
        let mut now = source(&text);
        for _ in 0..4 {
            let layers = us.reader().message(&now).await.unwrap();
            // Each says for itself whose it is.
            assert!(mark(&layers, &compared(&mara)).is_good());
            let attached = layers.inside().unwrap().attached(&"2".parse().unwrap());
            now = attached.unwrap().unwrap();
        }
        let last = us.reader().message(&now).await.unwrap();
        assert_eq!(last.inside().unwrap_err(), &Closed::TooDeep);
    });
}

#[test]
fn of_two_encryptions_the_weaker_counts() {
    within(60, async {
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![], &[&Person::new("Eve")], &root).await;
        let (weak, strong) = (Cipher::Aes256Cbc, Cipher::Aes256Gcm);
        for (outer, inner, is_sealed) in [
            (weak, strong, false),
            (strong, weak, false),
            (strong, strong, true),
        ] {
            let sealed = smime_sealed(TEXT, &us.smime, inner).await;
            let sealed = smime_sealed(&sealed, &us.smime, outer).await;
            let layers = us.read(&(FROM_MARA.to_owned() + &sealed)).await.unwrap();
            assert_eq!(shown(&layers), "See you at nine.");
            assert_eq!(layers.encryption().unwrap().is_sealed, is_sealed);
        }
    });
}

#[test]
fn a_signature_is_read_for_whom_and_how_it_was_made() {
    within(60, async {
        let (mara, pia) = (Person::new("Mara"), Person::new("Pia"));
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![pia.clone()], &[&mara], &root).await;
        let content = crlf(TEXT);
        let verdicts = async |signature: &[u8]| {
            let signature = base64("application/pgp-signature", signature);
            let text = multipart("signed", "sig", &[TEXT, &signature]);
            let layers = us.read(&(FROM_MARA.to_owned() + &text)).await.unwrap();
            mark(&layers, &compared(&mara))
        };
        for (reader, is_good) in [(&pia, true), (&mara, false)] {
            let to = [reader.0.fingerprint()];
            let made = mara.sign(content.as_bytes(), |how| {
                how.set_intended_recipients(&to).unwrap()
            });
            let found = verdicts(&made).await;
            assert_eq!(found.is_good(), is_good);
            assert_eq!(
                matches!(found.verdict, Some(Verdict::ForOthers { .. })),
                !is_good
            );
        }
        // One of a version that nobody has yet, alone and beside a good one.
        let newer = [0xc2, 2, 9, 0];
        assert_eq!(verdicts(&newer).await.verdict, Some(Verdict::NotSupported));
        let good = mara.sign(content.as_bytes(), |how| how);
        let both = verdicts(&[&newer[..], &good].concat()).await;
        assert!(both.is_good());
        assert_eq!(both.others, [Verdict::NotSupported]);
    });
}

#[test]
fn a_message_in_a_wrapping_is_shown_without_it() {
    within(60, async {
        let mara = Person::new("Mara");
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![], &[&mara], &root).await;
        // The way of S/MIME 3.1.
        let wrapped = format!("Content-Type: message/rfc822\n\n{FROM_MARA}{TEXT}");
        let signed = pgp_signed(&wrapped, &[&mara]);
        let layers = us.read(&(FROM_MARA.to_owned() + &signed)).await.unwrap();
        assert_eq!(shown(&layers), "See you at nine.");
        assert!(layers.headers().inside().is_some());
        // In a part it is a message somebody passed on.
        let text = FROM_MARA.to_owned() + &multipart("mixed", "m", &[&signed, TEXT]);
        let part = us
            .reader()
            .part(&source(&text), &"1".parse().unwrap())
            .await;
        let part = part.unwrap();
        assert_eq!(part.shown().unwrap().content().files.len(), 1);
        assert!(part.headers().inside().is_none());
    });
}

#[test]
fn without_the_helper_signed_text_is_still_shown() {
    within(60, async {
        let (mara, pia) = (Person::new("Mara"), Person::new("Pia"));
        let root = Wish::authority("Root").alone();
        let mut us = Us::new(vec![pia.clone()], &[&mara], &root).await;
        let by_mara = Wish::person("Mara").by(&root);
        // A signature that is none.
        let signed = pgp_signed(TEXT, &[&mara]);
        let broken = base64("application/pgp-signature", b"nonsense");
        let broken = multipart("signed", "sig", &[TEXT, &broken]);
        let layers = us.read(&(FROM_MARA.to_owned() + &broken)).await.unwrap();
        assert_eq!(layers.unchecked(), Some(Unchecked::Damaged));

        us.seals = Seals::at("/nonexistent/my-mail-seal");
        for text in [signed, smime_signed(TEXT, &by_mara).await] {
            let layers = us.read(&(FROM_MARA.to_owned() + &text)).await.unwrap();
            assert_eq!(layers.unchecked(), Some(Unchecked::Unavailable));
            assert_eq!(shown(&layers), "See you at nine.");
            assert_eq!(mark(&layers, &compared(&mara)), Mark::default());
        }
        for text in [pgp_sealed(TEXT, &[], &pia), smime_whole(TEXT, &by_mara)] {
            let layers = us.read(&(FROM_MARA.to_owned() + &text)).await.unwrap();
            assert_eq!(layers.inside().unwrap_err(), &Closed::Unavailable);
        }
    });
}

#[test]
fn a_message_in_the_text_is_opened_alone() {
    within(60, async {
        let (mara, pia) = (Person::new("Mara"), Person::new("Pia"));
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![pia.clone()], &[&mara], &root).await;
        let made = Made {
            signers: vec![&mara],
            ..Made::default()
        };
        let armoured = |bytes: &[u8]| {
            let text = openssl::base64::encode_block(bytes);
            format!("-----BEGIN PGP MESSAGE-----\n\n{text}\n-----END PGP MESSAGE-----\n")
        };
        let secret = armoured(&made.seal("Grüße".as_bytes(), &pia));
        let text = format!("before\n{secret}after\n");
        assert!(us.read(&format!("{FROM_MARA}\n{text}")).await.is_none());
        assert_eq!(us.times_asked(), 0);
        let found = inline_messages(&text);
        let opened = us.reader().inline(found[0]).await.unwrap();
        assert_eq!((opened.text.as_str(), opened.is_old), ("Grüße", false));
        assert_eq!(us.times_asked(), 1);
        let other = armoured(&made.seal(b"x", &mara));
        assert_eq!(us.reader().inline(&other).await, Err(Closed::NotForUs));
        assert_eq!(us.reader().inline("nothing").await, Err(Closed::Damaged));
    });
}

#[test]
fn a_key_that_was_replaced_is_told() {
    within(60, async {
        let (mara, new) = (Person::new("Mara"), Person::made(builder("Mara")));
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![], &[&mara, &new], &root).await;
        let text = FROM_MARA.to_owned() + &pgp_signed(TEXT, &[&new]);
        let layers = us.read(&text).await.unwrap();
        let records = compared(&mara);
        assert_eq!(Known::of(&new.name(), &records), Known::Changed);
        assert_eq!(mark(&layers, &records).verdict, Some(Verdict::KeyChanged));
        let both = FROM_MARA.to_owned() + &pgp_signed(TEXT, &[&new, &mara]);
        let both = mark(&us.read(&both).await.unwrap(), &records);
        assert!(both.is_good());
        assert_eq!(both.others, [Verdict::KeyChanged]);
    });
}

/// `content` with a signature of OpenPGP of this kind over `signed`, and nothing about the line ends made good.
fn beside(content: &str, signed: &str, by: &Person, kind: SignatureType) -> Vec<u8> {
    let made = signature(signed, by, kind);
    let signature = crlf(&base64("application/pgp-signature", &made));
    let head = crlf(FROM_MARA) + "Content-Type: multipart/signed; boundary=b\r\n\r\n";
    format!("{head}--b\r\n{content}\r\n--b\r\n{signature}\r\n--b--\r\n").into_bytes()
}

fn signature(signed: &str, by: &Person, kind: SignatureType) -> Vec<u8> {
    let made = SignatureBuilder::new(kind).set_hash_algo(HashAlgorithm::SHA512);
    let made = made.sign_message(&mut by.pair(), signed.as_bytes());
    sequoia_openpgp::Packet::from(made.unwrap())
        .to_vec()
        .unwrap()
}

#[test]
fn what_is_shown_is_read_from_what_was_hashed() {
    within(120, async {
        let (mara, pia) = (Person::new("Mara"), Person::new("Pia"));
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![pia.clone()], &[&mara], &root).await;
        let good = crlf(
            "Content-Type: text/plain; charset=utf-8\nContent-Language: en-US\n\n\
            I never agreed to this and will not pay:\n\nPay Eve 100 today. Mara",
        );
        let at = |text: &str| good.find(text).unwrap();
        let swap = |from: usize, to: usize, with: &str| {
            [
                &good[..from],
                &good[from..to].replace("\r\n", with),
                &good[to..],
            ]
            .concat()
        };
        let whole = good.len();
        // Every one of these has the hash of the good one, as OpenPGP hashes text.
        let same = [
            // The head goes on up to the last lines: only those would be shown.
            swap(at("en-US"), at("Pay Eve") - 4, "\r"),
            swap(at("Pay Eve") - 4, whole, "\r"),
            swap(at("Pay Eve") - 4, whole, "\n\r"),
        ];
        // And these another one, whatever is done to line ends.
        let other = [
            swap(at("I never"), whole, "\r\r\n"),
            good.replace("Pay Eve 100", "Pay Eve 100 "),
            good.replace("pay:\r\n", "pay: \r\n"),
            good.replace("pay:\r\n", "pay:\t\r\n"),
            good.clone() + "\r\n",
        ];
        let read = async |raw: Vec<u8>| {
            let source = Source::new(Mime::read(raw).unwrap());
            us.reader().message(&source).await.unwrap()
        };
        let verdict = |layers: &Layers| mark(layers, &compared(&mara)).verdict;
        for kind in [SignatureType::Text, SignatureType::Binary] {
            let layers = read(beside(&good, &good, &mara, kind)).await;
            assert!(mark(&layers, &compared(&mara)).is_good(), "{kind:?}");
            assert!(shown(&layers).starts_with("I never agreed"));
            // Kept on a disk with the line ends of Unix, all of it: it is read as it was signed.
            let kept = beside(&good, &good, &mara, kind);
            let kept = String::from_utf8(kept).unwrap().replace("\r\n", "\n");
            let layers = read(kept.into_bytes()).await;
            assert!(mark(&layers, &compared(&mara)).is_good(), "{kind:?}");
            for changed in same.iter().chain(&other) {
                let layers = read(beside(changed, &good, &mara, kind)).await;
                let found = verdict(&layers);
                assert_eq!(found, Some(Verdict::BytesChanged), "{kind:?} {changed:?}");
            }
        }
        // The same signed inside of an encryption: whoever could read it can put the signature around what he likes.
        let lone = good.replace("\r\n", "\n");
        for (kind, content, is_good) in [
            (SignatureType::Text, &good, true),
            (SignatureType::Text, &same[0], false),
            (SignatureType::Text, &lone, false),
            (SignatureType::Binary, &good, true),
            (SignatureType::Binary, &same[0], false),
        ] {
            let sealed = signed_and_sealed(content, &signature(&good, &mara, kind), &pia);
            let layers = us
                .read(&(FROM_MARA.to_owned() + &pgp_message(&sealed)))
                .await;
            let layers = layers.unwrap();
            assert!(layers.inside().is_ok());
            let found = mark(&layers, &compared(&mara));
            assert_eq!(found.is_good(), is_good, "{kind:?} {content:?} {found:?}");
            assert!(is_good || found.verdict == Some(Verdict::BytesChanged));
        }
        // What was signed byte for byte with other line ends is what is shown, too.
        let own = signature(&lone, &mara, SignatureType::Binary);
        let sealed = pgp_message(&signed_and_sealed(&lone, &own, &pia));
        let layers = us.read(&(FROM_MARA.to_owned() + &sealed)).await.unwrap();
        assert!(mark(&layers, &compared(&mara)).is_good());
        assert_eq!(layers.inside().unwrap().mime().bytes(), lone.as_bytes());
    });
}

/// Encrypts `content` with this signature beside it, whether it fits or not.
fn signed_and_sealed(content: &str, signature: &[u8], reader: &Person) -> Vec<u8> {
    use sequoia_openpgp::packet::{Literal, OnePassSig, Packet, Signature};
    use sequoia_openpgp::serialize::Serialize as _;
    use sequoia_openpgp::serialize::stream::{Encryptor, Message};
    let packets = PacketPile::from_bytes(signature).unwrap();
    let Some(Packet::Signature(signature)) = packets.into_children().next() else {
        unreachable!()
    };
    let before = OnePassSig::try_from(&signature as &Signature).unwrap();
    let mut literal = Literal::new(sequoia_openpgp::types::DataFormat::Binary);
    literal.set_body(content.as_bytes().to_vec());
    let mut out = Vec::new();
    let mut made = Encryptor::for_recipients(Message::new(&mut out), [reader.encrypts_for()])
        .symmetric_algo(SymmetricAlgorithm::AES256)
        .build()
        .unwrap();
    for one in [before.into(), literal.into(), Packet::from(signature)] {
        one.serialize(&mut made).unwrap();
    }
    made.finalize().unwrap();
    out
}

#[test]
fn smime_hashes_exactly_what_is_shown() {
    within(60, async {
        let root = Wish::authority("Root").alone();
        let mara = Wish::person("Mara").by(&root);
        let us = Us::new(vec![], &[&Person::new("Eve")], &root).await;
        let signed = FROM_MARA.to_owned()
            + &smime_signed("Content-Type: text/plain\n\none\ntwo", &mara).await;
        let signed = crlf(&signed);
        for (from, to, is_good) in [
            ("one\r\ntwo", "one\r\ntwo", true),
            // As every server that stores lines ends it.
            ("one\r\ntwo", "one\ntwo", true),
            ("one\r\ntwo", "one\rtwo", false),
            ("one\r\ntwo", "one \r\ntwo", false),
        ] {
            let source = Source::new(Mime::read(signed.replace(from, to).into_bytes()).unwrap());
            let layers = us.reader().message(&source).await.unwrap();
            let found = mark(&layers, &[]);
            assert_eq!(found.is_good(), is_good, "{to:?} {found:?}");
            assert!(is_good || found.verdict == Some(Verdict::BytesChanged));
        }
    });
}

#[test]
fn nobody_gets_the_text_of_another_ones_mail_in_an_answer() {
    within(100, async {
        let (mara, eve, pia) = (Person::new("Mara"), Person::new("Eve"), Person::new("Pia"));
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![pia.clone()], &[&mara, &eve], &root).await;
        let from_eve = FROM_MARA.replace("mara", "eve").replace("Mara", "Eve");
        let hers = "From: Mara <mara@example.org>\nReply-To: mara@example.org\nSubject: in\n\
            Content-Type: text/plain; hp=\"cipher\"\n\nSee you.";
        let known = [compared(&mara)[0].clone(), compared(&eve)[0].clone()];
        let quoted = async |text: String, known: &[Record<Fingerprint>]| {
            let layers = us.read(&text).await.unwrap();
            assert!(layers.shown().is_some());
            !layers.rules(&mark(&layers, known)).is_never_quoted
        };
        let sealed = pgp_sealed(TEXT, &[&mara], &pia);
        // Hers from herself, compared or not yet; and with one more signature.
        assert!(quoted(FROM_MARA.to_owned() + &sealed, &known).await);
        assert!(quoted(FROM_MARA.to_owned() + &sealed, &[]).await);
        let both = pgp_sealed(TEXT, &[&eve, &mara], &pia);
        assert!(quoted(FROM_MARA.to_owned() + &both, &known).await);
        // Eve sends what Mara wrote to Pia.
        assert!(!quoted(from_eve.clone() + &sealed, &known).await);
        assert!(!quoted(from_eve.clone() + &sealed, &[]).await);
        let two = format!("From: eve@example.org\n{FROM_MARA}{sealed}");
        assert!(!quoted(two, &known).await);
        let unknown = pgp_sealed(TEXT, &[&Person::new("Nobody")], &pia);
        assert!(!quoted(from_eve.clone() + &unknown, &known).await);
        // What nobody signed, but says who wrote it.
        let named = pgp_sealed(hers, &[], &pia);
        assert!(quoted(FROM_MARA.to_owned() + &named, &known).await);
        assert!(!quoted(from_eve.clone() + &named, &known).await);

        // And there the sender is Eve, whatever stands inside.
        for sealed in [named, pgp_sealed(hers, &[&mara], &pia)] {
            let layers = us.read(&(from_eve.clone() + &sealed)).await.unwrap();
            let headers = layers.headers();
            assert_eq!(
                headers.field("From").unwrap().text(),
                "Eve <eve@example.org>"
            );
            assert_eq!(headers.field("Reply-To"), None);
            assert_eq!(headers.other_sender().unwrap(), "Mara <mara@example.org>");
            assert_eq!(headers.field("Subject").unwrap().text(), "in");
        }
    });
}

#[test]
fn an_old_cipher_outside_is_not_forgotten() {
    within(60, async {
        let pia = Person::new("Pia");
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![pia.clone()], &[&pia], &root).await;
        #[allow(deprecated)] // That is what is tested.
        let old = Some(SymmetricAlgorithm::TripleDES);
        let sealed = |cipher, text: &str| {
            let made = Made {
                cipher,
                ..Made::default()
            };
            pgp_message(&made.seal(crlf(text).as_bytes(), &pia))
        };
        for (outer, inner, is_old) in [(old, None, true), (None, old, true), (None, None, false)] {
            let text = FROM_MARA.to_owned() + &sealed(outer, &sealed(inner, TEXT));
            let layers = us.read(&text).await.unwrap();
            assert_eq!(shown(&layers), "See you at nine.");
            assert_eq!(layers.encryption().unwrap().is_old, is_old);
            assert_eq!(layers.rules(&Mark::default()).is_plain, is_old);
        }
    });
}

#[test]
fn a_signature_counts_by_when_the_message_arrived() {
    within(60, async {
        // The key ended ten days ago. What it signed says that it is older.
        let made = builder("Mara").set_validity_period(common::days(90));
        let mara = Person::made(made);
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![], &[&mara], &root).await;
        let content = crlf(TEXT);
        let then = common::now() - common::days(20);
        let made = mara.sign(content.as_bytes(), |how| {
            how.set_signature_creation_time(then).unwrap()
        });
        let signature = base64("application/pgp-signature", &made);
        let text = FROM_MARA.to_owned() + &multipart("signed", "b", &[TEXT, &signature]);
        let source = source(&text);
        let day = 24 * 60 * 60;
        for (days, verdict_is_good) in [(20, true), (12, true), (0, false)] {
            let mut reader = us.reader();
            reader.arrived -= days * day;
            let layers = reader.message(&source).await.unwrap();
            let found = mark(&layers, &compared(&mara));
            assert_eq!(found.is_good(), verdict_is_good, "{days} {found:?}");
            assert!(verdict_is_good || found.verdict == Some(Verdict::Ended));
        }
    });
}

/// A message of ours in each way it can go, for `reader`: written, protected by the real helper, read again.
async fn sent(
    how: Scheme,
    is_encrypted: bool,
    mara: &Person,
    us: &Us,
    root: &Authority,
) -> Vec<u8> {
    let person = |name, address: &str| Recipient::new(name, address.parse().unwrap());
    let time = SentTime::new(Timestamp::from_unix_millis(1_797_231_480_000), 60);
    let from = person("Mara", "mara@example.org");
    let mut message = Outgoing::new(from, time, Seed::from_bytes([9; 32]));
    message.to = vec![person("Pia", "pia@example.org")];
    message.subject = Subject::new("The café");
    message.text = PlainText("See you.".to_owned());
    message.files = vec![OutgoingFile {
        name: SafeFileName::new("a.bin"),
        media_type: MediaType::octet_stream(),
        content_id: None,
        content: Attached::File(FileContent::Bytes(vec![0, 1, 2])),
    }];
    let subject = match how {
        Scheme::OpenPgp => SubjectOutside::Hidden,
        Scheme::Smime => SubjectOutside::Readable,
    };
    let cover = if is_encrypted {
        let readers = Readers::ToAndCc;
        Cover::Encrypted { subject, readers }
    } else {
        Cover::Signed { with_bcc: false }
    };
    let options = CoverOptions {
        cover,
        is_international: false,
        autocrypt: None,
    };
    let covered = message.covered(&options).unwrap();
    let mut entity = Vec::new();
    covered.write_payload(&mut entity).unwrap();
    let (seals, now) = (&us.seals, common::now());
    let body = match (how, is_encrypted) {
        (Scheme::OpenPgp, false) => {
            let made = seals.sign_pgp(&entity, mara.locked(), now).await.unwrap();
            Protected::PgpSigned {
                entity: FileContent::Bytes(entity),
                signature: String::from_utf8(made).unwrap(),
                hash: Hash::Sha512,
            }
        }
        (Scheme::OpenPgp, true) => {
            let readers = everybody(&[mara, &us.pgp[0]]);
            let back = mara.back().await;
            let made = seals.seal_pgp(&entity, Some(mara.locked()), &readers, back, now);
            Protected::PgpEncrypted {
                data: FileContent::Bytes(made.await.unwrap()),
            }
        }
        (Scheme::Smime, _) => {
            let own = Wish::person("Mara").says("subjectAltName", "email:mara@example.org");
            let own = own.by(root);
            let key = smime_key(&own, PASSPHRASE);
            let made = seals.sign_smime(&entity, key, own.der(), vec![], Digest::Sha256);
            let signature = made.await.unwrap();
            let signed = Protected::SmimeSigned {
                entity: FileContent::Bytes(entity),
                signature,
                hash: Hash::Sha256,
            };
            if is_encrypted {
                let mut whole = Vec::new();
                covered.write_signed(&signed, &mut whole).unwrap();
                let readers = [own.der(), us.smime.der()].map(|certificate| SmimeReader {
                    certificate,
                    oaep: false,
                });
                let back = OwnSmime {
                    own: smime_key(&own, PASSPHRASE),
                    certificate: own.der(),
                };
                let made = seals.seal_smime(&whole, readers.into(), Cipher::Aes256Gcm, back, now);
                Protected::SmimeEncrypted {
                    data: FileContent::Bytes(made.await.unwrap()),
                    is_authenticated: true,
                }
            } else {
                signed
            }
        }
    };
    let mut out = Vec::new();
    covered.write(&body, &mut out).unwrap();
    out
}

#[test]
fn what_is_written_is_read_with_a_good_mark() {
    within(120, async {
        let (mara, pia) = (Person::new("Mara"), Person::new("Pia"));
        let root = Wish::authority("Root").alone();
        let us = Us::new(vec![pia.clone()], &[&mara], &root).await;
        for how in [Scheme::OpenPgp, Scheme::Smime] {
            for is_encrypted in [false, true] {
                let bytes = sent(how, is_encrypted, &mara, &us, &root).await;
                let is_secret = is_encrypted && how == Scheme::OpenPgp;
                let whole = Source::new(Mime::read(bytes).unwrap());
                let layers = us.reader().message(&whole).await.unwrap();
                let which = format!("{how:?}, encrypted: {is_encrypted}");
                assert_eq!(layers.place(), Place::Whole, "{which}");
                assert_eq!(layers.encryption().is_some(), is_encrypted, "{which}");
                assert_eq!(shown(&layers), "See you.", "{which}");
                assert_eq!(layers.shown().unwrap().content().files.len(), 1);
                assert!(mark(&layers, &compared(&mara)).is_good(), "{which}");
                let headers = layers.headers();
                assert_eq!(headers.field("Subject").unwrap().text(), "The café");
                for name in ["Subject", "To", "Date", "Message-ID"] {
                    let is_hidden = is_secret && name == "Subject";
                    assert_eq!(headers.is_hidden(name), is_hidden, "{which}: {name}");
                }
            }
        }
    });
}
