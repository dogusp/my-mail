//! The tests' guard: no test reaches a real server.
//!
//! Built only with the `test-endpoints` feature, which every crate that can make a request turns on
//! for its tests (checked by `crates/core/tests/guard.rs`) and no shipped build has. Every request
//! of my-mail's own clients passes [`local_only`] right before it is sent, and so do those of the
//! tests' helpers; every connection that is no request passes [`local_address`], and every name [`local_name`] before the
//! system is asked for it. A test that forgot to set up its fake server so fails, instead of asking
//! Microsoft with a made-up token and taking the refusal for an answer.

use std::io::{self, Write as _};
use std::net::IpAddr;

use url::{Host, Url};

/// Set to 1, the live tests run (`docs/DEVELOPMENT.md`) and real servers may be reached.
const LIVE: &str = "MY_MAIL_LIVE";

/// Ends the process when `url` leads to another computer, unless this is a live run.
///
/// It ends the process, with an error status, because nothing less is sure to fail the test: an
/// error would be handled as "offline", and a panic in a background task is contained.
pub fn local_only(url: &Url) {
    if !is_local(url) {
        outside(url.host_str().unwrap_or("a server without a name"));
    }
}

/// Ends the process when `address` is another computer's, unless this is a live run. For every connection that is made
/// without a URL.
pub fn local_address(address: IpAddr) {
    if !address.to_canonical().is_loopback() {
        outside(&address.to_string());
    }
}

/// Ends the process when the system would be asked for the addresses of a name that is not `localhost`, unless this is a
/// live run: also the question alone leaves this computer.
///
/// # Errors
///
/// [`io::ErrorKind::NotFound`] for a name under `.invalid`, which no server can have (RFC 6761): nobody is asked for it.
pub fn local_name(name: &str) -> io::Result<()> {
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name.ends_with(".invalid") {
        return Err(io::ErrorKind::NotFound.into());
    }
    match name.parse() {
        Ok(address) => local_address(address),
        Err(_) if name == "localhost" => {}
        Err(_) => outside(&name),
    }
    Ok(())
}

/// Ends the process when the system's own name servers would be asked, unless this is a live run.
pub fn no_system_dns() {
    outside("the system's name servers");
}

/// Ends the process, unless this is a live run.
fn outside(whom: &str) {
    if std::env::var_os(LIVE).is_some_and(|value| value == "1") {
        return;
    }
    // Not `eprintln!`: the test harness keeps that to itself, and this process never reports it.
    let _ = writeln!(
        std::io::stderr(),
        "a test build asked {whom} for something: tests only reach servers on this computer, unless \
         {LIVE}=1 (docs/DEVELOPMENT.md)"
    );
    std::process::exit(101);
}

fn is_local(url: &Url) -> bool {
    match url.host() {
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        // No server can have a name under `.invalid` (RFC 6761): the tests of a name that does not
        // resolve ask for one.
        Some(Host::Domain(name)) => name == "localhost" || name.ends_with(".invalid"),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_stay_here_pass() {
        for name in ["localhost", "LocalHost.", "127.0.0.1", "::1"] {
            local_name(name).unwrap();
        }
        let error = local_name("mail.example.invalid").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        local_address("::ffff:127.0.0.1".parse().unwrap());
    }

    #[test]
    fn only_this_computer_is_local() {
        for (url, local) in [
            ("http://127.0.0.1:8080/v1.0", true),
            ("http://127.9.9.9/", true),
            ("http://[::1]:80/", true),
            ("http://LocalHost:80/", true),
            ("https://graph.microsoft.com/v1.0/me", false),
            ("https://localhost.example.com/", false),
            ("https://nobody.invalid/", true),
            ("https://invalid.example.com/", false),
            ("https://192.0.2.1/", false),
            ("https://[2001:db8::1]/", false),
            ("data:text/plain,hello", false),
        ] {
            assert_eq!(is_local(&url.parse().unwrap()), local, "{url}");
        }
    }
}
