//! What a server can do.
//!
//! The set is computed, not compared by name: `IMAP4rev2` includes much that older servers
//! announce one by one, and `QRESYNC` includes `CONDSTORE`.

use std::collections::BTreeSet;

/// The most capabilities read; Cyrus announces about seventy.
const MAX_CAPABILITIES: usize = 200;
/// The longest capability read.
const MAX_LEN: usize = 128;

/// Something a server may or may not be able to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Feature {
    /// `ENABLE`: extensions are switched on by name.
    Enable,
    /// Every change carries a number, so changes since then can be asked for.
    CondStore,
    /// Changes and removals come with opening the folder.
    QResync,
    /// New UIDs are reported, and single messages can be deleted for good.
    UidPlus,
    /// Moving in one command.
    Move,
    /// The server says by itself what changes in the open folder.
    Idle,
    /// The server says by itself what changes in every folder.
    Notify,
    /// Folders are listed with what else is asked for.
    ListExtended,
    /// Folders are listed together with their counts.
    ListStatus,
    /// Folders say what they are for.
    SpecialUse,
    /// A folder can be made for a purpose.
    CreateSpecialUse,
    /// Search results come as ranges.
    ESearch,
    /// Search results come in portions.
    Partial,
    /// The server tells its folders' prefix.
    Namespace,
    /// A folder is closed without deleting anything.
    Unselect,
    /// The first words of a sign-in go with the command.
    SaslIr,
    /// Small literals are sent without waiting.
    LiteralMinus,
    /// Folders, messages and conversations have lasting ids.
    ObjectId,
    /// A message is replaced in one step.
    Replace,
    /// The server makes the preview.
    Preview,
    /// Names and headers may be UTF-8.
    Utf8,
    /// The size of a folder is known.
    StatusSize,
    /// Gmail's ids and labels.
    Gmail,
}

/// What a server announced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Capabilities {
    names: BTreeSet<String>,
}

impl Capabilities {
    /// Reads the words of a `CAPABILITY` answer. What is too long or too many is left out.
    #[must_use]
    pub fn new<'a>(words: impl IntoIterator<Item = &'a [u8]>) -> Self {
        let names = words
            .into_iter()
            .filter(|word| !word.is_empty() && word.len() <= MAX_LEN)
            .filter(|word| word.iter().all(u8::is_ascii_graphic))
            .take(MAX_CAPABILITIES)
            .map(|word| String::from_utf8_lossy(word).to_ascii_uppercase())
            .collect();
        Self { names }
    }

    fn has(&self, name: &str) -> bool {
        self.names.contains(name)
    }

    /// The names as announced, in capitals and in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.names.iter().map(String::as_str)
    }

    /// Whether this is an IMAP server my-mail can talk to.
    #[must_use]
    pub fn is_imap(&self) -> bool {
        self.has("IMAP4REV1") || self.has("IMAP4REV2")
    }

    /// Whether the server speaks `IMAP4rev2` only, where names are always UTF-8.
    #[must_use]
    pub fn is_rev2_only(&self) -> bool {
        self.has("IMAP4REV2") && !self.has("IMAP4REV1")
    }

    /// Whether the server can do `feature`.
    #[must_use]
    pub fn can(&self, feature: Feature) -> bool {
        let rev2 = self.has("IMAP4REV2");
        match feature {
            Feature::Enable => rev2 || self.has("ENABLE") || self.has("QRESYNC"),
            Feature::CondStore => self.has("CONDSTORE") || self.has("QRESYNC"),
            Feature::QResync => self.has("QRESYNC"),
            Feature::UidPlus => rev2 || self.has("UIDPLUS"),
            Feature::Move => rev2 || self.has("MOVE"),
            Feature::Idle => rev2 || self.has("IDLE"),
            Feature::Notify => self.has("NOTIFY"),
            Feature::ListExtended => rev2 || self.has("LIST-EXTENDED"),
            Feature::ListStatus => rev2 || self.has("LIST-STATUS"),
            Feature::SpecialUse => rev2 || self.has("SPECIAL-USE"),
            Feature::CreateSpecialUse => self.has("CREATE-SPECIAL-USE"),
            Feature::ESearch => rev2 || self.has("ESEARCH"),
            Feature::Partial => self.has("PARTIAL"),
            Feature::Namespace => rev2 || self.has("NAMESPACE"),
            Feature::Unselect => rev2 || self.has("UNSELECT"),
            Feature::SaslIr => rev2 || self.has("SASL-IR"),
            Feature::LiteralMinus => rev2 || self.has("LITERAL-") || self.has("LITERAL+"),
            Feature::ObjectId => self.has("OBJECTID"),
            Feature::Replace => self.has("REPLACE"),
            Feature::Preview => self.has("PREVIEW"),
            Feature::Utf8 => self.has("UTF8=ACCEPT") || self.has("UTF8=ONLY"),
            Feature::StatusSize => rev2 || self.has("STATUS=SIZE"),
            Feature::Gmail => self.has("X-GM-EXT-1"),
        }
    }

    /// Whether the server offers `STARTTLS`.
    #[must_use]
    pub fn offers_starttls(&self) -> bool {
        self.has("STARTTLS")
    }

    /// Whether the plain `LOGIN` command is switched off.
    #[must_use]
    pub fn login_disabled(&self) -> bool {
        self.has("LOGINDISABLED")
    }

    /// The sign-in mechanisms.
    pub fn mechanisms(&self) -> impl Iterator<Item = &str> {
        self.names().filter_map(|name| name.strip_prefix("AUTH="))
    }

    /// The largest mail the server takes (`APPENDLIMIT`), when it says one for all folders.
    #[must_use]
    pub fn append_limit(&self) -> Option<u64> {
        self.value("APPENDLIMIT=")
    }

    /// The most messages one command may name (`MESSAGELIMIT`).
    #[must_use]
    pub fn message_limit(&self) -> Option<u64> {
        self.value("MESSAGELIMIT=").filter(|limit| *limit > 0)
    }

    fn value(&self, prefix: &str) -> Option<u64> {
        self.names()
            .find_map(|name| name.strip_prefix(prefix))
            .and_then(|value| crate::lexer::number(value.as_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn capabilities(text: &str) -> Capabilities {
        Capabilities::new(text.split(' ').map(str::as_bytes))
    }

    #[test]
    fn features_follow_from_each_other() {
        let old = capabilities("IMAP4rev1 QRESYNC AUTH=PLAIN auth=Login LOGINDISABLED STARTTLS");
        assert!(old.is_imap() && !old.is_rev2_only());
        assert!(old.can(Feature::CondStore) && old.can(Feature::Enable));
        assert!(!old.can(Feature::UidPlus) && !old.can(Feature::Move));
        assert!(old.offers_starttls() && old.login_disabled());
        assert_eq!(old.mechanisms().collect::<Vec<_>>(), ["LOGIN", "PLAIN"]);

        let new = capabilities("IMAP4rev2");
        assert!(new.is_rev2_only());
        for feature in [
            Feature::UidPlus,
            Feature::Move,
            Feature::Idle,
            Feature::ESearch,
            Feature::ListStatus,
            Feature::LiteralMinus,
        ] {
            assert!(new.can(feature), "{feature:?}");
        }
        assert!(!new.can(Feature::CondStore));
        assert!(!capabilities("POP3").is_imap());
    }

    #[test]
    fn limits_are_read() {
        let some = capabilities("IMAP4rev1 APPENDLIMIT=35651584 MESSAGELIMIT=1000 LITERAL+");
        assert_eq!(some.append_limit(), Some(35_651_584));
        assert_eq!(some.message_limit(), Some(1000));
        assert!(some.can(Feature::LiteralMinus));
        let none = capabilities("APPENDLIMIT MESSAGELIMIT=0");
        assert_eq!((none.append_limit(), none.message_limit()), (None, None));
    }

    #[test]
    fn a_flood_of_capabilities_is_bounded() {
        let words: Vec<Vec<u8>> = (0..10_000).map(|n| format!("X{n}").into_bytes()).collect();
        let many = Capabilities::new(words.iter().map(Vec::as_slice));
        assert_eq!(many.names().count(), MAX_CAPABILITIES);
        let long = vec![b'X'; MAX_LEN + 1];
        assert_eq!(
            Capabilities::new([long.as_slice(), b"a\x01", b""])
                .names()
                .count(),
            0
        );
    }
}
