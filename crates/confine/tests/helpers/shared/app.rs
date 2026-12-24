//! Stands in for my-mail: starts a helper, lets it take its watch thread out of the way and go to work, prints its
//! process number and waits to be killed.

use std::io::Write;
use std::time::Duration;

use my_mail_confine::{Event, Helper, Limits, Program};

#[path = "../../common/words.rs"]
mod words;
use words::{Do, Say};

async fn ask(helper: &mut Helper, what: &Do) -> u64 {
    let mut job = helper.job::<Say, _, _>(what, tokio::io::empty()).unwrap();
    let mut said = None;
    while let Some(event) = job.next().await.unwrap() {
        if let Event::Answer(Say::Number(number)) = event {
            said = Some(number);
        }
    }
    said.unwrap()
}

/// Starts a helper, forks, and starts one in the copy, in which no thread of before is left.
#[cfg(target_os = "linux")]
fn fork() {
    let start = || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let program = Program::beside_this_one("confine-test-prisoner").unwrap();
            let mut helper = Helper::start(program, Limits::default()).await.unwrap();
            ask(&mut helper, &Do::Number).await
        })
    };
    assert_ne!(start(), 0);
    let parent = std::process::id();
    // SAFETY: the only other thread is the one that starts helpers, which waits and holds nothing.
    let child = unsafe { libc::fork() };
    if child == 0 {
        // If the copy hangs, the test ends its parent; the copy, and with it its helper, must go too.
        // SAFETY: two calls without pointers.
        unsafe {
            assert_eq!(libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL), 0);
            if u32::try_from(libc::getppid()) != Ok(parent) {
                libc::_exit(1);
            }
        }
        if std::env::args().nth(2).as_deref() == Some("hang") {
            println!("{}", std::process::id());
            std::thread::sleep(std::time::Duration::from_secs(60));
        }
        assert_ne!(start(), 0);
        println!("a helper ran in the copy");
        std::process::exit(0);
    }
    let mut status = 0;
    // SAFETY: a process of ours and a place for its status.
    assert_eq!(unsafe { libc::waitpid(child, &raw mut status, 0) }, child);
    assert_eq!(status, 0);
}

pub(crate) fn main() {
    let work = match std::env::args().nth(1).unwrap().as_str() {
        #[cfg(target_os = "linux")]
        "fork" => return fork(),
        "sleep" => Do::Sleep,
        _ => Do::Spin,
    };
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let program = Program::beside_this_one("confine-test-prisoner").unwrap();
        let mut helper = Helper::start(program, Limits::default()).await.unwrap();
        let process = ask(&mut helper, &Do::Number).await;
        // Windows needs no watch in the helper, and on macOS there is nothing but it (`src/sys/macos/mod.rs`).
        let watches = u64::from(cfg!(target_os = "linux"));
        assert_eq!(ask(&mut helper, &Do::Blind).await, watches);
        let mut job = helper.job::<Say, _, _>(&work, tokio::io::empty()).unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(200), job.next())
                .await
                .is_err()
        );
        println!("{process}");
        std::io::stdout().flush().unwrap();
        let _ = job.next().await;
    });
}
