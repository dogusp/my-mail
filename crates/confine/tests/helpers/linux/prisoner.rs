//! A helper for the tests: it does what it is asked, breaking out among it, and reports how that went.

#[path = "../../common/words.rs"]
mod words;

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::process::ExitCode;

use my_mail_confine::helper::{self, Input, Output, Serve};
use words::{Do, Say};

struct Prisoner {
    file: Option<File>,
}

/// How an attempt went. What it gave is closed again.
fn went<T>(attempt: io::Result<T>) -> Say {
    match attempt {
        Ok(_) => Say::Allowed,
        Err(error) => Say::Denied(error.raw_os_error().unwrap_or(-1)),
    }
}

/// One system call. The return value, or the error.
fn call(number: i64, with: [i64; 6]) -> io::Result<i64> {
    // SAFETY: none in general; the tests ask for calls that the filter refuses, or with harmless arguments. If one
    // gets through and does harm, it does it to this process, and the test fails, which is what it is for.
    let result =
        unsafe { libc::syscall(number, with[0], with[1], with[2], with[3], with[4], with[5]) };
    if result == -1 {
        Err(io::Error::last_os_error())
    } else {
        Ok(result)
    }
}

/// Takes memory and writes into all of it.
fn take(bytes: u64) -> Vec<u8> {
    let mut memory = vec![0_u8; usize::try_from(bytes).unwrap()];
    for page in memory.chunks_mut(4096) {
        page[0] = 1;
    }
    std::hint::black_box(memory)
}

/// A handler that never comes back.
extern "C" fn nap(_: libc::c_int) {
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

/// A handler that does nothing.
extern "C" fn ignore(_: libc::c_int) {}

fn handle(signal: libc::c_int, handler: extern "C" fn(libc::c_int)) {
    // SAFETY: both handlers are functions of the right type and touch no memory of the program.
    let before = unsafe { libc::signal(signal, handler as *const () as libc::sighandler_t) };
    assert_ne!(before, libc::SIG_ERR);
}

/// Sends every other thread of this process a signal whose handler keeps it for ever.
fn blind() -> u64 {
    handle(libc::SIGABRT, nap);
    let own = i64::from(std::process::id());
    let hit = (own + 1..own + 20_000).filter(|thread| {
        call(
            libc::SYS_tgkill,
            [own, *thread, libc::SIGABRT.into(), 0, 0, 0],
        )
        .is_ok()
    });
    hit.count() as u64
}

fn queue_signals() -> u64 {
    let own = i64::from(std::process::id());
    let all = u64::MAX;
    call(
        libc::SYS_rt_sigprocmask,
        [0, (&raw const all).addr().cast_signed() as i64, 0, 8, 0, 0],
    )
    .unwrap();
    (0..1_000_000)
        .take_while(|_| call(libc::SYS_tgkill, [own, own, 40, 0, 0, 0]).is_ok())
        .count() as u64
}

#[allow(unconditional_recursion)]
fn recurse(depth: u64) -> u64 {
    let room = std::hint::black_box([depth; 64]);
    recurse(depth + 1) + room[0]
}

impl Serve for Prisoner {
    type Request = Do;
    type Answer = Say;

    #[allow(clippy::too_many_lines)] // One line for each thing to try.
    fn serve(
        &mut self,
        request: Do,
        input: &mut Input<'_>,
        output: &mut Output<'_, Say>,
    ) -> io::Result<()> {
        let answer = match request {
            Do::Echo => Say::Number(io::copy(input, output)?),
            Do::Give(count) => {
                io::copy(&mut io::repeat(7).take(count), output)?;
                Say::Number(count)
            }
            Do::GiveForever => {
                io::copy(&mut io::repeat(7), output)?;
                return Ok(());
            }
            Do::AnswerForever => loop {
                output.answer(&Say::Allowed)?;
            },
            Do::AnswerWith(count) => {
                match output.answer(&Say::Bytes(vec![7; count as usize])) {
                    Ok(()) => return Ok(()),
                    // It can go on after an answer that was too large.
                    Err(error) => Say::Text(error.kind().to_string()),
                }
            }
            Do::Repeat(bytes) => Say::Bytes(bytes),
            Do::Nothing => return Ok(()),
            Do::Number => Say::Number(std::process::id().into()),
            Do::Belongings => {
                let open: Vec<_> = (0..4096)
                    .filter(|number| {
                        call(libc::SYS_fcntl, [*number, libc::F_GETFD.into(), 0, 0, 0, 0]).is_ok()
                    })
                    .collect();
                let arguments = std::env::args_os().count() - 1;
                let environment = std::env::vars_os().count();
                Say::Text(format!(
                    "{arguments} arguments, {environment} variables, {} open",
                    open.len()
                ))
            }
            Do::Print => {
                println!("a library says something");
                eprintln!("and complains");
                // SAFETY: a constant text that ends with a zero.
                unsafe { libc::puts(c"in C too".as_ptr()) };
                // SAFETY: nothing means all of C's streams.
                unsafe { libc::fflush(std::ptr::null_mut()) };
                Say::Allowed
            }
            Do::ReadFile { from, count } => match &mut self.file {
                None => Say::Text("no file".to_owned()),
                Some(file) => {
                    let mut bytes = Vec::new();
                    file.seek(SeekFrom::Start(from))?;
                    file.take(count).read_to_end(&mut bytes)?;
                    Say::Bytes(bytes)
                }
            },
            Do::WriteFile => went(self.file.as_mut().unwrap().write(b"changed")),
            Do::Call { number, with } => went(call(number, with)),
            Do::Open(path) => went(File::open(path)),
            Do::Create(path) => went(File::create(path)),
            Do::List(path) => went(std::fs::read_dir(path)),
            Do::ConnectTcp(address) => went(std::net::TcpStream::connect(address)),
            Do::SendUdp(address) => went(
                std::net::UdpSocket::bind("127.0.0.1:0").and_then(|udp| udp.send_to(b"x", address)),
            ),
            Do::ConnectUnix(path) => went(std::os::unix::net::UnixStream::connect(path)),
            Do::Run(program) => went(std::process::Command::new(program).spawn()),
            Do::StartThread => went(std::thread::Builder::new().spawn(|| ())),
            Do::Take(bytes) => {
                take(bytes);
                Say::Allowed
            }
            Do::TakeForever => {
                let mut all = Vec::new();
                loop {
                    all.push(take(16 * 1024 * 1024));
                }
            }
            Do::Spin => loop {
                std::hint::spin_loop();
            },
            Do::Sleep => loop {
                std::thread::sleep(std::time::Duration::from_secs(3600));
            },
            Do::Recurse => Say::Number(recurse(0)),
            Do::Panic(text) => panic!("{text}"),
            Do::PanicInAnswer => {
                output.write_all(&[7; 100])?;
                panic!("in the middle");
            }
            Do::Abort => std::process::abort(),
            Do::Crash => {
                // SAFETY: it is not; that is the point. Nothing is ever at this address.
                let nothing =
                    unsafe { std::ptr::read_volatile(std::ptr::without_provenance::<u8>(8)) };
                Say::Number(nothing.into())
            }
            Do::Exit(code) => std::process::exit(code),
            Do::Fail => return Err(io::ErrorKind::Other.into()),
            Do::KeepSecret => Say::Number(my_mail_confine::Secret::zeros(100).is_locked().into()),
            Do::Blind => Say::Number(blind()),
            Do::QueueSignals => Say::Number(queue_signals()),
            Do::SpinOn => {
                handle(libc::SIGXCPU, ignore);
                loop {
                    std::hint::spin_loop();
                }
            }
            Do::Hush => {
                for number in 3..16 {
                    let _ = call(libc::SYS_close, [number, 0, 0, 0, 0, 0]);
                }
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(3600));
                }
            }
        };
        output.answer(&answer)
    }
}

pub(crate) fn main() -> ExitCode {
    helper::run(|file| Prisoner { file })
}
