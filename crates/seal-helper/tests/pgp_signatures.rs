//! Signatures of OpenPGP and the keys that make them.
#![allow(clippy::unwrap_used, clippy::doc_markdown)]
#![cfg(all(feature = "program", target_os = "linux"))]

mod common;

use std::io::Write as _;
use std::time::Duration;

use common::{
    Made, PASSPHRASE, Person, TEXT, builder, days, everybody, locked, now, public, seal, seals,
    within,
};
use my_mail_cms_envelope::Digest;
use my_mail_seal::facts::{Address, PgpSignature, PgpState, WhyWithdrawn};
use my_mail_seal::pgp::{KeyName, Message, Pick, PublicKeys, SecretKey, Signatures};
use my_mail_seal::protocol::{Unfit, Why};
use my_mail_seal::verdict::{self, Known, PgpAnswers, Sender, Verdict};
use my_mail_seal::{Error, Signers};
use sequoia_openpgp::Packet;
use sequoia_openpgp::Profile;
use sequoia_openpgp::cert::prelude::*;
use sequoia_openpgp::crypto::hash::{Context, Hash as _};
use sequoia_openpgp::crypto::mpi::{self, MPI};
use sequoia_openpgp::crypto::{KeyPair, S2K};
use sequoia_openpgp::packet::key::{Key4, PrimaryRole, SecretKeyMaterial};
use sequoia_openpgp::packet::signature::subpacket::{Subpacket, SubpacketArea, SubpacketValue};
use sequoia_openpgp::packet::signature::{Signature4, SignatureBuilder};
use sequoia_openpgp::packet::{Key, Literal, Signature, UserID};
use sequoia_openpgp::serialize::MarshalInto;
use sequoia_openpgp::types::{
    AEADAlgorithm, DataFormat, HashAlgorithm, KeyFlags, PublicKeyAlgorithm, ReasonForRevocation,
    RevocationKey, SignatureType, SymmetricAlgorithm, Timestamp,
};

async fn check(signature: &[u8], content: &[u8], keys: &PublicKeys) -> Vec<PgpSignature> {
    check_for(signature, content, keys, &[]).await
}

async fn check_for(
    signature: &[u8],
    content: &[u8],
    keys: &PublicKeys,
    readers: &[&Person],
) -> Vec<PgpSignature> {
    let read = Signatures::read(signature).unwrap();
    let signers = Signers {
        keys: keys.clone(),
        readers: readers.iter().map(|one| one.name()).collect(),
    };
    seals()
        .check_pgp(&read, content, &signers, now())
        .await
        .unwrap()
}

async fn check_one(signature: &[u8], content: &[u8], keys: &PublicKeys) -> PgpSignature {
    let mut found = check(signature, content, keys).await;
    assert_eq!(found.len(), 1);
    found.remove(0)
}

/// What would be shown for it if the key had been compared.
fn verdict(signature: &PgpSignature) -> Verdict {
    verdict_at(signature, 0)
}

/// The same for a message that arrived so many days ago.
fn verdict_at(signature: &PgpSignature, ago: u64) -> Verdict {
    let from = Sender::new(Address::read("mara@example.org").unwrap(), None);
    let known = Known::Compared;
    let arrived = now() - days(ago);
    let arrived = arrived.duration_since(std::time::UNIX_EPOCH).unwrap();
    let arrived = arrived.as_secs().try_into().unwrap();
    verdict::pgp(signature, PgpAnswers { known, arrived }, &from)
}

#[test]
fn what_is_signed_is_in_order_until_a_byte_changes() {
    within(60, async {
        let mara = Person::new("Mara");
        let made = seals().sign_pgp(TEXT, mara.locked(), now()).await.unwrap();
        assert!(made.starts_with(b"-----BEGIN PGP SIGNATURE-----"));
        let good = check_one(&made, TEXT, &mara.public()).await;
        assert_eq!(
            (good.state, good.digest),
            (PgpState::Fits, Some(Digest::Sha512))
        );
        assert!(matches!(verdict(&good), Verdict::InOrder(_)));
        let since = now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        assert!((i64::try_from(since).unwrap() - good.claimed_time.unwrap()).abs() < 30);

        let mut altered = TEXT.to_vec();
        altered[30] ^= 1;
        let bad = check_one(&made, &altered, &mara.public()).await;
        assert_eq!((bad.state, bad.key), (PgpState::Wrong, Some(mara.name())));
        assert_eq!(verdict(&bad), Verdict::BytesChanged);

        let unknown = check_one(&made, TEXT, &Person::new("Pia").public()).await;
        assert_eq!((unknown.state, unknown.key), (PgpState::UnknownKey, None));
        assert!(matches!(unknown.named, Some(KeyName::Full(_))) && unknown.addresses.is_empty());

        // Several beside each other, one of a version nobody knows.
        let pia = Person::new("Pia");
        let both = [
            mara.sign(TEXT, |one| one),
            pia.sign(TEXT, |one| one),
            vec![0xc2, 1, 9],
        ];
        let found = check(&both.concat(), TEXT, &everybody(&[&mara, &pia])).await;
        let keys: Vec<_> = found.iter().map(|one| one.key.unwrap()).collect();
        assert_eq!(keys, [mara.name(), pia.name()]);
    });
}

#[test]
fn a_weak_signature_proves_nothing() {
    within(60, async {
        let long_ago = builder("Mara").set_creation_time(now() - days(365 * 25));
        let mara = Person::made(long_ago);
        for hash in [HashAlgorithm::SHA1, HashAlgorithm::MD5] {
            // Also one that says it was made when that was still good.
            for ago in [0, 365 * 20] {
                let old = |one: SignatureBuilder| {
                    one.set_signature_creation_time(now() - days(ago)).unwrap()
                };
                let made = mara.sign_with(TEXT, hash, old);
                let found = check_one(&made, TEXT, &mara.public()).await;
                assert_eq!(found.state, PgpState::TooWeak, "{hash:?} {ago}");
                assert_eq!(verdict(&found), Verdict::TooWeak);
            }
        }
    });
}

#[test]
fn a_signature_has_its_time() {
    within(60, async {
        let mara = Person::new("Mara");
        let state = async |made: Vec<u8>| check_one(&made, TEXT, &mara.public()).await.state;
        let future = mara.sign(TEXT, |one| {
            one.set_signature_creation_time(now() + days(2)).unwrap()
        });
        assert_eq!(state(future).await, PgpState::OutOfTime);
        let over = mara.sign(TEXT, |one| {
            let one = one.set_signature_creation_time(now() - days(2)).unwrap();
            one.set_signature_validity_period(Duration::from_secs(60))
                .unwrap()
        });
        assert_eq!(state(over).await, PgpState::OutOfTime);
        // From before the key was made.
        let early = mara.sign(TEXT, |one| {
            one.set_signature_creation_time(now() - days(200)).unwrap()
        });
        assert_eq!(state(early).await, PgpState::UnfitKey);
    });
}

#[test]
fn a_key_that_ended_signed_in_order_before() {
    within(60, async {
        let ended = builder("Mara").set_validity_period(days(50));
        let mara = Person::made(ended);
        let at = |ago| {
            mara.sign(TEXT, |one| {
                one.set_signature_creation_time(now() - days(ago)).unwrap()
            })
        };
        let before = check_one(&at(60), TEXT, &mara.public()).await;
        assert!(matches!(verdict_at(&before, 60), Verdict::InOrder(_)));
        // The date alone proves nothing: it arrived today, and whoever has found the old key can write any.
        assert_eq!(verdict(&before), Verdict::Ended);
        let after = check_one(&at(10), TEXT, &mara.public()).await;
        assert_eq!(
            (after.state, verdict(&after)),
            (PgpState::UnfitKey, Verdict::Ended)
        );
        // Nothing new is made with it or for it.
        let signed = seals().sign_pgp(TEXT, mara.locked(), now()).await;
        assert!(matches!(
            signed,
            Err(Error::Cannot(Why::Signer(Unfit::Ended)))
        ));
        let sealed = seal(None, &[&mara]).await;
        let why = Why::Reader {
            at: 0,
            why: Unfit::Ended,
        };
        assert!(matches!(sealed, Err(Error::Cannot(found)) if found == why));
        // What was encrypted for it is still opened.
        let sealed = Made::default().seal(TEXT, &mara);
        assert_eq!(mara.open(&sealed, &[]).await.unwrap().content, TEXT);
    });
}

fn taken_back(person: &Person, why: ReasonForRevocation, ago: u64) -> Person {
    let mut primary = person
        .0
        .primary_key()
        .key()
        .clone()
        .parts_into_secret()
        .unwrap()
        .into_keypair()
        .unwrap();
    let revocation = CertRevocationBuilder::new()
        .set_reason_for_revocation(why, b"")
        .unwrap()
        .set_signature_creation_time(now() - days(ago))
        .unwrap()
        .build(&mut primary, &person.0, None)
        .unwrap();
    Person(person.0.clone().insert_packets([revocation]).unwrap().0)
}

#[test]
fn it_matters_why_a_key_was_taken_back() {
    within(60, async {
        let mara = Person::new("Mara");
        let at = |ago| {
            mara.sign(TEXT, |one| {
                one.set_signature_creation_time(now() - days(ago)).unwrap()
            })
        };
        for (reason, why) in [
            (ReasonForRevocation::KeyCompromised, WhyWithdrawn::Unsafe),
            (ReasonForRevocation::Unspecified, WhyWithdrawn::Unsafe),
            (ReasonForRevocation::KeyRetired, WhyWithdrawn::Retired),
        ] {
            let back = taken_back(&mara, reason, 20);
            let (before, after) = (at(30), at(10));
            let before = check_one(&before, TEXT, &back.public()).await;
            let after = check_one(&after, TEXT, &back.public()).await;
            assert_eq!(before.withdrawn.unwrap().why, why);
            assert!(matches!(verdict(&after), Verdict::Withdrawn(_)));
            let still_counts = matches!(verdict_at(&before, 30), Verdict::InOrder(_));
            assert!(matches!(verdict(&before), Verdict::Withdrawn(_)));
            assert_eq!(still_counts, why == WhyWithdrawn::Retired, "{reason:?}");
            let sealed = seal(None, &[&back]).await;
            let why = Why::Reader {
                at: 0,
                why: Unfit::Withdrawn,
            };
            assert!(matches!(sealed, Err(Error::Cannot(found)) if found == why));
        }
        // The worst reason counts, and of those the first time.
        let mut back = taken_back(&mara, ReasonForRevocation::KeyRetired, 20);
        back = taken_back(&back, ReasonForRevocation::KeyCompromised, 10);
        back = taken_back(&back, ReasonForRevocation::KeyCompromised, 5);
        let found = back.look().await.withdrawn.unwrap();
        assert_eq!(found.why, WhyWithdrawn::Unsafe);
        let then = now() - days(10);
        let since = then.duration_since(std::time::UNIX_EPOCH).unwrap();
        let when = found.when.unwrap();
        assert!(when.abs_diff(i64::try_from(since.as_secs()).unwrap()) < 60);
    });
}

/// A copy from before does not undo it, however it comes: with the mail, or from what is known.
#[test]
fn an_older_copy_of_a_key_takes_nothing_back() {
    within(60, async {
        let mara = Person::new("Mara");
        let made = mara.sign(TEXT, |one| one);
        let whole = taken_back(&mara, ReasonForRevocation::KeyCompromised, 20);
        let signing = mara.pair().public().fingerprint();
        let part = mara.0.keys().subkeys().map(|one| one.key().clone());
        let part = part.into_iter().find(|one| one.fingerprint() == signing);
        let part = SubkeyRevocationBuilder::new()
            .set_reason_for_revocation(ReasonForRevocation::KeyCompromised, b"")
            .unwrap()
            .build(&mut first(&mara), &mara.0, &part.unwrap(), None)
            .unwrap();
        let part = Person(mara.0.clone().insert_packets([part]).unwrap().0);
        for back in [&whole, &part] {
            for copies in [[back, &mara], [&mara, back]] {
                let found = check_one(&made, TEXT, &everybody(&copies)).await;
                assert_eq!(found.withdrawn.unwrap().why, WhyWithdrawn::Unsafe);
                assert!(matches!(verdict(&found), Verdict::Withdrawn(_)));
            }
        }
    });
}

/// Anybody can hang signatures on a key. Those that say nothing of it go, and what its owner said stays.
#[test]
fn a_key_is_cleaned_of_what_others_hung_on_it() {
    within(60, async {
        let (boss, eve) = (Person::new("Boss"), Person::new("Eve"));
        let named = RevocationKey::from(&boss.0);
        let mara = Person::made(builder("Mara").set_revocation_keys(vec![named]));
        let mara = taken_back(&mara, ReasonForRevocation::KeyRetired, 20);
        let by = |one: &Person| {
            CertRevocationBuilder::new()
                .set_reason_for_revocation(ReasonForRevocation::KeyCompromised, b"")
                .unwrap()
                .build(&mut first(one), &mara.0, None)
                .unwrap()
        };
        let of_boss = Person(mara.0.clone().insert_packets([by(&boss)]).unwrap().0);
        let clean = async |one: &Person| seals().clean(&one.public()).await.unwrap();
        let wanted = clean(&of_boss).await;
        // Nothing of the key's own was lost.
        assert_eq!(wanted, of_boss.public());

        let name = mara.0.userids().next().unwrap().userid().clone();
        let mut flood: Vec<Signature> = Vec::new();
        for _ in 0..5 {
            let made = SignatureBuilder::new(SignatureType::GenericCertification);
            let primary = mara.0.primary_key().key();
            let made = made.sign_userid_binding(&mut first(&eve), primary, &name);
            flood.push(made.unwrap());
            flood.push(by(&eve));
        }
        // One of them says that it is Mara's own.
        let mut forged = by(&eve);
        let its = SubpacketValue::IssuerFingerprint(mara.0.fingerprint());
        let its = Subpacket::new(its, false).unwrap();
        forged.unhashed_area_mut().replace(its).unwrap();
        flood.push(forged);
        let flooded = Person(of_boss.0.clone().insert_packets(flood).unwrap().0);
        assert_ne!(flooded.public(), of_boss.public());
        assert_eq!(clean(&flooded).await, wanted);
        let both = everybody(&[&mara, &eve]);
        assert!(matches!(
            seals().clean(&both).await,
            Err(Error::Cannot(Why::Damaged))
        ));
    });
}

/// The private key of the whole.
fn first(person: &Person) -> KeyPair {
    let key = person.0.primary_key().key().clone();
    key.parts_into_secret().unwrap().into_keypair().unwrap()
}

#[test]
fn a_part_can_be_taken_back_alone() {
    within(60, async {
        let mara = Person::new("Mara");
        let part = mara.0.keys().subkeys();
        let signing = mara.pair().public().fingerprint();
        let mut part = part.filter(|one| one.key().fingerprint() == signing);
        let part = part.next().unwrap().key().clone();
        let back = |person: &Person, reason, ago| {
            let made = SubkeyRevocationBuilder::new()
                .set_reason_for_revocation(reason, b"")
                .unwrap()
                .set_signature_creation_time(now() - days(ago))
                .unwrap()
                .build(&mut first(&mara), &mara.0, &part, None)
                .unwrap();
            Person(person.0.clone().insert_packets([made]).unwrap().0)
        };
        let old = mara.sign(TEXT, |one| {
            one.set_signature_creation_time(now() - days(30)).unwrap()
        });
        let why = async |person: &Person| {
            let found = check_one(&old, TEXT, &person.public()).await;
            let is_good = matches!(verdict_at(&found, 30), Verdict::InOrder(_));
            (found.withdrawn.map(|one| one.why), is_good)
        };
        let unsafe_part = back(&mara, ReasonForRevocation::KeyCompromised, 5);
        assert_eq!(why(&unsafe_part).await, (Some(WhyWithdrawn::Unsafe), false));
        let retired_part = back(&mara, ReasonForRevocation::KeyRetired, 5);
        assert_eq!(
            why(&retired_part).await,
            (Some(WhyWithdrawn::Retired), true)
        );
        // That the whole key was only replaced does not make its stolen part good, nor the other way round.
        let both = taken_back(&unsafe_part, ReasonForRevocation::KeyRetired, 20);
        assert_eq!(why(&both).await, (Some(WhyWithdrawn::Unsafe), false));
        let both = taken_back(&retired_part, ReasonForRevocation::KeyCompromised, 5);
        assert_eq!(why(&both).await, (Some(WhyWithdrawn::Unsafe), false));
        // Another part being unsafe is no matter for this one; nothing is encrypted for that.
        let looked = unsafe_part.look().await;
        assert!(looked.withdrawn.is_none() && !looked.signs && looked.encrypts);
    });
}

#[test]
fn somebody_who_was_named_can_take_a_key_back() {
    within(60, async {
        let (boss, eve) = (Person::new("Boss"), Person::new("Eve"));
        let named = RevocationKey::from(&boss.0);
        let mara = Person::made(builder("Mara").set_revocation_keys(vec![named]));
        let made = mara.sign(TEXT, |one| one);
        let back = |by: &Person, says: Option<&Person>| {
            let made = CertRevocationBuilder::new()
                .set_reason_for_revocation(ReasonForRevocation::KeyCompromised, b"")
                .unwrap();
            let mut made = made.build(&mut first(by), &mara.0, None).unwrap();
            if let Some(says) = says {
                // In whose name it is.
                let name = SubpacketValue::IssuerFingerprint(says.0.fingerprint());
                let name = Subpacket::new(name, false).unwrap();
                made.unhashed_area_mut().replace(name).unwrap();
            }
            Person(mara.0.clone().insert_packets([made]).unwrap().0)
        };
        let why = async |people: &[&Person]| {
            let found = check_one(&made, TEXT, &everybody(people)).await;
            let is_good = matches!(verdict(&found), Verdict::InOrder(_));
            assert_eq!(found.withdrawn.is_none(), is_good);
            let looked = seals().look_at(&everybody(people), now()).await.unwrap();
            let looked = looked[0].as_ref().unwrap();
            assert_eq!(looked.withdrawn, found.withdrawn);
            assert_eq!(looked.encrypts, is_good);
            let sealed = seal(None, people).await;
            assert_eq!(sealed.is_ok(), is_good);
            found.withdrawn.map(|one| one.why)
        };
        let by_boss = back(&boss, None);
        assert_eq!(why(&[&by_boss, &boss]).await, Some(WhyWithdrawn::Unsafe));
        // Without the other key it cannot be checked, and that is said.
        assert_eq!(why(&[&by_boss]).await, Some(WhyWithdrawn::Unchecked));
        // Eve was not named; and what she writes in the other's name does not fit his key.
        assert_eq!(why(&[&back(&eve, None), &eve]).await, None);
        let forged = back(&eve, Some(&boss));
        assert_eq!(why(&[&forged, &boss]).await, None);
        assert_eq!(why(&[&forged]).await, Some(WhyWithdrawn::Unchecked));
    });
}

/// Encrypts packets as they are.
fn sealed(packets: &[u8], reader: &Person) -> Vec<u8> {
    use sequoia_openpgp::serialize::stream::Encryptor;
    let mut out = Vec::new();
    let made = sequoia_openpgp::serialize::stream::Message::new(&mut out);
    let made = Encryptor::for_recipients(made, [reader.encrypts_for()]);
    let mut made = made.build().unwrap();
    made.write_all(packets).unwrap();
    made.finalize().unwrap();
    out
}

fn literal(text: &[u8]) -> Vec<u8> {
    let mut literal = Literal::new(DataFormat::Binary);
    literal.set_body(text.to_vec());
    Packet::from(literal).to_vec().unwrap()
}

#[test]
fn a_signature_before_the_text_counts_too() {
    within(60, async {
        let (mara, pia) = (Person::new("Mara"), Person::new("Pia"));
        let (first, second) = (mara.sign(TEXT, |one| one), pia.sign(TEXT, |one| one));
        let states = async |parts: &[&[u8]]| {
            let opened = pia.open(&sealed(&parts.concat(), &pia), &[&mara]).await;
            opened.map(|opened| {
                assert_eq!(opened.content, TEXT);
                let all = opened.signatures.iter();
                all.map(|one| (one.state, one.key)).collect::<Vec<_>>()
            })
        };
        let (by_mara, by_pia) = (Some(mara.name()), Some(pia.name()));
        let fits = PgpState::Fits;
        let text = literal(TEXT);
        assert_eq!(states(&[&first, &text]).await.unwrap(), [(fits, by_mara)]);
        let both = states(&[&first, &second, &text]).await.unwrap();
        assert_eq!(both, [(fits, by_mara), (fits, by_pia)]);
        let other = mara.sign(b"other", |one| one);
        let found = states(&[&other, &text]).await.unwrap();
        assert_eq!(found, [(PgpState::Wrong, by_mara)]);
        // One before the text and one around it.
        let mut around = Vec::new();
        {
            use sequoia_openpgp::serialize::stream::{LiteralWriter, Message, Signer};
            let made = Signer::new(Message::new(&mut around), pia.pair()).unwrap();
            let mut made = LiteralWriter::new(made.build().unwrap()).build().unwrap();
            made.write_all(TEXT).unwrap();
            made.finalize().unwrap();
        }
        let found = states(&[&first, &around]).await.unwrap();
        assert_eq!(found, [(fits, by_mara), (fits, by_pia)]);
        let found = states(&[&other, &around]).await.unwrap();
        assert_eq!(found, [(PgpState::Wrong, by_mara), (fits, by_pia)]);
        // More text than was signed, more signatures than anybody reads, and no text.
        assert!(states(&[&first, &text, &literal(b"more")]).await.is_err());
        assert!(states(&[&first.repeat(33), &text]).await.is_err());
        assert!(states(&[&first]).await.is_err());
    });
}

#[test]
fn signatures_around_each_other_are_each_looked_at() {
    use sequoia_openpgp::serialize::stream::{LiteralWriter, Message, Signer};

    within(60, async {
        let (mara, pia) = (Person::new("Mara"), Person::new("Pia"));
        let nested = |layers: usize| {
            let mut out = Vec::new();
            let mut made = Message::new(&mut out);
            for at in 0..layers {
                let by = if at % 2 == 0 { &mara } else { &pia };
                made = Signer::new(made, by.pair()).unwrap().build().unwrap();
            }
            let mut made = LiteralWriter::new(made).build().unwrap();
            made.write_all(TEXT).unwrap();
            made.finalize().unwrap();
            sealed(&out, &pia)
        };
        let opened = pia.open(&nested(2), &[&mara]).await.unwrap();
        let all = opened.signatures.iter().map(|one| (one.state, one.key));
        // What this writer signs around the inner signature fits neither for Sequoia's reader nor for GnuPG. That is as
        // good as an altered one here: each keeps its own answer, and a good one covers up no bad one.
        let expected = [(PgpState::Wrong, &mara), (PgpState::Fits, &pia)];
        let expected = expected.map(|(state, one)| (state, Some(one.name())));
        assert_eq!(all.collect::<Vec<_>>(), expected);
        // Nobody signs so often what others signed.
        assert!(pia.open(&nested(20), &[&mara]).await.is_err());
    });
}

/// A key and signatures with the longest numbers there can be. That costs time and nothing else.
#[test]
fn numbers_without_end_come_to_an_end() {
    within(120, async {
        let user = UserID::from("Mara <mara@example.org>");
        for bytes in [2048, 8191] {
            let number = vec![0xff; bytes];
            for exponent in [&[1, 0, 1][..], &number] {
                let huge = Key4::<_, PrimaryRole>::import_public_rsa(exponent, &number, None);
                let huge: Key<_, PrimaryRole> = huge.unwrap().into();
                let made = |typ, at: u64, hash: &dyn Fn(&mut Context, &Signature)| {
                    let mut area = SubpacketArea::default();
                    let then = now() - Duration::from_secs(at);
                    let then = Timestamp::try_from(then).unwrap();
                    for value in [
                        SubpacketValue::SignatureCreationTime(then),
                        SubpacketValue::IssuerFingerprint(huge.fingerprint()),
                        SubpacketValue::KeyFlags(KeyFlags::empty().set_signing()),
                    ] {
                        area.add(Subpacket::new(value, false).unwrap()).unwrap();
                    }
                    let with = |start| {
                        Signature::from(Signature4::new(
                            typ,
                            PublicKeyAlgorithm::RSAEncryptSign,
                            HashAlgorithm::SHA512,
                            area.clone(),
                            SubpacketArea::default(),
                            start,
                            mpi::Signature::RSA {
                                s: MPI::new(&number[1..]),
                            },
                        ))
                    };
                    // Its beginning is right, so that nobody can leave the long way out.
                    let mut context = HashAlgorithm::SHA512.context().unwrap().for_signature(4);
                    let first = with([0; 2]);
                    hash(&mut context, &first);
                    let digest = context.into_digest().unwrap();
                    Packet::from(with([digest[0], digest[1]]))
                };
                let mut cert = vec![Packet::from(huge.clone()), user.clone().into()];
                cert.extend((0..300).map(|at| {
                    made(SignatureType::PositiveCertification, at, &|context, one| {
                        one.hash_userid_binding(context, &huge, &user).unwrap();
                    })
                }));
                let cert: Vec<_> = cert.iter().flat_map(|one| one.to_vec().unwrap()).collect();
                let on_text = made(SignatureType::Binary, 0, &|context, one| {
                    context.update(TEXT);
                    one.hash(context).unwrap();
                });
                let on_text = on_text.to_vec().unwrap();
                let since = std::time::Instant::now();
                // Our side may already refuse such numbers.
                let (Ok(keys), Ok(signature)) =
                    (PublicKeys::read(&cert), Signatures::read(&on_text))
                else {
                    continue;
                };
                let signers = Signers {
                    keys,
                    readers: vec![],
                };
                let checked = seals().check_pgp(&signature, TEXT, &signers, now()).await;
                assert!(checked.is_ok_and(|all| all.iter().all(|one| one.state != PgpState::Fits)));
                let looked = seals().look_at(&signers.keys, now()).await.unwrap();
                assert!(
                    looked[0]
                        .as_ref()
                        .is_none_or(|one| !one.encrypts && !one.signs)
                );
                assert!(since.elapsed() < Duration::from_secs(30));
            }
        }
    });
}

#[test]
fn a_signature_for_others_is_not_one_for_us() {
    within(60, async {
        let (mara, pia, oskar) = (
            Person::new("Mara"),
            Person::new("Pia"),
            Person::new("Oskar"),
        );
        for (meant, state) in [(&pia, PgpState::Fits), (&oskar, PgpState::ForOthers)] {
            let mut sealed = Vec::new();
            {
                use sequoia_openpgp::serialize::stream::{
                    Encryptor, LiteralWriter, Message, Signer,
                };
                use std::io::Write;
                let made = Message::new(&mut sealed);
                let made = Encryptor::for_recipients(made, [pia.encrypts_for()])
                    .build()
                    .unwrap();
                let made = Signer::new(made, mara.pair()).unwrap();
                let made = made.add_intended_recipient(&meant.0).build().unwrap();
                let mut made = LiteralWriter::new(made).build().unwrap();
                made.write_all(TEXT).unwrap();
                made.finalize().unwrap();
            }
            let opened = pia.open(&sealed, &[&mara]).await.unwrap();
            assert_eq!(opened.signatures[0].state, state);
            // Nor if our own key was not given with those of the signers.
            let read = Message::read(&sealed).unwrap();
            let ours = pia.look().await.subkeys;
            let Pick::Ours { key, header } = read.pick(&ours).unwrap() else {
                unreachable!()
            };
            let signers = Signers {
                keys: mara.public(),
                readers: vec![pia.name()],
            };
            let part = ours[key].name;
            let seals = seals();
            let opened = seals.open_pgp(&read, header, pia.locked(), part, &signers, now());
            assert_eq!(opened.await.unwrap().signatures[0].state, state);

            // The same beside the content.
            let made = mara.sign(TEXT, |one| {
                one.set_intended_recipients([meant.0.fingerprint()])
                    .unwrap()
            });
            let state_for = async |text: &[u8], readers: &[&Person]| {
                check_for(&made, text, &mara.public(), readers).await[0].clone()
            };
            let found = state_for(TEXT, &[&pia]).await;
            assert_eq!(found.state, state);
            assert_eq!(
                matches!(verdict(&found), Verdict::ForOthers { .. }),
                state == PgpState::ForOthers
            );
            // Any key of ours will do, and without one it is for nobody here.
            let new = Person::new("Pia");
            assert_eq!(state_for(TEXT, &[&new, meant]).await.state, PgpState::Fits);
            assert_eq!(state_for(TEXT, &[]).await.state, PgpState::ForOthers);
            // One that does not fit is a bad one, whoever it was for.
            assert_eq!(state_for(b"other", &[&pia]).await.state, PgpState::Wrong);
        }
    });
}

#[test]
fn a_key_says_what_it_can_do() {
    within(60, async {
        let mara = Person::made(builder("Mara").add_userid("M\u{202e}\u{7}ara <not an address>"));
        let looked = mara.look().await;
        assert_eq!(looked.name, mara.name());
        assert_eq!(looked.addresses, ["mara@example.org"]);
        assert!(looked.names.contains(&"Mara <mara@example.org>".to_owned()));
        assert!(looked.names.contains(&"Mara <not an address>".to_owned()));
        assert!(looked.signs && looked.encrypts && looked.withdrawn.is_none());
        assert_eq!(looked.subkeys.len(), 1);

        // An address that she took back is hers no longer.
        let two = Person::made(builder("Mara").add_userid("mara@example.com"));
        assert_eq!(two.look().await.addresses.len(), 2);
        let primary = two.0.primary_key().key().clone();
        let mut primary = primary.parts_into_secret().unwrap().into_keypair().unwrap();
        let old = two
            .0
            .userids()
            .find(|one| one.userid().value() == b"mara@example.com");
        let revocation = UserIDRevocationBuilder::new()
            .set_reason_for_revocation(ReasonForRevocation::UIDRetired, b"")
            .unwrap()
            .build(&mut primary, &two.0, old.unwrap().userid(), None)
            .unwrap();
        let two = Person(two.0.clone().insert_packets([revocation]).unwrap().0);
        assert_eq!(two.look().await.addresses, ["mara@example.org"]);

        let signs = CertBuilder::new()
            .add_userid("mara@example.org")
            .add_signing_subkey();
        let signs = Person::made(signs);
        let looked = signs.look().await;
        assert!(looked.signs && !looked.encrypts && looked.subkeys.is_empty());
        let sealed = seal(None, &[&mara, &signs]).await;
        let why = Why::Reader {
            at: 1,
            why: Unfit::NotForThis,
        };
        assert!(matches!(sealed, Err(Error::Cannot(found)) if found == why));

        // One that ended or was taken back can still have old mail for it.
        let gone = taken_back(
            &Person::made(builder("Pia").set_validity_period(days(1))),
            ReasonForRevocation::KeyRetired,
            5,
        );
        let looked = gone.look().await;
        assert!(!looked.signs && !looked.encrypts);
        assert!(looked.ended.is_some() && looked.withdrawn.is_some());
        assert_eq!(looked.subkeys.len(), 1);

        // Two in a row, one of them damaged inside.
        let mut damaged = Vec::new();
        damaged.extend([0xc6, 3, 9, 9, 9]);
        damaged.extend(public(&mara.0));
        let keys = PublicKeys::read(&damaged).unwrap();
        let looked = seals().look_at(&keys, now()).await.unwrap();
        assert!(looked[0].is_none() && looked[1].is_some());
    });
}

#[test]
fn our_own_key_is_tried_and_gives_its_public_part() {
    within(60, async {
        let mara = Person::with("Mara", CipherSuite::Cv25519, Profile::RFC9580);
        let looked = seals().look_at_own(mara.locked(), now()).await.unwrap();
        assert_eq!(
            (looked.key.name, &looked.public),
            (mara.name(), &mara.public())
        );
        assert!(looked.is_whole() && looked.can_be_renewed());
        // All of it is here, so it is what others see.
        assert_eq!(looked.key, mara.look().await);
        let refused = async |key: &[u8], passphrase| {
            let found = seals().look_at_own(locked(key, passphrase), now()).await;
            matches!(found, Err(Error::Cannot(Why::Key)))
        };
        assert!(refused(&mara.stored(), "wrong").await);
        assert!(refused(&mara.0.as_tsk().to_vec().unwrap(), PASSPHRASE).await);
    });
}

/// Our key again, with every part under the passphrase by this way.
fn under(person: &Person, way: &S2K) -> Vec<u8> {
    let mut parts = Vec::new();
    for one in person.0.keys().secret() {
        let is_first = one.primary();
        let (key, secret) = one.key().clone().take_secret();
        let SecretKeyMaterial::Unencrypted(secret) = secret else {
            unreachable!()
        };
        let secret = secret.encrypt_with(
            &key,
            way.clone(),
            SymmetricAlgorithm::AES256,
            Some(AEADAlgorithm::OCB),
            &PASSPHRASE.into(),
        );
        let key = key.add_secret(secret.unwrap().into()).0;
        parts.push(if is_first {
            sequoia_openpgp::Packet::from(key.role_into_primary())
        } else {
            key.role_into_subordinate().into()
        });
    }
    let cert = person.0.clone().insert_packets(parts).unwrap().0;
    cert.as_tsk().to_vec().unwrap()
}

#[test]
fn a_passphrase_is_tried_in_every_way() {
    within(60, async {
        let mara = Person::new("Mara");
        let (salt, hash) = ([1; 16], HashAlgorithm::SHA256);
        let (p, m) = (4, 10);
        let argon = S2K::Argon2 { salt, t: 2, p, m };
        for way in [argon, S2K::new_iterated(hash, 65536).unwrap()] {
            let key = under(&mara, &way);
            for (passphrase, opens) in [(PASSPHRASE, true), ("wrong", false)] {
                let looked = seals().look_at_own(locked(&key, passphrase), now()).await;
                assert_eq!(looked.is_ok(), opens);
            }
        }
        // One that would take longer than anybody asks for is not tried.
        let key = under(&mara, &S2K::Argon2 { salt, t: 17, p, m });
        let looked = seals().look_at_own(locked(&key, PASSPHRASE), now()).await;
        assert!(matches!(looked, Err(Error::Cannot(Why::Key))));
    });
}

#[test]
fn a_key_that_is_too_short_is_refused() {
    use sequoia_openpgp::packet::Key;
    use sequoia_openpgp::packet::key::{Key4, SecretParts, SubordinateRole};

    within(60, async {
        let made = |bits| {
            let mara = CertBuilder::new()
                .add_userid("mara@example.org")
                .generate()
                .unwrap()
                .0;
            let key = Key4::<SecretParts, SubordinateRole>::generate_rsa(bits).unwrap();
            let key: Key<SecretParts, SubordinateRole> = key.into();
            let primary = mara.primary_key().key().clone();
            let mut primary = primary.parts_into_secret().unwrap().into_keypair().unwrap();
            let flags = KeyFlags::empty().set_transport_encryption();
            let bound = SignatureBuilder::new(SignatureType::SubkeyBinding);
            let bound = bound.set_key_flags(flags).unwrap();
            let bound = key.bind(&mut primary, &mara, bound).unwrap();
            let parts = [sequoia_openpgp::Packet::from(key), bound.into()];
            Person(mara.insert_packets(parts).unwrap().0)
        };
        assert!(seal(None, &[&made(2048)]).await.is_ok());
        let short = seal(None, &[&made(1536)]).await;
        let why = Why::Reader {
            at: 0,
            why: Unfit::Weak,
        };
        assert!(matches!(short, Err(Error::Cannot(found)) if found == why));
    });
}

#[test]
fn a_private_key_does_not_come_out() {
    within(60, async {
        let mara = Person::new("Mara");
        // Nothing takes one for a public key, however it is asked.
        let stored = mara.stored();
        assert!(PublicKeys::read(&stored).is_err());
        assert_eq!(SecretKey::read(&stored).unwrap().len(), 1);
        let looked = seals().look_at_own(mara.locked(), now()).await.unwrap();
        let cert = <sequoia_openpgp::Cert as sequoia_openpgp::parse::Parse<_>>::from_bytes(
            &looked.public.all()[0],
        );
        assert!(!cert.unwrap().is_tsk());
    });
}
