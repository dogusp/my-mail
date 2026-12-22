//! What a message says about who sent it, and how far that is believed.
//!
//! "Always for Priya" trusts an address, and an address in a message is only a claim. The provider
//! puts what fails its checks (DMARC) in Junk Email, so what is not there passed them or belongs to
//! a domain that asks for none; the choice is therefore narrow (one address in one account, never a name
//! or a domain) and does not hold in Junk Email, nor where the message itself is at odds: a name that
//! shows another address, or somebody else as the actual sender. The worst a spoofed message can win
//! is that its pictures load: it learns that and when it was read.

use my_mail_model::{EmailAddress, FolderRole, Mailbox};
use my_mail_store::MessageToRead;

/// The address `from`'s name contains, when it is another than the sender's.
pub(super) fn name_claims(from: &Mailbox) -> Option<String> {
    let name = from.name.as_str().replace(['＠', '﹫'], "@");
    name.split(|character: char| {
        character.is_whitespace()
            || matches!(
                character,
                '<' | '>' | '(' | ')' | '[' | ']' | '"' | '\'' | ',' | ';' | ':'
            )
    })
    .filter(|word| word.contains('@'))
    .filter_map(|word| word.trim_matches('.').parse::<EmailAddress>().ok())
    .map(|address| address.as_str().to_owned())
    .find(|address| address.to_ascii_lowercase() != from.address.key())
}

/// Whether the user can trust the message's sender by address from now on.
pub(super) fn can_be_trusted(read: &MessageToRead) -> bool {
    let Some(from) = &read.message.from else {
        return false;
    };
    let sent_by_another = read
        .message
        .sender
        .as_ref()
        .is_some_and(|sender| sender.address.key() != from.address.key());
    read.role != FolderRole::JunkEmail
        && !sent_by_another
        && from.address.parsed().is_some()
        && name_claims(from).is_none()
}

#[cfg(test)]
mod tests {
    use my_mail_model::{ClaimedAddress, DisplayName};

    use super::*;

    fn claims(name: &str) -> Option<String> {
        name_claims(&Mailbox {
            name: DisplayName::new(name),
            address: ClaimedAddress::new("Priya@example.com"),
        })
    }

    #[test]
    fn a_name_that_shows_another_address_is_noticed() {
        for plain in [
            "",
            "Priya Raman",
            "priya@EXAMPLE.com",
            "Priya <priya@example.com>",
            "Priya @ work",
            "@priya",
        ] {
            assert_eq!(claims(plain), None, "{plain}");
        }
        for (name, address) in [
            ("boss@example.org", "boss@example.org"),
            ("The boss (boss@example.org)", "boss@example.org"),
            ("priya@example.com 'boss@example.org'.", "boss@example.org"),
            ("boss＠example.org", "boss@example.org"),
            ("mail:boss@example.org", "boss@example.org"),
        ] {
            assert_eq!(claims(name).as_deref(), Some(address), "{name}");
        }
    }
}
