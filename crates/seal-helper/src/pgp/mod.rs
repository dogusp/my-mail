//! OpenPGP, with Sequoia. What it gets was read and written anew by `my_mail_seal::pgp`.

mod check;
mod keys;
mod open;
mod own;
mod seal;

pub(crate) use check::check;
pub(crate) use keys::{counts, look_at, look_at_own};
pub(crate) use open::{open, unlock};
pub(crate) use own::{change, make, take};
pub(crate) use seal::{seal, sign};

use my_mail_seal::pgp::Cipher;
use sequoia_openpgp::policy::StandardPolicy;
use sequoia_openpgp::types::{HashAlgorithm, SymmetricAlgorithm};

/// Has the library load what it needs from the disk: its settings, and the module with the old ciphers.
pub(crate) fn prepare() {
    let _ = SymmetricAlgorithm::AES256.is_supported();
    let _ = SymmetricAlgorithm::from(Cipher::Cast5.number()).is_supported();
    let _ = HashAlgorithm::SHA512.is_supported();
}

/// Whether there are random numbers.
pub(crate) fn has_random_numbers() -> bool {
    sequoia_openpgp::crypto::random(&mut [0]).is_ok()
}

/// What is accepted from others. Sequoia's own rules, with the date after which each weak thing no longer counts, but for
/// one: a message with an old cipher can still be opened, as my-mail says that it is old.
fn policy() -> StandardPolicy<'static> {
    let mut policy = StandardPolicy::new();
    for number in 0..=u8::MAX {
        if Cipher::numbered(number).is_some() {
            policy.accept_symmetric_algo(number.into());
        }
    }
    policy
}
