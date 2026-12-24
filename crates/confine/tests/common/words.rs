//! What the tests ask the prisoner, and what it answers.
#![allow(unreachable_pub)] // It is compiled into both sides.

use serde::{Deserialize, Serialize};

/// Something to do. Whatever can be denied is answered with [`Say::Denied`] or [`Say::Allowed`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Do {
    /// Give the content back.
    Echo,
    /// Give as many bytes, whatever the content is, without reading it.
    Give(u64),
    /// Give content without an end.
    GiveForever,
    /// Answer without an end.
    AnswerForever,
    /// Answer with so many bytes.
    AnswerWith(u32),
    /// Give back what was asked.
    Repeat(Vec<u8>),
    /// Do nothing at all: not even read the content.
    Nothing,
    /// Say the process number.
    Number,
    /// Say everything it was started with: arguments, environment, open handles.
    Belongings,
    /// Print on both standard handles, as a library might.
    Print,
    /// Say the file's bytes from here on.
    ReadFile {
        from: u64,
        count: u64,
    },
    /// Wait until there is something in the file, answer, and end. So a test says when the answer comes, and can see
    /// that it has.
    AnswerOnceWritten,
    /// Write to the file that was handed over.
    WriteFile,
    /// Make a system call.
    Call {
        number: i64,
        with: [i64; 6],
    },
    Open(String),
    /// The same as [`Do::Open`], in a thread of its own.
    OpenInThread(String),
    Create(String),
    List(String),
    /// Ask about a file by its name, without opening it.
    Look(String),
    Remove(String),
    ConnectTcp(String),
    SendUdp(String),
    ConnectUnix(String),
    Run(String),
    /// Open another process, by its number.
    Reach(u64),
    /// Have memory that can be written and run.
    NewCode,
    StartThread,
    /// Take so much memory and use it.
    Take(u64),
    /// Take memory until there is none, in pieces of so many bytes.
    TakeForever(u64),
    /// Have more and more memory in a way that the system's own limit doesn't count, and use it.
    TakeUncounted,
    /// Fill so much memory and leave it with the kernel, where it is in no process.
    TakeUnseen(u64),
    /// Make room for a secret. Says 1 if it is kept out of the swap space.
    KeepSecret,
    /// Compute without an end.
    Spin,
    /// Have the system compute without an end.
    SpinInSystem,
    /// Wait without an end.
    Sleep,
    /// Call itself without an end.
    Recurse,
    Panic(String),
    PanicInAnswer,
    Abort,
    /// Read where nothing is.
    Crash,
    Exit(i32),
    /// End the job with an error.
    Fail,
    /// Close the channel to my-mail and go on.
    Hush,
    /// Take the watch thread out of the way, as code that has taken the helper over can. Says how many it found.
    Blind,
    /// Send itself signals that wait, until no more are taken. Says how many.
    QueueSignals,
    /// Catch the signal that says that the processor time is up, and compute on.
    SpinOn,
}

/// An answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Say {
    Number(u64),
    Text(String),
    Bytes(Vec<u8>),
    /// It could not be done, with the system's error number.
    Denied(i32),
    /// It was done.
    Allowed,
}
