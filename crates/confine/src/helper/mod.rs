//! The inside: what a helper program is made of.
//!
//! ```no_run
//! use std::fs::File;
//! use std::io::{self, Read, Write};
//! use std::process::ExitCode;
//!
//! use my_mail_confine::helper::{self, Input, Output, Serve};
//!
//! /// Counts the bytes it is given, and gives them back.
//! struct Counter;
//!
//! impl Serve for Counter {
//!     type Request = ();
//!     type Answer = u64;
//!
//!     fn serve(&mut self, (): (), input: &mut Input<'_>, output: &mut Output<'_, u64>) -> io::Result<()> {
//!         let count = io::copy(input, output)?;
//!         output.answer(&count)
//!     }
//! }
//!
//! fn main() -> ExitCode {
//!     helper::run(|_file: Option<File>| Counter)
//! }
//! ```

mod channel;

use std::fs::File;
use std::io;
use std::process::ExitCode;
use std::sync::Mutex;

use serde::Serialize;
use serde::de::DeserializeOwned;

use channel::Stop;
pub use channel::{Input, Output};

use crate::sys;
use crate::wire::{self, BadHello, Confinement, Kind};

/// The helper's own work.
pub trait Serve {
    /// What it is asked. Not a type that contains itself, and no list of things without a size (`Vec<()>`).
    type Request: DeserializeOwned;
    /// What it answers, as often as it likes. The same holds for its form.
    type Answer: Serialize;

    /// Does one job. What it does not read of the content is thrown away.
    ///
    /// Damaged mail is an answer like any other, not an error.
    ///
    /// # Errors
    /// Those of `input` and `output`, which mean that the channel is of no use any more. Any error ends the
    /// helper.
    fn serve(
        &mut self,
        request: Self::Request,
        input: &mut Input<'_>,
        output: &mut Output<'_, Self::Answer>,
    ) -> io::Result<()>;
}

/// The code of a helper that could not lock itself in.
const REFUSED: u8 = 3;
/// The code of a helper that was told something it does not understand.
const CONFUSED: u8 = 4;
/// The code of a helper whose channel broke, or whose work ended with an error.
const BROKEN: u8 = 5;
/// The code of a helper that panicked, the one Rust has.
const PANICKED: u8 = 101;

/// Locks the process in and does jobs until my-mail closes the channel. The whole `main` of a helper.
///
/// `make` is called once, when the process is locked in, with the file that was handed over, if there was one.
/// It is read from its beginning, and nobody else reads through it.
///
/// What a helper needs from the disk (a module of a library) has to be loaded before this is called. Nothing it
/// reads may come from a message then, and no file may stay open: **everything open but the three standard
/// handles is closed.**
///
/// Once it is locked in, nothing can be opened, no thread can be started, and `File::metadata` may fail; a panic
/// says only where it was, never why.
pub fn run<S: Serve>(make: impl FnOnce(Option<File>) -> S) -> ExitCode {
    quiet_panics();
    let handles = match sys::begin() {
        Ok(handles) => handles,
        Err(refusal) => {
            // The channel is still where it was.
            let mut output = io::stdout();
            let _ = channel::say(
                &mut output,
                Kind::Refused,
                &wire::pack_refusal(Some(refusal)),
            );
            return REFUSED.into();
        }
    };
    let (mut input, mut output) = (&handles.input, &handles.output);

    // Our own word, from the process that started us, and of a fixed form: the one thing read before the lock.
    let hello = match channel::greet(&mut input, wire::VERSION) {
        Ok(hello) => hello,
        Err(Stop::Closed) => return ExitCode::SUCCESS,
        Err(Stop::Hello(BadHello::OtherVersion)) => {
            let _ = channel::say(&mut output, Kind::Refused, &wire::pack_refusal(None));
            return REFUSED.into();
        }
        Err(_) => return CONFUSED.into(),
    };
    let files = match sys::lock(&hello, &handles.input) {
        Ok(files) => files,
        Err(refusal) => {
            let _ = channel::say(
                &mut output,
                Kind::Refused,
                &wire::pack_refusal(Some(refusal)),
            );
            return REFUSED.into();
        }
    };
    let ready = Confinement { files }.pack();
    if channel::say(&mut output, Kind::Ready, &ready).is_err() {
        return BROKEN.into();
    }

    let file = hello.file.then_some(handles.file);
    let work = std::panic::AssertUnwindSafe(|| {
        channel::jobs(&mut make(file), &mut input, &mut output, hello.message)
    });
    // Nothing of what the panic left behind is used again.
    if let Ok(stop) = std::panic::catch_unwind(work) {
        return code(&stop).into();
    }
    let place = PLACE.lock().map(|place| place.clone()).unwrap_or_default();
    // It may have happened in the middle of a frame. my-mail then sees nonsense, which is as good.
    let _ = channel::say(&mut output, Kind::Panicked, &place);
    PANICKED.into()
}

/// The code for an end that was no panic.
fn code(stop: &Stop) -> u8 {
    match stop {
        Stop::Closed => 0,
        Stop::Hello(_) | Stop::Told(_) => CONFUSED,
        Stop::Work => BROKEN,
    }
}

/// Where the panic was, ready to be sent.
static PLACE: Mutex<Vec<u8>> = Mutex::new(Vec::new());

/// The text of a panic can hold what was being read. Only its place is kept.
fn quiet_panics() {
    std::panic::set_hook(Box::new(|panic| {
        if let (Some(at), Ok(mut place)) = (panic.location(), PLACE.lock()) {
            *place = wire::pack_place(at.file(), at.line());
        }
    }));
}

/// The reading side without a process, for the fuzz targets.
#[cfg(any(test, feature = "fuzzing"))]
pub(crate) mod fuzzing {
    use std::io::{Read, Write};

    use super::Serve;
    use super::channel::{self, Side, Stop};

    /// Reads `input` as a helper reads its channel, the hello included, and does the jobs in it. Returns whether
    /// everything in it was in order.
    pub fn serve<S: Serve>(
        work: &mut S,
        mut input: impl Read,
        mut output: impl Write,
        version: &str,
    ) -> bool {
        let input: &mut Side<'_> = &mut input;
        match channel::greet(input, version) {
            Ok(hello) => matches!(
                channel::jobs(work, input, &mut output, hello.message),
                Stop::Closed
            ),
            Err(stop) => matches!(stop, Stop::Closed),
        }
    }
}
