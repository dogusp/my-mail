//! A helper for the tests: it does what it is asked, breaking out among it, and reports how that went.

#[cfg_attr(target_os = "linux", path = "../system/linux.rs")]
#[cfg_attr(target_os = "macos", path = "../system/macos.rs")]
#[cfg_attr(target_os = "windows", path = "../system/windows.rs")]
mod system;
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

/// Far more than a test allows. Where a limit doesn't hold, the test says so, and the machine isn't used up.
const TOO_MUCH: u64 = 4 << 30;

/// Takes memory and writes into all of it, unless it is [`TOO_MUCH`].
fn take(bytes: u64) -> Vec<u8> {
    let mut memory = vec![0_u8; usize::try_from(bytes).unwrap()];
    if bytes >= TOO_MUCH {
        return std::hint::black_box(memory);
    }
    for page in memory.chunks_mut(4096) {
        page[0] = 1;
    }
    std::hint::black_box(memory)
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
                let arguments = std::env::args_os().count() - 1;
                let environment = std::env::vars_os().count();
                let open = system::open();
                Say::Text(format!(
                    "{arguments} arguments, {environment} variables, {open} open"
                ))
            }
            Do::Print => {
                println!("a library says something");
                eprintln!("and complains");
                system::print_in_c();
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
            Do::AnswerOnceWritten => {
                let file = self.file.as_mut().unwrap();
                while file.read(&mut [0])? == 0 {
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                output.answer(&Say::Allowed)?;
                std::process::exit(0);
            }
            Do::WriteFile => went(self.file.as_mut().unwrap().write(b"changed")),
            Do::Call { number, with } => went(system::call(number, with)),
            Do::Open(path) => went(File::open(path)),
            Do::OpenInThread(path) => {
                let open = std::thread::Builder::new().spawn(move || File::open(path));
                went(open.and_then(|thread| thread.join().unwrap()))
            }
            Do::Create(path) => went(File::create(path)),
            Do::List(path) => went(std::fs::read_dir(path)),
            Do::Look(path) => went(std::fs::symlink_metadata(path)),
            Do::Remove(path) => went(std::fs::remove_file(path)),
            Do::ConnectTcp(address) => went(std::net::TcpStream::connect(address)),
            Do::SendUdp(address) => went(
                std::net::UdpSocket::bind("127.0.0.1:0").and_then(|udp| udp.send_to(b"x", address)),
            ),
            Do::ConnectUnix(path) => went(system::connect(&path)),
            Do::Run(program) => went(std::process::Command::new(program).spawn()),
            Do::Reach(process) => went(system::reach(process)),
            Do::NewCode => went(system::new_code()),
            Do::StartThread => went(std::thread::Builder::new().spawn(|| ())),
            Do::Take(bytes) => {
                take(bytes);
                Say::Allowed
            }
            Do::TakeForever(piece) => {
                let all: Vec<_> = (0..TOO_MUCH / piece).map(|_| take(piece)).collect();
                std::hint::black_box(all);
                Say::Allowed
            }
            Do::TakeUncounted => went(system::take_uncounted(TOO_MUCH)),
            Do::TakeUnseen(bytes) => went(system::take_unseen(bytes)),
            Do::Spin => loop {
                std::hint::spin_loop();
            },
            // Giving the turn away would do too, but takes for ever where others are waiting for one. The system fetches and
            // empties every page anew here: so large a piece goes back to it each time.
            Do::SpinInSystem => loop {
                take(64 << 20);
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
            Do::Blind => Say::Number(system::blind()),
            Do::QueueSignals => Say::Number(system::queue_signals()),
            Do::SpinOn => {
                system::ignore_the_first_warning();
                loop {
                    std::hint::spin_loop();
                }
            }
            Do::Hush => {
                system::close_all();
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(3600));
                }
            }
        };
        output.answer(&answer)
    }
}

pub(crate) fn main() -> ExitCode {
    system::prepare();
    helper::run(|file| Prisoner { file })
}
