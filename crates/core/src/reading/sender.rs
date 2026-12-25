//! What a message says about who sent it, and how far that is believed.
//!
//! "Always for Priya" trusts an address, and an address in a message is only a claim. The provider
//! puts what fails its checks (DMARC) in Junk Email, so what is not there passed them or belongs to
//! a domain that asks for none; the choice is therefore narrow (one address in one account, never a name
//! or a domain) and does not hold in Junk Email, nor where the message itself is at odds: a name that
//! shows another address, or somebody else as the actual sender. The worst a spoofed message can win
//! is that its pictures load: it learns that and when it was read.

use my_mail_model::{EmailAddress, FolderRole, Mailbox, address_key};
use my_mail_store::MessageToRead;

use super::from_file::is_from_file;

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
    .find(|address| address_key(address) != from.address.key())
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
    // Nobody checked where a file comes from.
    !is_from_file(read.message.id)
        && read.role != FolderRole::JunkEmail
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

    #[test]
    fn a_domain_written_as_it_is_sent_is_no_other_address() {
        let claims = |name: &str, address: &str| {
            name_claims(&Mailbox {
                name: DisplayName::new(name),
                address: ClaimedAddress::new(address),
            })
        };
        let (read, sent) = ("priya@m\u{fc}nchen.example", "priya@xn--mnchen-3ya.example");
        assert_eq!(claims(read, sent), None);
        assert_eq!(claims(sent, read), None);
        let looks = "priya@munchen.example";
        assert_eq!(claims(looks, sent).as_deref(), Some(looks));
        assert_eq!(claims(read, looks).as_deref(), Some(read));
    }
}
