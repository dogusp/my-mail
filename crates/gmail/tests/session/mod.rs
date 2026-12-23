//! An account and a store for the tests of a session.

#![allow(dead_code, reason = "each test file uses a part of it")]

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use my_mail_auth::RefreshToken;
use my_mail_gmail::sign_in::{GoogleAccount, GoogleTokenStore};

/// The fake's account.
pub(crate) fn account() -> GoogleAccount {
    GoogleAccount {
        subject: "100000000000000000001".to_owned(),
        address: "ada@example.com".parse().ok(),
        name: None,
        domain: None,
    }
}

/// Keeps refresh tokens in memory, unless it is locked.
#[derive(Default)]
pub(crate) struct Memory {
    pub(crate) saved: Mutex<Vec<String>>,
    pub(crate) locked: AtomicBool,
}

impl GoogleTokenStore for Memory {
    type Error = std::io::Error;

    fn save_quietly(
        &self,
        _: &GoogleAccount,
        token: &RefreshToken,
    ) -> impl Future<Output = Result<(), Self::Error>> + Send {
        std::future::ready(if self.locked.load(Ordering::SeqCst) {
            Err(std::io::Error::other("the keyring is locked"))
        } else {
            self.saved
                .lock()
                .unwrap()
                .push(token.expose_secret().to_owned());
            Ok(())
        })
    }
}
