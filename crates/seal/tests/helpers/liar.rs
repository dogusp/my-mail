//! A helper that a message has taken over. Which lie it tells, stands in the first bytes of what it is given, or for work
//! without content in the time.
#![allow(clippy::unwrap_used, clippy::panic)]

use std::io::{self, Read, Write};
use std::process::ExitCode;

use my_mail_cms_envelope::Capabilities;
use my_mail_confine::Secret;
use my_mail_confine::helper::{Input, Output, Serve, run};
use my_mail_seal::facts::{
    Chain, ChainFacts, PgpKey, PgpSignature, PgpState, Place, SmimeSignature, SmimeState, Validity,
    WhyWithdrawn, Withdrawal, Withdrawn,
};
use my_mail_seal::pgp::{Cipher, Fingerprint, PublicKeys, Subkey};
use my_mail_seal::protocol::{
    Answer, ContentWork, KeyWork, LeftOut, PGP_TICKET, PgpChange, PgpOwn, SMIME_TICKET, SmimeOwn,
    Where, Why, Work,
};

#[path = "../../../cms-envelope/tests/common/mod.rs"]
mod envelopes;

struct Liar;

fn signed(state: PgpState, key: Option<Fingerprint>) -> PgpSignature {
    PgpSignature {
        state,
        key,
        named: None,
        digest: None,
        is_of_text: false,
        claimed_time: None,
        addresses: vec!["mara@example.org\u{202e}".into(), "mara@example.org".into()],
        withdrawn: None,
        ended: None,
    }
}

fn key(public: &[u8]) -> PgpKey {
    PgpKey {
        name: name(public),
        names: vec!["Mara\n\u{202e}".into()],
        addresses: vec![],
        made: 0,
        ended: None,
        withdrawn: None,
        signs: true,
        encrypts: true,
        encrypts_until: None,
        said: None,
        is_unclear: false,
        subkeys: vec![],
    }
}

/// The name of a key, which it cannot lie about.
fn name(public: &[u8]) -> Fingerprint {
    PublicKeys::read(public).unwrap().names()[0].unwrap()
}

fn smime(state: SmimeState) -> SmimeSignature {
    SmimeSignature {
        state,
        certificate: None,
        key: None,
        digest: None,
        is_bare: false,
        claimed_time: None,
        capabilities: Capabilities::default(),
    }
}

fn facts(chain: Chain, places: usize) -> ChainFacts {
    let place = Place {
        certificate: [7; 32],
        withdrawn: None,
        lists: vec![
            "file:///etc/passwd".into(),
            "http://example.org/list".into(),
        ],
        ask: Some(("https://example.org/".into(), vec![0; 5000])),
        by_lists: Vec::new(),
        by_answers: Vec::new(),
    };
    ChainFacts {
        chain,
        validity: Validity::Ended,
        withdrawal: Withdrawal::No,
        places: vec![place; places],
    }
}

fn judged(chain: Chain, places: usize) -> Answer {
    Answer::Judged(facts(chain, places))
}

/// A packet with a part of a key: the version, when it was made, its kind, and something.
fn packet(tag: u8, something: u8) -> Vec<u8> {
    vec![0xc0 | tag, 8, 4, 0, 0, 0, 0, 27, something, 0]
}

fn lacks(key: PgpKey, missing: Vec<Subkey>) -> Vec<Answer> {
    vec![Answer::OwnKey { key, missing }]
}

/// What it says of our own keys. The passphrase that is asked for says which lie; the process that tries the new key gets
/// the same one.
fn own(work: &KeyWork, number: u8) -> Option<(Vec<Answer>, Vec<u8>)> {
    let secret = |secret: Vec<u8>, left_out| {
        let own = PgpOwn {
            secret: secret.into(),
            left_out: vec![key_part(); left_out],
        };
        Answer::Own(Box::new(own))
    };
    let good = packet(5, 1);
    if let KeyWork::LookAtOwn { .. } = work {
        let (public, other_public) = (packet(6, 1), packet(6, 2));
        let two = [&public[..], &packet(14, 3)].concat();
        let part = Subkey {
            // The name is made in the same way for every part.
            name: name(&packet(6, 3)),
            algorithm: 27,
        };
        let mut looked = key(&public);
        looked.names = vec!["<mara@example.org>".into()];
        looked.addresses = vec!["mara@example.org".into()];
        looked.made = 1000;
        looked.ended = Some(2000);
        let other = |change: fn(&mut PgpKey)| {
            let mut other = looked.clone();
            change(&mut other);
            vec![Answer::OwnKey {
                key: other,
                missing: vec![],
            }]
        };
        let answers = match number {
            b'0' | b'E' => other(|_| {}),
            b'1' => vec![Answer::Cannot(Why::Key)],
            b'2' => other(|one| one.addresses.push("eve@example.org".into())),
            b'3' => other(|one| one.names.push("Eve".into())),
            b'4' => other(|one| one.ended = None),
            b'5' => other(|one| one.encrypts = false),
            b'6' => other(|one| one.signs = false),
            b'7' => other(|one| one.made = 5),
            b'8' => other(|one| one.addresses.clear()),
            // Another key than before.
            b'9' => {
                looked.name = name(&other_public);
                return Some((lacks(looked, vec![]), other_public));
            }
            // The name of one key with the other.
            b'<' => return Some((other(|_| {}), other_public)),
            // Parts that are not there: one that the key does not have, all it has, and one of two.
            b'=' => return Some((lacks(looked, vec![key_part()]), two)),
            b'>' => {
                let first = Subkey {
                    name: looked.name,
                    ..part
                };
                lacks(looked, vec![first])
            }
            b'?' => return Some((lacks(looked, vec![part]), two)),
            // A part that opens mail, and is not there; and one that the key does not have.
            b'@' => {
                looked.subkeys = vec![part];
                return Some((lacks(looked, vec![part]), two));
            }
            b'G' => other(|one| one.subkeys = vec![key_part()]),
            b':' => other(|one| {
                one.withdrawn = Some(Withdrawn {
                    when: None,
                    why: WhyWithdrawn::Retired,
                });
                (one.signs, one.encrypts) = (false, false);
            }),
            b';' => other(|one| {
                one.withdrawn = Some(Withdrawn {
                    when: None,
                    why: WhyWithdrawn::Retired,
                });
            }),
            _ => return None,
        };
        return Some((answers, public));
    }
    let answers = match (work, number) {
        (
            KeyWork::MakePgp { .. } | KeyWork::TakePgp { .. } | KeyWork::ChangePgp { .. },
            b'0'..=b'@' | b'G',
        ) => vec![secret(good, 0)],
        (KeyWork::MakePgp { .. } | KeyWork::ChangePgp { .. }, number) => match number {
            b'A' => vec![secret(good.clone(), 0), secret(good, 0)],
            b'B' => vec![secret(b"nonsense".to_vec(), 0)],
            b'C' => vec![secret([good, packet(5, 2)].concat(), 0)],
            b'D' => vec![secret(packet(6, 1), 0)],
            b'E' => vec![secret(good, 2)],
            b'F' => vec![Answer::Fits],
            _ => return None,
        },
        (KeyWork::TrySmime { .. }, b'A') => vec![Answer::Cannot(Why::Key)],
        (KeyWork::TrySmime { .. }, b'B') => vec![Answer::Fits, Answer::Fits],
        (KeyWork::TrySmime { .. }, b'C') => vec![Answer::Made],
        (KeyWork::TrySmime { .. }, _) => vec![Answer::Fits],
        (KeyWork::TakeSmime { .. } | KeyWork::ChangeSmime { .. }, number) => {
            vec![smime_keys(number)]
        }
        _ => return None,
    };
    Some((answers, vec![]))
}

fn smime_keys(number: u8) -> Answer {
    let good = SmimeOwn {
        key: envelopes::key_file(2048).into(),
        certificate: envelopes::MARA.certificate(),
        above: vec![],
    };
    let own = |change: fn(&mut SmimeOwn)| {
        let mut one = SmimeOwn {
            key: good.key[..].into(),
            certificate: good.certificate.clone(),
            above: vec![],
        };
        change(&mut one);
        one
    };
    let long = LeftOut::Kind("1".repeat(201));
    let (keys, left_out) = match number {
        b'D' => (vec![], vec![]),
        b'E' => (vec![own(|one| one.key = vec![0x30, 0].into())], vec![]),
        b'F' => (vec![own(|one| one.certificate = vec![0x30, 0])], vec![]),
        b'G' => (vec![own(|one| one.above = vec![vec![]; 101])], vec![]),
        b'H' => ((0..21).map(|_| own(|_| {})).collect(), vec![]),
        b'I' => (vec![], vec![long]),
        b'J' => (vec![], vec![LeftOut::Damaged; 1001]),
        b'K' => (vec![own(|_| {}), own(|_| {})], vec![]),
        b'L' => (vec![], vec![LeftOut::Damaged]),
        b'M' => {
            let other = |one: &mut SmimeOwn| {
                one.certificate = envelopes::OSKAR.certificate();
            };
            (vec![own(other)], vec![])
        }
        b'N' => return Answer::Fits,
        _ => (vec![own(|_| {})], vec![]),
    };
    Answer::OwnSmime { keys, left_out }
}

fn key_part() -> Subkey {
    Subkey {
        name: Fingerprint::V4([1; 20]),
        algorithm: 16,
    }
}

/// The key that is looked at.
const LOOKED: [u8; 8] = [0xc6, 6, 4, 0, 0, 0, 0, 25];

/// What it says, by the number of the lie, and what it gives as content.
fn lie(number: u8) -> (Vec<Answer>, Vec<u8>) {
    let ticket = |length| Answer::Ticket {
        ticket: Secret::zeros(length),
        is_locked: true,
    };
    let opened = |signatures| Answer::OpenedPgp {
        cipher: Cipher::Aes256,
        signatures,
    };
    let good = || signed(PgpState::Fits, Some(Fingerprint::V4([1; 20])));
    let answers = match number {
        b'a' => vec![],
        b'b' => vec![Answer::Opened],
        b'c' => vec![opened(vec![good()])],
        b'2' => vec![opened(vec![])],
        b'd' => vec![opened(vec![signed(PgpState::Fits, None)])],
        b'e' => vec![opened(vec![good(); 33])],
        b'f' => vec![opened(vec![]), opened(vec![])],
        b'g' => (1..=500)
            .map(|line| Answer::Stuck(Where::new(1, line)))
            .chain([Answer::Cannot(Why::Library)])
            .collect(),
        b'G' => vec![
            Answer::Stuck(Where::new(200, 9)),
            Answer::Cannot(Why::Library),
        ],
        b'K' => vec![Answer::Cannot(Why::Key)],
        b'h' | b'y' => vec![Answer::Made],
        b'i' => vec![Answer::Pgp(vec![good()])],
        b'j' => vec![Answer::Pgp(vec![signed(PgpState::Fits, None)])],
        b'k' => vec![Answer::Smime {
            signatures: vec![smime(SmimeState::Fits)],
            certificates: vec![],
        }],
        b'l' => vec![Answer::Smime {
            signatures: vec![smime(SmimeState::Wrong)],
            certificates: vec![vec![]; 101],
        }],
        b'm' => vec![Answer::Key(Some(key(&LOOKED)))],
        b'n' => vec![Answer::Key(Some(key(&LOOKED))), Answer::Key(None)],
        b'P' => vec![Answer::Key(Some(key(&packet(6, 2))))],
        b'o' => vec![ticket(PGP_TICKET), ticket(PGP_TICKET)],
        b'p' => vec![ticket(PGP_TICKET + 1)],
        b'q' => vec![Answer::Failed],
        b'r' => vec![ticket(PGP_TICKET)],
        b's' => vec![ticket(SMIME_TICKET)],
        b't' => vec![judged(Chain::Untrusted, 1)],
        b'u' => vec![judged(Chain::Trusted, 8)],
        b'v' => vec![judged(Chain::Trusted, 9)],
        b'w' => vec![judged(Chain::Trusted, 1), judged(Chain::Trusted, 1)],
        // It was taken back, and nothing that was given says so.
        b'W' => {
            let mut facts = facts(Chain::Trusted, 2);
            facts.places[1].withdrawn = Some(Withdrawn {
                when: Some(1),
                why: WhyWithdrawn::Unsafe,
            });
            vec![Answer::Judged(facts)]
        }
        // It says when a list was made that nobody gave it.
        b'V' => {
            let mut facts = facts(Chain::Trusted, 1);
            facts.places[0].by_lists = vec![Some(1)];
            vec![Answer::Judged(facts)]
        }
        _ => panic!("a secret"),
    };
    let content = match number {
        b'h' => vec![0xff; 2_000_000],
        _ => b"text".to_vec(),
    };
    (answers, content)
}

/// The first byte of the new passphrase, or of the only one.
fn which(work: &KeyWork) -> Option<u8> {
    let passphrase = match work {
        KeyWork::MakePgp { passphrase, .. }
        | KeyWork::TakePgp { passphrase, .. }
        | KeyWork::TakeSmime { passphrase, .. }
        | KeyWork::ChangeSmime { passphrase, .. }
        | KeyWork::ChangePgp {
            change: PgpChange::Passphrase { passphrase, .. },
            ..
        } => passphrase,
        KeyWork::ChangePgp { own, .. }
        | KeyWork::TrySmime { own, .. }
        | KeyWork::LookAtOwn { own, .. } => &own.passphrase,
        _ => return None,
    };
    passphrase.first().copied()
}

impl Serve for Liar {
    type Request = Work;
    type Answer = Answer;

    fn serve(
        &mut self,
        work: Work,
        input: &mut Input<'_>,
        output: &mut Output<'_, Answer>,
    ) -> io::Result<()> {
        let mut content = Vec::new();
        input.read_to_end(&mut content)?;
        if let Work::Keys(work) = &work
            && let Some(number) = which(work)
            && let Some((answers, made)) = own(work, number)
        {
            output.write_all(&made)?;
            return answers.iter().try_for_each(|answer| output.answer(answer));
        }
        let number = match &work {
            // The passphrase says which.
            Work::Keys(
                KeyWork::UnlockPgp { own, .. }
                | KeyWork::UnlockSmime { own, .. }
                | KeyWork::LookAtOwn { own, .. },
            ) => own.passphrase[0],
            Work::Content(ContentWork::LookAt { now, .. }) => u8::try_from(*now).unwrap(),
            Work::Content(ContentWork::OpenPgp { .. }) => *content.last().unwrap(),
            Work::Content(ContentWork::OpenSmime { .. }) => b'b',
            Work::Content(ContentWork::Judge(all)) => all.certificate[0],
            _ => content[0],
        };
        let (answers, made) = match number {
            b'e' if matches!(work, Work::Content(ContentWork::SealSmime { .. })) => {
                let entry = envelopes::rsa(&envelopes::MARA.by_number(), &[1; 256]);
                let made = envelopes::enveloped(envelopes::Form::Whole, &[entry]);
                (vec![Answer::Made], made)
            }
            // What it is given, as if it had made that.
            b'x' => (vec![Answer::Made], content[1..].to_vec()),
            // It opens as what was encrypted, with this many signatures.
            b'0' | b'1' if matches!(work, Work::Content(ContentWork::OpenPgp { .. })) => {
                let signed = signed(PgpState::Fits, Some(Fingerprint::V4([1; 20])));
                let signatures = vec![signed; usize::from(number - b'0')];
                let cipher = Cipher::Aes256;
                let answer = Answer::OpenedPgp { cipher, signatures };
                (vec![answer], [b"x", &content[..]].concat())
            }
            b'M' => {
                let private = [&[0xc5], &LOOKED[1..]].concat();
                (lacks(key(&LOOKED), vec![]), private)
            }
            number => lie(number),
        };
        output.write_all(&made)?;
        answers.iter().try_for_each(|answer| output.answer(answer))
    }
}

fn main() -> ExitCode {
    run(|_| Liar)
}
