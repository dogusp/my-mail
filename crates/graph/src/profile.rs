//! The user's own addresses, from their profile: what `GET /me` returns with
//! [`PROFILE_SELECT`].
//!
//! The user resource (<https://learn.microsoft.com/graph/api/resources/user>, read 2026-12-22):
//! `mail` is "the SMTP address for the user"; `proxyAddresses` holds the mailbox's addresses as
//! `SMTP:` (the main one) and `smtp:` (the others) entries, next to entries of other protocols
//! (`X500:`, `SIP:`), which are not mail addresses.

use std::collections::HashSet;

use my_mail_model::address_key;
use serde_json::Value;

use crate::text;

/// The properties asked for (`$select`).
pub(crate) const PROFILE_SELECT: &str = "mail,proxyAddresses";

/// The longest address kept, in bytes (RFC 5321 allows 254).
const MAX_ADDRESS_BYTES: usize = 512;
/// The most entries read: Exchange Online allows a few hundred addresses on one mailbox.
const MAX_ADDRESSES: usize = 1_000;

/// The mail addresses in a user resource, the main one first, each once however it is written.
pub(crate) fn parse_addresses(user: &Value) -> Result<Vec<String>, &'static str> {
    let user = user.as_object().ok_or("the answer is not a user")?;
    let mail = user.get("mail").and_then(Value::as_str);
    let proxies = user
        .get("proxyAddresses")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .take(MAX_ADDRESSES)
        .filter_map(Value::as_str)
        .filter_map(smtp);
    let mut addresses: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    for address in mail.into_iter().chain(proxies) {
        if let Some(address) = text::address(address, MAX_ADDRESS_BYTES)
            && seen.insert(address_key(address))
        {
            addresses.push(address.to_owned());
        }
    }
    Ok(addresses)
}

/// The address of an `SMTP:` entry; `None` for an entry of another protocol.
fn smtp(entry: &str) -> Option<&str> {
    let (protocol, address) = entry.split_once(':')?;
    protocol
        .trim()
        .eq_ignore_ascii_case("smtp")
        .then_some(address)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;
    use serde_json::json;

    use super::*;

    #[test]
    fn the_main_address_comes_first_and_each_once() {
        let user = json!({
            "mail": "Person@example.com",
            "proxyAddresses": [
                "smtp:alias@example.com",
                "SMTP: person@example.com",
                "X500:/o=Example/cn=person",
                "SIP:person@example.com",
                "smtp:Alias@Example.com",
                "smtp:other@example.org",
                "smtp:other@m\u{fc}nchen.example",
                "smtp:Other@xn--mnchen-3ya.example",
                "no protocol",
                7
            ]
        });
        assert_eq!(
            parse_addresses(&user).unwrap(),
            [
                "Person@example.com",
                "alias@example.com",
                "other@example.org",
                "other@m\u{fc}nchen.example"
            ]
        );
    }

    #[test]
    fn a_personal_account_may_have_only_mail_or_nothing() {
        let addresses = |user| parse_addresses(&user).unwrap();
        assert_eq!(
            addresses(json!({"mail": "person@example.com"})),
            ["person@example.com"]
        );
        assert_eq!(
            addresses(json!({"mail": null, "proxyAddresses": null})),
            [""; 0]
        );
        assert_eq!(
            addresses(json!({"mail": 4, "proxyAddresses": "x"})),
            [""; 0]
        );
        assert_eq!(addresses(json!({})), [""; 0]);
        assert!(parse_addresses(&json!([])).is_err());
    }

    #[test]
    fn unusable_addresses_are_dropped() {
        let user = json!({
            "mail": "a\u{202E}b@example.com",
            "proxyAddresses": ["smtp:", "smtp:a\nb@example.com", format!("smtp:{}", "x".repeat(600))]
        });
        assert_eq!(parse_addresses(&user).unwrap(), [""; 0]);
    }

    proptest! {
        #[test]
        fn any_entries_give_clean_addresses(
            mail in proptest::option::of("\\PC{0,40}"),
            entries in proptest::collection::vec("(smtp:|SMTP:|sip:|)\\PC{0,40}", 0..8),
        ) {
            let user = json!({"mail": mail, "proxyAddresses": entries});
            for address in parse_addresses(&user).unwrap() {
                prop_assert!(!address.is_empty() && address.len() <= MAX_ADDRESS_BYTES);
                prop_assert_eq!(address.trim(), address.as_str());
            }
        }
    }
}
