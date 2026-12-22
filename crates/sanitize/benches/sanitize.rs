//! How long sanitising takes: ordinary mail, a large newsletter (about 100 KB) and a long thread
//! (about 1 MB), then every shape of `tests/common/shapes.rs` built to be expensive, at a size and
//! at twice that size. The last column is how many times longer the double takes: about 2 when the
//! cost follows the size, 4 when it grows with its square. The median of the runs is printed. Last
//! comes each shape once at the largest size that is read, which should take less than two seconds.
//!
//!   cargo bench -p my-mail-sanitize --bench sanitize

// A benchmark reports on standard output and prints approximate decimals.
#![allow(clippy::print_stdout, clippy::cast_precision_loss, missing_docs)]

use std::hint::black_box;
use std::time::{Duration, Instant};

use my_mail_sanitize::{Policy, sanitize};

#[path = "../tests/common/shapes.rs"]
mod shapes;

const NEWSLETTER: &str = include_str!("../tests/corpus/mail/newsletter.html");
const GMAIL: &str = include_str!("../tests/corpus/mail/gmail.html");
const OUTLOOK: &str = include_str!("../tests/corpus/mail/outlook.html");

fn median(runs: usize, html: &str) -> Duration {
    let mut times: Vec<Duration> = (0..runs)
        .map(|_| {
            let start = Instant::now();
            black_box(sanitize(black_box(html), &Policy::default()));
            start.elapsed()
        })
        .collect();
    times.sort_unstable();
    times[runs / 2]
}

fn milliseconds(time: Duration) -> f64 {
    time.as_secs_f64() * 1000.0
}

/// The newsletter with its story repeated.
fn large_newsletter(stories: usize) -> String {
    let (head, rest) = NEWSLETTER.split_once("<h1").unwrap_or((NEWSLETTER, ""));
    let (story, tail) = rest
        .split_once("</td></tr>\n<tr><td height")
        .unwrap_or((rest, ""));
    format!(
        "{head}{}</td></tr>\n<tr><td height{tail}",
        format!("<h1{story}").repeat(stories)
    )
}

/// A reply to a reply, `depth` times.
fn thread(depth: usize) -> String {
    let (reply, _) = GMAIL.split_once("<u></u>").unwrap_or((GMAIL, ""));
    format!("{}{OUTLOOK}", reply.repeat(depth))
}

fn main() {
    println!("{:<34} {:>9} {:>10}", "message", "KB", "ms");
    for (name, html) in [
        ("reply from Gmail", GMAIL.to_owned()),
        ("message from Outlook", OUTLOOK.to_owned()),
        ("newsletter", NEWSLETTER.to_owned()),
        ("large newsletter", large_newsletter(110)),
        ("very large newsletter", large_newsletter(1100)),
        ("thread of 100 replies", thread(100)),
        ("thread of 1500 replies", thread(1500)),
    ] {
        let time = milliseconds(median(15, &html));
        println!(
            "{name:<34} {:>9.1} {time:>10.2}",
            html.len() as f64 / 1024.0
        );
    }

    println!(
        "\n{:<34} {:>9} {:>10} {:>7} {:>10}",
        "expensive shape", "KB", "ms", "double", "8 MiB, ms"
    );
    let double = shapes::expensive(600_000);
    let largest = shapes::expensive(Policy::default().limits.max_input_bytes);
    let larger = double.into_iter().zip(largest);
    for ((name, html), ((_, double), (_, largest))) in
        shapes::expensive(300_000).into_iter().zip(larger)
    {
        let time = milliseconds(median(3, &html));
        let ratio = milliseconds(median(3, &double)) / time;
        println!(
            "{name:<34} {:>9.1} {time:>10.2} {ratio:>7.1} {:>10.0}",
            html.len() as f64 / 1024.0,
            milliseconds(median(1, &largest))
        );
    }
}
