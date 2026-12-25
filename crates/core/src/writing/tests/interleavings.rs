//! Whatever the user, another device, the network and my-mail's end do to a mail, in whatever order and at
//! whatever moment: what was typed is sent or kept, nothing goes twice, nothing of another device is lost or
//! sent unseen, and Sent Items says what was sent. What goes out is exactly what the user last saw and agreed to:
//! the recipients, the text, the files and the account.
//!
//! Mails are written one after the other or two at a time, new ones and answers, with a word of its own for each
//! time something is typed, addressed or attached, here or elsewhere. The editor is played by [`Desk`], which
//! gives its text when it is asked, as the interface does.
//!
//! The stories ([`super::stories`]) and the promises ([`Desk::verify`]) are the same for every provider; what is
//! particular to one is its [`World`].
//!
//! What matters happens around Send and around single requests, where chance alone hardly ever strikes. So a run
//! begins with a mail the server has, and is made of [`scene`]s: a few steps that belong together. How good the
//! net is was measured by putting defects back (ARCHITECTURE §9.12).
//!
//! A disk that refuses what is written is here only where an order to send changes, and for a first mail that is
//! kept with Microsoft alone. Not here, but in tests of their own: every other write that is refused, an account
//! that is removed for good, texts too long to be kept whole, an editor that never answers, and the sizes that
//! take an upload in ranges.

use proptest::prelude::*;
use proptest::test_runner::Config;

use super::desk::Desk;
use super::google::Google;
use super::office::Office;
use super::stories::{Step, cases, cases_here, story, story_here};
use super::support::Graph;
use super::world::World;

async fn run<W: World>(steps: Vec<Step>) {
    let mut desk = Desk::<W>::new().await;
    for step in steps {
        desk.step(step).await;
    }
    desk.rest().await;
    desk.verify().await;
    desk.leave().await;
}

async fn run_here(steps: Vec<Step>) {
    let mut desk = Desk::<Office<false>>::new().await;
    desk.step(Step::Offline).await;
    for step in steps {
        desk.step(step).await;
    }
    desk.rest_here().await;
    desk.verify_here().await;
    desk.leave().await;
}

/// As many as the machine that waits for it can bear; `PROPTEST_CASES` asks for more.
fn config() -> Config {
    let asked = std::env::var_os("PROPTEST_CASES").is_some();
    let default = Config::default();
    Config {
        cases: if asked { default.cases } else { 64 },
        max_shrink_iters: 200,
        // A seed says nothing any more once a step is added: what failed is written down below, as steps.
        failure_persistence: None,
        ..default
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_went_wrong_once_does_not_again() {
    for steps in cases() {
        run::<Graph>(steps).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_mail_servers_what_went_wrong_once_does_not_again() {
    for steps in cases() {
        run::<Office<false>>(steps).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn between_microsoft_and_a_mail_server_what_went_wrong_once_does_not_again() {
    for steps in cases() {
        run::<Office<true>>(steps).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn at_gmail_what_went_wrong_once_does_not_again() {
    for steps in cases() {
        run::<Google>(steps).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_connection_what_went_wrong_once_does_not_again() {
    for steps in cases_here() {
        run_here(steps).await;
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn nothing_is_lost_or_sent_twice_whatever_happens(
        steps in story(),
    ) {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
            .block_on(run::<Graph>(steps));
    }

    /// Nothing leaves without a connection, and everything is made for it: what is sealed is what the user agreed to.
    #[test]
    fn without_a_connection_what_is_agreed_to_is_sealed(steps in story_here()) {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
            .block_on(run_here(steps));
    }

    #[test]
    fn at_mail_servers_nothing_is_lost_or_sent_twice(steps in story()) {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
            .block_on(run::<Office<false>>(steps));
    }

    #[test]
    fn at_gmail_nothing_is_lost_or_sent_twice(steps in story()) {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
            .block_on(run::<Google>(steps));
    }

    #[test]
    fn between_microsoft_and_a_mail_server_nothing_is_lost_or_sent_twice(steps in story()) {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap()
            .block_on(run::<Office<true>>(steps));
    }
}
