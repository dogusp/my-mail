//! The readers of a stranger's bytes, for the fuzz targets (`fuzz/`).

use my_mail_net::Host;

use crate::address::Address;
use crate::net::is_acceptable;
use crate::{autoconfig, look, lookup};

/// Any bytes as a settings file. Whatever is taken from it is a host a stranger may name, with
/// encryption, and a user name that can be sent.
///
/// # Panics
///
/// When a rule is broken.
#[allow(clippy::panic, reason = "a broken rule has to stop the fuzzer")]
pub fn settings_file(bytes: &[u8]) {
    let Some(ann) = Address::new("ann@example.org").ok() else {
        panic!("a fixed address");
    };
    let Ok(file) = autoconfig::read(bytes) else {
        return;
    };
    assert!(bytes.len() <= autoconfig::MAX_FILE);
    for server in file.incoming.iter().chain(&file.outgoing) {
        assert!(server.way.port != 0 && !server.host.is_empty());
    }
    for server in lookup::servers_of(bytes, &ann) {
        assert!(is_acceptable(&server.host));
        assert!(Host::new(server.host.as_str()).is_ok_and(|host| host == server.host));
        assert!(server.user.is_none_or(|user| !user.is_empty()
            && !user.contains('%')
            && !user.chars().any(char::is_control)));
    }
}

/// Any bytes as a certificate whose signer is read.
///
/// # Panics
///
/// When the name is longer than what is shown.
pub fn certificate(bytes: &[u8]) {
    if let Some(name) = look::signer(bytes) {
        assert!(!name.is_empty() && name.chars().count() <= 300);
    }
}
