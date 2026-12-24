//! Whether a mail is from the address in its `From`: what an invitation, a change or an answer has to prove before it changes a
//! calendar by itself.
//!
//! `From` is only a claim. Two things prove it: a signature by the key of that address, and the word of the account's own
//! mail server, which checked where the mail came from (DMARC). The server says it in a field of the mail
//! (`Authentication-Results`, RFC 8601), and **anybody can write such a field**. So it counts only from servers in [`TRUSTED`].
//!
//! **What isn't known is not a "no".** At most mail servers the answer is [`SenderCheck::Unknown`], and the user decides.

use my_mail_mime::{AuthenticationResult, MessageView};
use my_mail_model::Mailbox;

/// Whether a mail is from who it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SenderCheck {
    /// It is. What it says may be done by itself, as far as the sender may say it.
    Checked,
    /// Nobody can say. Nothing happens without the user.
    Unknown,
    /// Something speaks against it. It changes no calendar.
    Failed,
}

/// What the signature of a mail says about the address in its `From`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SenderSignature {
    /// It fits, it is over what is asked about, its key belongs to the address in `From`, and it was made for this reader.
    Theirs,
    /// There is none, or nobody can say what it is worth.
    None,
    /// There is none, and earlier mails of this sender had one (RFC 6047 3).
    Missing,
    /// It does not fit, or it is somebody else's, or it was made for somebody else.
    Wrong,
}

/// A mail server whose word about a sender is believed, for accounts whose mail comes from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrustedServer {
    /// The incoming server of the account, in small letters: this name or one that ends in it, after a dot.
    pub incoming: &'static str,
    /// What the server calls itself in `Authentication-Results`, in small letters.
    pub name: &'static str,
}

/// **Empty at first**, as RFC 8601 7.1 says it should be. A server is added only after a live test in which a mail with a forged
/// field in its name arrived without that field, with the day of the test beside it. Neither the name of a host nor the
/// place of the field in the mail proves it.
pub const TRUSTED: &[TrustedServer] = &[];

/// Whether `message` is from who it says, for an account whose incoming server is `incoming`.
///
/// `shows_another`: the name beside the address contains another address.
#[must_use]
pub fn sender_check(
    message: &MessageView<'_>,
    incoming: &str,
    signature: SenderSignature,
    shows_another: bool,
) -> SenderCheck {
    check(message, incoming, signature, shows_another, TRUSTED)
}

fn check(
    message: &MessageView<'_>,
    incoming: &str,
    signature: SenderSignature,
    shows_another: bool,
    trusted: &[TrustedServer],
) -> SenderCheck {
    let Some(from) = message.from().filter(|_| !message.has_several_from()) else {
        return SenderCheck::Failed;
    };
    if shows_another || from.address.parsed().is_none() {
        return SenderCheck::Failed;
    }
    match signature {
        SenderSignature::Theirs => SenderCheck::Checked,
        SenderSignature::Missing | SenderSignature::Wrong => SenderCheck::Failed,
        SenderSignature::None => by_server(message, incoming, &from, trusted),
    }
}

/// What the account's own server found out.
fn by_server(
    message: &MessageView<'_>,
    incoming: &str,
    from: &Mailbox,
    trusted: &[TrustedServer],
) -> SenderCheck {
    let names: Vec<_> = trusted
        .iter()
        .filter(|server| is_at(incoming, server.incoming))
        .map(|server| server.name)
        .collect();
    if names.is_empty() {
        return SenderCheck::Unknown;
    }
    let said: Vec<_> = message
        .authentication_results()
        .filter(|said| names.contains(&said.server()))
        .collect();
    let results: Vec<_> = said.iter().flat_map(|said| said.of("dmarc")).collect();
    // One "no" is enough: a "yes" beside it can be a forged one that was not taken out.
    if results.iter().any(|dmarc| dmarc.result() == "fail") {
        return SenderCheck::Failed;
    }
    let is_pass = |dmarc: &&AuthenticationResult| {
        let domain = from.address.as_str().rsplit_once('@').map(|(_, at)| at);
        let checked = dmarc.property("header.from");
        dmarc.result() == "pass"
            && domain
                .zip(checked)
                .is_some_and(|(domain, checked)| domain.eq_ignore_ascii_case(checked))
    };
    if !results.is_empty() && results.iter().all(is_pass) {
        SenderCheck::Checked
    } else {
        SenderCheck::Unknown
    }
}

/// Whether `host` is `server` or a name below it.
fn is_at(host: &str, server: &str) -> bool {
    let host = host.to_ascii_lowercase();
    host.strip_suffix(server)
        .is_some_and(|before| before.is_empty() || before.ends_with('.'))
}

#[cfg(test)]
mod tests {
    use my_mail_mime::Mime;
    use proptest::prelude::*;

    use super::*;

    const OURS: &[TrustedServer] = &[TrustedServer {
        incoming: "example.net",
        name: "mx.example.net",
    }];
    const PASS: &str = "mx.example.net; dmarc=pass header.from=example.com";
    const FAIL: &str = "mx.example.net; dmarc=fail header.from=example.com";

    fn mail(from: &str, fields: &[&str]) -> Mime {
        let mut text = String::new();
        for said in fields {
            text += "Authentication-Results: ";
            text += said;
            text += "\r\n";
        }
        Mime::read(format!("{text}{from}Subject: x\r\n\r\ntext\r\n").into_bytes()).unwrap()
    }

    /// What our own server's word is worth for a mail with these fields.
    fn said(fields: &[&str]) -> SenderCheck {
        let mail = mail("From: Ann <ann@example.com>\r\n", fields);
        let none = SenderSignature::None;
        check(&mail.message(), "imap.example.net", none, false, OURS)
    }

    #[test]
    fn only_our_own_servers_yes_about_this_domain_is_one() {
        use SenderCheck::{Checked, Failed, Unknown};
        for (fields, expected) in [
            (&[][..], Unknown),
            (&[PASS], Checked),
            (
                &["MX.Example.Net; dmarc=PASS (x) header.from=EXAMPLE.com"],
                Checked,
            ),
            (&[FAIL], Failed),
            // Somebody else says so, and somebody who almost has our server's name.
            (
                &["mx.example.com; dmarc=pass header.from=example.com"],
                Unknown,
            ),
            (
                &["mx.example.net.example.com; dmarc=pass header.from=example.com"],
                Unknown,
            ),
            (
                &["mx.example.com; dmarc=fail header.from=example.com"],
                Unknown,
            ),
            // It is about another domain, or doesn't say about which.
            (
                &["mx.example.net; dmarc=pass header.from=example.org"],
                Unknown,
            ),
            (
                &["mx.example.net; dmarc=pass header.from=a.example.com"],
                Unknown,
            ),
            (&["mx.example.net; dmarc=pass"], Unknown),
            (
                &["mx.example.net; dmarc=pass header.from=example.com header.from=example.org"],
                Unknown,
            ),
            // Other words, and other methods, which say nothing about `From`.
            (
                &["mx.example.net; dmarc=none header.from=example.com"],
                Unknown,
            ),
            (
                &["mx.example.net; dmarc=bestguesspass header.from=example.com"],
                Unknown,
            ),
            (
                &[
                    "mx.example.net; dkim=pass header.d=example.com; spf=pass smtp.mailfrom=example.com",
                ],
                Unknown,
            ),
            (
                &["mx.example.net; spf=fail smtp.mailfrom=example.com"],
                Unknown,
            ),
            (
                &["mx.example.net; dmarc=pass header.from=example.com ("],
                Unknown,
            ),
        ] {
            assert_eq!(said(fields), expected, "{fields:?}");
        }
    }

    #[test]
    fn a_no_counts_more_than_any_yes() {
        for fields in [
            [PASS, FAIL],
            [FAIL, PASS],
            [PASS, "mx.example.net; dmarc=fail"],
        ] {
            assert_eq!(said(&fields), SenderCheck::Failed);
        }
        assert_eq!(said(&[PASS, PASS]), SenderCheck::Checked);
        let other = "mx.example.net; dmarc=pass header.from=example.org";
        assert_eq!(said(&[PASS, other]), SenderCheck::Unknown);
        let both = "mx.example.net; dmarc=pass header.from=example.com; dmarc=fail header.from=example.com";
        assert_eq!(said(&[both]), SenderCheck::Failed);
        // Somebody else's no is nobody's.
        assert_eq!(said(&[PASS, "x.example; dmarc=fail"]), SenderCheck::Checked);
    }

    #[test]
    fn a_name_is_trusted_only_for_accounts_at_its_server() {
        let mail = mail("From: ann@example.com\r\n", &[PASS]);
        let at = |incoming: &str| {
            let none = SenderSignature::None;
            check(&mail.message(), incoming, none, false, OURS)
        };
        for ours in ["example.net", "imap.example.net", "IMAP.Example.NET"] {
            assert_eq!(at(ours), SenderCheck::Checked, "{ours}");
        }
        for other in [
            "badexample.net",
            "example.net.example.org",
            "example.org",
            "",
        ] {
            assert_eq!(at(other), SenderCheck::Unknown, "{other}");
        }
    }

    #[test]
    fn a_signature_goes_before_the_server() {
        for (signature, with_yes, with_no) in [
            (
                SenderSignature::Theirs,
                SenderCheck::Checked,
                SenderCheck::Checked,
            ),
            (
                SenderSignature::Missing,
                SenderCheck::Failed,
                SenderCheck::Failed,
            ),
            (
                SenderSignature::Wrong,
                SenderCheck::Failed,
                SenderCheck::Failed,
            ),
            (
                SenderSignature::None,
                SenderCheck::Checked,
                SenderCheck::Failed,
            ),
        ] {
            for (field, expected) in [(PASS, with_yes), (FAIL, with_no)] {
                let mail = mail("From: ann@example.com\r\n", &[field]);
                let found = check(&mail.message(), "example.net", signature, false, OURS);
                assert_eq!(found, expected, "{signature:?}");
            }
        }
    }

    #[test]
    fn a_sender_that_is_not_one_address_fails_whatever_else_is_there() {
        for from in [
            "",
            "From: \r\n",
            "From: Ann\r\n",
            "From: ann@example.com, bob@example.com\r\n",
            "From: ann@example.com\r\nFrom: bob@example.com\r\n",
        ] {
            let mail = mail(from, &[PASS]);
            for signature in [SenderSignature::Theirs, SenderSignature::None] {
                let found = check(&mail.message(), "example.net", signature, false, OURS);
                assert_eq!(found, SenderCheck::Failed, "{from:?}");
            }
        }
        let mail = mail("From: \"boss@example.org\" <ann@example.com>\r\n", &[PASS]);
        let found = check(
            &mail.message(),
            "example.net",
            SenderSignature::Theirs,
            true,
            OURS,
        );
        assert_eq!(found, SenderCheck::Failed);
    }

    proptest! {
        /// Until a server was tested, no field makes any mail a checked one, whatever it says and wherever it stands.
        #[test]
        fn nobody_is_believed_yet(
            server in "[a-z.]{1,20}",
            fields in proptest::collection::vec("[ -~]{0,60}", 0..4),
        ) {
            let pass = format!("{server}; dmarc=pass header.from=example.com");
            let mut fields: Vec<&str> = fields.iter().map(String::as_str).collect();
            fields.push(&pass);
            let mail = mail("From: ann@example.com\r\n", &fields);
            let found = sender_check(&mail.message(), &server, SenderSignature::None, false);
            prop_assert_eq!(found, SenderCheck::Unknown);
        }
    }
}
