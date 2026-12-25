//! Our own keys with a credential store in memory and a made-up helper, both of which fail when a test wants. A made-up key says in
//! plain text what it is and which passphrase "opens" it, so a test can tell whether what is left still opens. What the real helper
//! does is in [`real`], which needs the feature `real-helper`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod bench;
mod bringing;
mod choosing;
mod hub;
mod known;
#[cfg(feature = "real-helper")]
mod opening;
mod own;
mod people;
#[cfg(feature = "real-helper")]
mod protecting;
#[cfg(feature = "real-helper")]
mod real;
mod smith;
mod words;

/// A made-up key and its form.
pub(super) fn made_up(no: u8) -> (my_mail_store::KeyRef, my_mail_store::KeyForm) {
    let made = bench::Made::pgp(no);
    (made.key(), made.form(bench::WORDS))
}
