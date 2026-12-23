//! A helper for the tests that is none: it is not locked in, and does with the channel what the file it was handed
//! says, one step after the other.
//!
//! ```text
//! w <hex>    write these bytes        r <n>   read so many bytes      e       read until a job's content ends
//! f <hex>    write them for ever      h       hang                    x <n>   exit with this code
//! k          be killed                c       close what it writes to
//! ```

use std::io::{Read, Write};
use std::os::fd::AsFd;

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len() / 2)
        .map(|at| u8::from_str_radix(&hex[2 * at..2 * at + 2], 16).unwrap())
        .collect()
}

fn hang() -> ! {
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

/// Reads frames up to the end of the content.
fn read_job(input: &mut impl Read) {
    loop {
        let mut head = [0; 5];
        if input.read_exact(&mut head).is_err() {
            hang();
        }
        let length = u32::from_le_bytes([head[1], head[2], head[3], head[4]]);
        std::io::copy(&mut input.take(length.into()), &mut std::io::sink()).unwrap();
        if head[0] == 4 {
            return;
        }
    }
}

pub(crate) fn main() {
    let mut script = String::new();
    std::fs::File::from(std::io::stderr().as_fd().try_clone_to_owned().unwrap())
        .read_to_string(&mut script)
        .unwrap();
    let mut input = std::io::stdin().lock();
    let mut output = std::fs::File::from(std::io::stdout().as_fd().try_clone_to_owned().unwrap());
    for line in script.lines() {
        let (what, with) = line.split_once(' ').unwrap_or((line, ""));
        match what {
            "w" => {
                if output.write_all(&bytes(with)).is_err() {
                    return;
                }
            }
            "f" => {
                let all = bytes(with).repeat(1000);
                while output.write_all(&all).is_ok() {}
                return;
            }
            "r" => {
                let count: u64 = with.parse().unwrap();
                std::io::copy(&mut (&mut input).take(count), &mut std::io::sink()).unwrap();
            }
            "e" => read_job(&mut input),
            "h" => hang(),
            "x" => std::process::exit(with.parse().unwrap()),
            "k" => {
                rustix::process::kill_process(
                    rustix::process::getpid(),
                    rustix::process::Signal::KILL,
                )
                .unwrap();
            }
            "c" => {
                let nothing = std::fs::File::open("/dev/null").unwrap();
                rustix::stdio::dup2_stdout(&nothing).unwrap();
                output = nothing;
            }
            _ => panic!("{line}"),
        }
    }
}
