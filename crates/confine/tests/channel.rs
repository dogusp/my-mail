//! Both ends of the channel without a process, so on every system: whatever comes in, however it is cut into pieces.
#![allow(clippy::unwrap_used)] // In what the tests call, too.

use std::io::{self, Read, Write};
use std::pin::Pin;
use std::task::{Context, Poll};

use my_mail_confine::fuzzing::{Outcome, listen, serve};
use my_mail_confine::helper::{Input, Output, Serve};
use my_mail_confine::{Error, Event, Lie, Limits};
use proptest::prelude::*;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

type Asked = (u32, Vec<u8>);
type Said = Vec<u16>;

/// Gives what it has in pieces of different sizes, and makes the reader wait in between.
struct Pieces<'a> {
    rest: &'a [u8],
    sizes: Vec<usize>,
    turn: usize,
}

impl<'a> Pieces<'a> {
    fn new(rest: &'a [u8], sizes: &[usize]) -> Self {
        Self {
            rest,
            sizes: sizes.to_vec(),
            turn: 0,
        }
    }

    fn next(&mut self, room: usize) -> &'a [u8] {
        self.turn += 1;
        let size = self
            .sizes
            .get(self.turn % self.sizes.len().max(1))
            .copied()
            .unwrap_or(usize::MAX);
        let (piece, rest) = self
            .rest
            .split_at(size.max(1).min(room).min(self.rest.len()));
        self.rest = rest;
        piece
    }
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
        room: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        if self.turn.is_multiple_of(3) {
            self.turn += 1;
            context.waker().wake_by_ref();
            return Poll::Pending;
        }
        let piece = self.next(room.remaining());
        room.put_slice(piece);
        Poll::Ready(Ok(()))
    }
}

impl Read for Pieces<'_> {
    fn read(&mut self, room: &mut [u8]) -> io::Result<usize> {
        let piece = self.next(room.len());
        room[..piece.len()].copy_from_slice(piece);
        Ok(piece.len())
    }
}

/// Keeps what is written, a few bytes at a time.
#[derive(Default)]
struct Kept(Vec<u8>);

impl AsyncWrite for Kept {
    fn poll_write(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        bytes: &[u8],
    ) -> Poll<io::Result<usize>> {
        let count = bytes.len().min(1000);
        self.0.extend_from_slice(&bytes[..count]);
        Poll::Ready(Ok(count))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _: &mut Context<'_>) -> Poll<io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

fn limits() -> Limits {
    Limits {
        message: 10_000,
        answers: 50_000,
        content_out: 200_000,
        ..Limits::default()
    }
}

/// Does one job with this for the helper's words. The events, the end, and what was sent.
fn hear(
    asked: &Asked,
    content: &[u8],
    said: &[u8],
    sizes: &[usize],
) -> (Vec<Event<Said>>, Outcome, Vec<u8>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let mut events = Vec::new();
    let mut sent = Kept::default();
    let outcome = runtime.block_on(listen(
        asked,
        Pieces::new(content, sizes),
        // It says nothing before it was told everything: there is no process that could wait for it.
        Pieces::new(said, sizes),
        &mut sent,
        &limits(),
        |event| events.push(event),
    ));
    (events, outcome, sent.0)
}

fn frame(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut whole = vec![kind];
    whole.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
    whole.extend(body);
    whole
}

fn hello(version: &str) -> Vec<u8> {
    let mut body = b"my-mail\x01".to_vec();
    body.push(u8::try_from(version.len()).unwrap());
    body.extend(version.as_bytes());
    body.extend((1_u64 << 30).to_le_bytes());
    body.extend(10_000_u32.to_le_bytes());
    body.extend(300_u32.to_le_bytes());
    body.push(0);
    frame(1, &body)
}

/// Says the number, then the content, then the bytes of the request.
struct Teller;

impl Serve for Teller {
    type Request = Asked;
    type Answer = Said;

    fn serve(
        &mut self,
        (number, bytes): Asked,
        input: &mut Input<'_>,
        output: &mut Output<'_, Said>,
    ) -> io::Result<()> {
        output.answer(&vec![(number % 1000) as u16])?;
        io::copy(input, output)?;
        output.answer(&bytes.into_iter().map(u16::from).collect())
    }
}

/// One job with both ends of the channel, without a process or a pipe between them.
fn both(asked: &Asked, content: &[u8], sizes: &[usize]) -> (Vec<Event<Said>>, Outcome) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let (heard, said, outcome) = runtime.block_on(async {
        let (near, far) = tokio::io::duplex(1 << 22);
        let (from, to) = tokio::io::split(near);
        let (mut far_from, mut far_to) = tokio::io::split(far);
        let mut events = Vec::new();
        let limits = limits();
        let host = listen(
            asked,
            Pieces::new(content, sizes),
            from,
            to,
            &limits,
            |event| {
                events.push(event);
            },
        );
        let helper = async {
            // Everything up to the frame that ends the content.
            let mut told = hello("1");
            loop {
                let mut head = [0; 5];
                tokio::io::AsyncReadExt::read_exact(&mut far_from, &mut head)
                    .await
                    .unwrap();
                let length = u32::from_le_bytes([head[1], head[2], head[3], head[4]]);
                let mut body = vec![0; length as usize];
                tokio::io::AsyncReadExt::read_exact(&mut far_from, &mut body)
                    .await
                    .unwrap();
                told.extend(head);
                told.extend(body);
                if head[0] == 4 {
                    break;
                }
            }
            let mut said = Vec::new();
            assert!(serve(
                &mut Teller,
                Pieces::new(&told, sizes),
                &mut said,
                "1"
            ));
            tokio::io::AsyncWriteExt::write_all(&mut far_to, &said)
                .await
                .unwrap();
            said
        };
        let (outcome, said) = tokio::join!(host, helper);
        (events, said, outcome)
    });
    assert_ne!(said, b"");
    (heard, outcome)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 128, ..ProptestConfig::default() })]

    #[test]
    fn both_ends_understand_each_other(
        number: u32,
        bytes in prop::collection::vec(any::<u8>(), 0..3000),
        content in prop::collection::vec(any::<u8>(), 0..150_000),
        sizes in prop::collection::vec(1_usize..70_000, 0..6),
    ) {
        let (events, outcome) = both(&(number, bytes.clone()), &content, &sizes);
        prop_assert!(matches!(outcome, Outcome::Done), "{:?}", outcome);
        let mut answers = Vec::new();
        let mut back = Vec::new();
        for event in events {
            match event {
                Event::Answer(answer) => answers.push(answer),
                Event::Content(piece) => {
                    prop_assert_eq!(answers.len(), 1, "content keeps its place between the answers");
                    back.extend(piece);
                }
            }
        }
        prop_assert!(back == content);
        prop_assert_eq!(answers.len(), 2);
        prop_assert!(answers[1].iter().copied().eq(bytes.iter().copied().map(u16::from)));
    }

    #[test]
    fn whatever_a_helper_says_is_heard_or_refused(
        said in prop::collection::vec(
            prop_oneof![
                (0x80_u8..0x88, prop::collection::vec(any::<u8>(), 0..20)).prop_map(|(kind, body)| frame(kind, &body)),
                prop::collection::vec(any::<u8>(), 0..12),
            ],
            0..20,
        ).prop_map(|frames| frames.concat()),
        sizes in prop::collection::vec(1_usize..40, 0..6),
    ) {
        let (events, _, _) = hear(&(1, Vec::new()), b"content", &said, &sizes);
        let heard: usize = events.iter().map(|event| match event {
            Event::Content(piece) => piece.len(),
            Event::Answer(_) => 5,
        }).sum();
        prop_assert!(heard <= said.len());
    }

    #[test]
    fn whatever_a_helper_is_told_it_comes_to_an_end(
        told in prop::collection::vec(
            prop_oneof![
                Just(hello("1")),
                (0_u8..6, prop::collection::vec(any::<u8>(), 0..20)).prop_map(|(kind, body)| frame(kind, &body)),
                prop::collection::vec(any::<u8>(), 0..12),
            ],
            0..20,
        ).prop_map(|frames| frames.concat()),
        sizes in prop::collection::vec(1_usize..40, 0..6),
    ) {
        serve(&mut Teller, Pieces::new(&told, &sizes), io::sink(), "1");
    }
}

#[test]
fn a_channel_that_ends_early_is_told_from_one_that_lies() {
    let asked = (1, Vec::new());
    let answer = frame(0x83, &[1, 5]);
    let (events, outcome, _) = hear(&asked, b"", &answer, &[]);
    assert_eq!(events, [Event::Answer(vec![5])]);
    assert!(matches!(outcome, Outcome::Closed));
    let (_, outcome, _) = hear(&asked, b"", &answer[..4], &[]);
    assert!(matches!(outcome, Outcome::Closed));
    let (_, outcome, _) = hear(&asked, b"", &frame(0x77, b""), &[]);
    assert!(matches!(
        outcome,
        Outcome::Failed(Error::Nonsense(Lie::OutOfPlace))
    ));
}

#[test]
fn a_helper_is_told_apart_by_its_version_and_refuses_disorder() {
    let request = frame(2, &[1, 0]);
    let end = frame(4, b"");
    let give = frame(3, b"content");
    let ok = |parts: &[&[u8]]| serve(&mut Teller, &parts.concat()[..], io::sink(), "1");
    let hello_1 = hello("1");
    assert!(ok(&[]));
    assert!(ok(&[&hello_1]));
    assert!(ok(&[&hello_1, &request, &end]));
    assert!(ok(&[
        &hello_1, &request, &give, &give, &end, &request, &end
    ]));
    for wrong in [
        &[&hello("2")[..]][..],
        &[&request],
        &[&hello_1, &hello_1],
        &[&hello_1, &end],
        &[&hello_1, &give],
        &[&hello_1, &request],
        &[&hello_1, &request, &give],
        &[&hello_1, &request, &request, &end],
        &[&hello_1, &request, &end, &end],
        &[&hello_1, &frame(2, &[1]), &end],
        &[&hello_1, &request, &frame(3, b""), &end],
        &[&hello_1, &frame(0x83, b"")],
        &[&hello_1[..10]],
    ] {
        assert!(!ok(wrong), "{wrong:?}");
    }
}

#[test]
fn a_broken_channel_ends_the_helper() {
    struct Broken;
    impl Write for Broken {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let told = [hello("1"), frame(2, &[1, 0]), frame(4, b"")].concat();
    assert!(!serve(&mut Teller, &told[..], Broken, "1"));
}

/// Where helpers cannot be locked in yet, none is started.
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
#[tokio::test]
async fn nothing_runs_without_a_lock() {
    use my_mail_confine::{Helper, Program, Step};
    let program = Program::beside_this_one("anything").unwrap();
    let Err(Error::NotConfined(refusal)) = Helper::start(program, Limits::default()).await else {
        panic!("it started")
    };
    assert_eq!(refusal.step, Step::System);
}
