//! What the program does and does not do for whoever asks it.
#![cfg(all(feature = "program", target_os = "linux"))]
#![allow(clippy::unwrap_used)]

mod common;

use common::{Made, Person, TEXT, now, within};
use my_mail_confine::{Event, Helper, Limits, Program, Secret};
use my_mail_seal::pgp::{Fingerprint, Message, Pick};
use my_mail_seal::protocol::{Answer, ContentWork, KeyWork, PGP_TICKET, Work};

async fn helper() -> Helper {
    let program = Program::at(env!("CARGO_BIN_EXE_my-mail-seal"));
    Helper::start(program, Limits::default()).await.unwrap()
}

async fn ask(helper: &mut Helper, work: &Work, content: &[u8]) -> Option<(Answer, usize)> {
    let mut job = helper.job::<Answer, _, _>(work, content).ok()?;
    let (mut said, mut length) = (None, 0);
    while let Some(event) = job.next().await.ok()? {
        match event {
            Event::Answer(answer) => said = Some(answer),
            Event::Content(piece) => length += piece.len(),
        }
    }
    Some((said?, length))
}

fn seconds() -> i64 {
    let since = now().duration_since(std::time::UNIX_EPOCH).unwrap();
    since.as_secs().try_into().unwrap()
}

#[test]
fn it_does_one_thing_in_its_life() {
    within(30, async {
        let pia = Person::new("Pia");
        let message = Message::read(&Made::default().seal(TEXT, &pia)).unwrap();
        let ours = pia.look().await.subkeys;
        let Pick::Ours { header, .. } = message.pick(&ours).unwrap() else {
            unreachable!()
        };
        let work = |part| {
            Work::Keys(KeyWork::UnlockPgp {
                own: pia.locked(),
                part,
                header: header.clone(),
            })
        };
        let mut keys = helper().await;
        let (answer, nothing) = ask(&mut keys, &work(ours[0].name), b"").await.unwrap();
        let Answer::Ticket { ticket, .. } = answer else {
            unreachable!()
        };
        assert_eq!((ticket.len(), nothing), (PGP_TICKET, 0));
        // Not the same again, and not the content with what it knows now.
        assert!(ask(&mut keys, &work(ours[0].name), b"").await.is_none());
        assert!(!keys.is_running());
        let nobody = work(Fingerprint::V4([0; 20]));
        let (answer, _) = ask(&mut helper().await, &nobody, b"").await.unwrap();
        assert!(matches!(answer, Answer::Cannot(_)));
    });
}

#[test]
fn a_failure_is_one_word() {
    within(60, async {
        let pia = Person::new("Pia");
        let made = Made::default().seal(TEXT, &pia);
        for (ticket, message) in [
            (Secret::zeros(PGP_TICKET), &made[..]),
            (Secret::zeros(0), &made),
            (Secret::from(&[9; PGP_TICKET][..]), &made),
            (Secret::from(&[9; 20][..]), &made),
            (Secret::from(&[9; PGP_TICKET][..]), b"nonsense"),
            (Secret::from(&[9; PGP_TICKET][..]), b""),
        ] {
            let work = Work::Content(ContentWork::OpenPgp {
                ticket,
                keys: vec![vec![1]],
                readers: vec![],
                now: seconds(),
            });
            let said = ask(&mut helper().await, &work, message).await.unwrap();
            assert!(matches!(said, (Answer::Failed, 0)));
        }
    });
}
