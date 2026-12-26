//! Links in a message being written.

use my_mail_model::EmailAddress;
use url::Url;

/// The address a link goes to, made from what the user typed or pasted; `None` when it is none a
/// message may carry.
///
/// Links go to the web or to a mail address, as in the messages my-mail shows (ARCHITECTURE §7.1).
/// A web address may be written without its scheme (`example.com/a`) and a mail address without
/// `mailto:`. A user's name and password are left out, as in the messages shown: before the `@` of
/// `https://www.example.com@elsewhere.example` stands whatever its writer wants to be taken for the place.
#[must_use]
pub fn link_target(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let allowed = |url: &Url| {
        matches!(url.scheme(), "http" | "https") && url.has_host()
            || url.scheme() == "mailto" && url.path().contains('@')
    };
    if let Ok(mut url) = Url::parse(typed)
        && allowed(&url)
    {
        if url.scheme() != "mailto" {
            url.set_username("").ok()?;
            url.set_password(None).ok()?;
        }
        return Some(url.into());
    }
    if let Ok(address) = typed.parse::<EmailAddress>() {
        let mut url = Url::parse("mailto:").ok()?;
        // In `"?"@example.com` they belong to the address; in a link they would end it.
        let path = address
            .as_str()
            .replace('%', "%25")
            .replace('?', "%3F")
            .replace('#', "%23");
        url.set_path(&path);
        return Some(url.into());
    }
    // `example.com:8080` reads as an address of the scheme `example.com`.
    let host = typed.split(['/', '?', '#']).next()?;
    let (name, port) = host.split_once(':').unwrap_or((host, "0"));
    if !name.contains('.')
        || name.contains(char::is_whitespace)
        || name.contains('@')
        || port.parse::<u16>().is_err()
    {
        return None;
    }
    Url::parse(&format!("https://{typed}"))
        .ok()
        .filter(allowed)
        .map(Into::into)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    #[test]
    fn addresses_are_completed() {
        for (typed, target) in [
            (" https://example.com ", "https://example.com/"),
            (
                "https://www.example.com:x@example.org/a",
                "https://example.org/a",
            ),
            ("http://intranet/a b", "http://intranet/a%20b"),
            ("example.com/a?b=1&c", "https://example.com/a?b=1&c"),
            ("example.com:8080/x", "https://example.com:8080/x"),
            ("someone@example.com", "mailto:someone@example.com"),
            ("\"?\"@example.com", "mailto:\"%3F\"@example.com"),
            ("a#b%41@example.com", "mailto:a%23b%2541@example.com"),
            (
                "mailto:a@example.com?subject=x",
                "mailto:a@example.com?subject=x",
            ),
            ("bücher.example", "https://xn--bcher-kva.example/"),
        ] {
            assert_eq!(link_target(typed).as_deref(), Some(target), "{typed}");
        }
    }

    #[test]
    fn everything_else_is_no_link() {
        for typed in [
            "",
            "word",
            "two words.",
            "javascript:alert(1)",
            "javascript:1",
            "data:text/html,x",
            "file:///etc/passwd",
            "image://compose/1",
            "#here",
            "/path",
            "mailto:",
            "https://",
            "example.com:port",
        ] {
            assert_eq!(link_target(typed), None, "{typed}");
        }
    }

    proptest! {
        #[test]
        fn a_target_is_its_own_target(typed in "(https?://|mailto:|)[a-z@.:/?#\" é%]{0,20}") {
            if let Some(target) = link_target(&typed) {
                prop_assert_eq!(link_target(&target), Some(target.clone()));
            }
        }
    }
}
