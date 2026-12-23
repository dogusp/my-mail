//! What the test and its helper say to each other.
#![allow(unreachable_pub)]

use my_mail_cms_envelope::{ContentHeader, KeyHeader};
use my_mail_confine::Secret;
use serde::{Deserialize, Serialize};

/// Two kinds of work, for two processes. None has a private key and content.
#[derive(Debug, Serialize, Deserialize)]
pub enum Do {
    Unlock {
        key: Secret,
        passphrase: Secret,
        header: KeyHeader,
    },
    /// The encrypted content comes after it.
    Open {
        ticket: Secret,
        header: ContentHeader,
    },
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Say {
    Ticket {
        ticket: Secret,
        /// Whether OpenSSL's memory for keys is kept out of the swap space, and whether this is allowed at all.
        locked: (bool, bool),
    },
    /// The text goes before it.
    Opened,
    Failed,
}
