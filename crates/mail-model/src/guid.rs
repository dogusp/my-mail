//! GUIDs: the identifiers Microsoft gives directories, users and app registrations, and the one we
//! give each account ourselves.
//!
//! Every identifier here is its own type, so a tenant id can never be passed where an object id is
//! expected. They all read and write the same text form, the one Microsoft's portals show and its
//! tokens carry: 32 hexadecimal digits in groups of 8-4-4-4-12 separated by hyphens
//! (`xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`). Parsing accepts upper and lower case and ignores
//! whitespace around the text (a pasted id often carries some); it refuses every other form
//! (braces, `urn:uuid:`, no hyphens) and the nil GUID, which never identifies anything.
//! Formatting is always lower case.

use std::fmt;
use std::str::FromStr;

use uuid::Uuid;

/// Why a text is not a GUID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ParseGuidError {
    /// The text is empty, or only whitespace.
    #[error("the ID is empty")]
    Empty,
    /// The text does not have the form `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx` with hexadecimal
    /// digits.
    #[error("the ID does not have the form xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx")]
    Malformed,
    /// The text is the nil GUID (all zeros), which identifies nothing.
    #[error("the ID is all zeros")]
    Nil,
}

/// The length of a hyphenated GUID.
const HYPHENATED_LEN: usize = 36;

/// Where the four hyphens of a hyphenated GUID are.
const HYPHENS: [usize; 4] = [8, 13, 18, 23];

/// Parses the hyphenated form exactly (no whitespace around it) into its value, or `None`. A
/// `const fn`, so identifiers written in the source are checked when the program is compiled.
const fn parse_hyphenated(text: &str) -> Option<u128> {
    let bytes = text.as_bytes();
    if bytes.len() != HYPHENATED_LEN {
        return None;
    }
    let mut value: u128 = 0;
    let mut index = 0;
    while index < HYPHENATED_LEN {
        let byte = bytes[index];
        if index == HYPHENS[0] || index == HYPHENS[1] || index == HYPHENS[2] || index == HYPHENS[3]
        {
            if byte != b'-' {
                return None;
            }
        } else {
            let digit = match byte {
                b'0'..=b'9' => byte - b'0',
                b'a'..=b'f' => byte - b'a' + 10,
                b'A'..=b'F' => byte - b'A' + 10,
                _ => return None,
            };
            value = (value << 4) | digit as u128;
        }
        index += 1;
    }
    Some(value)
}

/// Parses the hyphenated form, refusing every other one and the nil GUID.
fn parse(text: &str) -> Result<Uuid, ParseGuidError> {
    let text = text.trim();
    if text.is_empty() {
        return Err(ParseGuidError::Empty);
    }
    match parse_hyphenated(text) {
        None => Err(ParseGuidError::Malformed),
        Some(0) => Err(ParseGuidError::Nil),
        Some(value) => Ok(Uuid::from_u128(value)),
    }
}

/// Defines a GUID newtype with parsing, formatting and byte conversions.
macro_rules! guid_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(Uuid);

        impl $name {
            /// The identifier written in `text` in the hyphenated form, exactly (no whitespace),
            /// or `None` when it is not one or is the nil GUID. A `const fn` for identifiers in
            /// the source: `match` on it in a `const` item, and a mistyped id fails the build.
            #[must_use]
            pub const fn from_hyphenated(text: &str) -> Option<Self> {
                match parse_hyphenated(text) {
                    None | Some(0) => None,
                    Some(value) => Some(Self(Uuid::from_u128(value))),
                }
            }

            /// Makes the identifier from its 16 bytes in the GUID's text order (big-endian, the
            /// order the text form reads).
            ///
            /// # Errors
            ///
            /// [`ParseGuidError::Nil`] when every byte is zero.
            pub fn from_bytes(bytes: [u8; 16]) -> Result<Self, ParseGuidError> {
                let guid = Uuid::from_bytes(bytes);
                if guid.is_nil() {
                    return Err(ParseGuidError::Nil);
                }
                Ok(Self(guid))
            }

            /// The identifier's 16 bytes in the GUID's text order.
            #[must_use]
            pub fn to_bytes(self) -> [u8; 16] {
                self.0.into_bytes()
            }
        }

        impl FromStr for $name {
            type Err = ParseGuidError;

            /// Parses the hyphenated form; see the [module documentation](self).
            fn from_str(text: &str) -> Result<Self, Self::Err> {
                parse(text).map(Self)
            }
        }

        impl fmt::Display for $name {
            /// The lower-case hyphenated form, `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`.
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0.hyphenated(), formatter)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, concat!(stringify!($name), "({})"), self.0.hyphenated())
            }
        }
    };
}

guid_type! {
    /// A Microsoft Entra directory (a tenant): an organisation's, or the one every personal
    /// Microsoft account belongs to ([`TenantId::PERSONAL_ACCOUNTS`]). The `tid` claim of a token.
    TenantId
}

guid_type! {
    /// A user inside one directory: the `oid` claim of a token. It is unique only together with its
    /// [`TenantId`] (see [`IdentityKey`](crate::IdentityKey)).
    ObjectId
}

guid_type! {
    /// An app registration in Microsoft Entra (the "Application (client) ID"): ours, or one an
    /// organisation registered for itself.
    ClientId
}

guid_type! {
    /// my-mail's own identifier for an account, chosen at random when the account is added.
    ///
    /// It never changes while the account exists and is never reused, and it keys everything
    /// my-mail keeps about the account in its database. It does not name the account's keyring
    /// entry: that is filed under the account's identity at Microsoft
    /// ([`IdentityKey::keyring_key`](crate::IdentityKey::keyring_key)), which survives removing
    /// and adding the account again and replacing the database.
    AccountId
}

impl TenantId {
    /// The directory every personal Microsoft account (Outlook.com, Hotmail, Live) belongs to.
    /// Microsoft documents it as the `tid` of tokens for personal accounts.
    pub const PERSONAL_ACCOUNTS: Self =
        Self(Uuid::from_u128(0x9188_040d_6c67_4c5b_b112_36a3_04b6_6dad));
}

impl AccountId {
    /// A new, random account id (a version 4 GUID from the operating system's random source).
    #[must_use]
    pub fn random() -> Self {
        Self(Uuid::new_v4())
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const SAMPLE: &str = "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0";

    #[test]
    fn the_hyphenated_form_parses_and_formats_in_lower_case() {
        let tenant: TenantId = SAMPLE.parse().unwrap();
        assert_eq!(tenant.to_string(), SAMPLE);
        let upper: TenantId = SAMPLE.to_uppercase().parse().unwrap();
        assert_eq!(upper, tenant);
        assert_eq!(upper.to_string(), SAMPLE);
    }

    #[test]
    fn identifiers_in_the_source_are_checked_at_compile_time() {
        const PARSED: Option<ClientId> = ClientId::from_hyphenated(SAMPLE);
        const PERSONAL: Option<TenantId> =
            TenantId::from_hyphenated("9188040D-6C67-4C5B-B112-36A304B66DAD");
        assert_eq!(PARSED, Some(SAMPLE.parse().unwrap()));
        assert_eq!(PERSONAL, Some(TenantId::PERSONAL_ACCOUNTS));
        for refused in [
            "",
            " 0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0",
            "00000000-0000-0000-0000-000000000000",
            "0f1e2d3c4b5a69788796a5b4c3d2e1f0",
            "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1fg",
            "0f1e2d3c-4b5a-6978-8796_a5b4c3d2e1f0",
        ] {
            assert_eq!(ObjectId::from_hyphenated(refused), None, "{refused:?}");
        }
    }

    #[test]
    fn whitespace_around_the_id_is_ignored() {
        let id: ClientId = format!(" \t{SAMPLE}\n ").parse().unwrap();
        assert_eq!(id.to_string(), SAMPLE);
    }

    #[test]
    fn empty_text_is_its_own_error() {
        for text in ["", "   ", "\n\t"] {
            assert_eq!(
                text.parse::<ObjectId>(),
                Err(ParseGuidError::Empty),
                "{text:?}"
            );
        }
    }

    #[test]
    fn other_forms_and_garbage_are_refused() {
        for text in [
            "0f1e2d3c4b5a69788796a5b4c3d2e1f0",
            "{0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0}",
            "urn:uuid:0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0",
            "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f",
            "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f00",
            "0f1e2d3c-4b5a-6978-8796_a5b4c3d2e1f0",
            "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1g0",
            "0f1e2d3c--4b5a-6978-8796-a5b4c3d2e1f",
            "0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f\u{e9}",
            "0f1e2d3c 4b5a 6978 8796 a5b4c3d2e1f0",
            "contoso.onmicrosoft.com",
            "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx",
        ] {
            assert_eq!(
                text.parse::<TenantId>(),
                Err(ParseGuidError::Malformed),
                "{text:?}"
            );
        }
    }

    #[test]
    fn the_nil_guid_is_refused() {
        let nil = "00000000-0000-0000-0000-000000000000";
        assert_eq!(nil.parse::<TenantId>(), Err(ParseGuidError::Nil));
        assert_eq!(ClientId::from_bytes([0; 16]), Err(ParseGuidError::Nil));
    }

    #[test]
    fn the_personal_accounts_tenant_is_microsofts() {
        assert_eq!(
            TenantId::PERSONAL_ACCOUNTS.to_string(),
            "9188040d-6c67-4c5b-b112-36a304b66dad"
        );
    }

    #[test]
    fn random_account_ids_are_version_4_and_distinct() {
        let first = AccountId::random();
        let second = AccountId::random();
        assert_ne!(first, second);
        // The version nibble is the 13th hexadecimal digit.
        assert_eq!(first.to_string().as_bytes()[14], b'4');
        assert_eq!(first.to_string().parse::<AccountId>(), Ok(first));
    }

    #[test]
    fn debug_names_the_type() {
        let id: ObjectId = SAMPLE.parse().unwrap();
        assert_eq!(format!("{id:?}"), format!("ObjectId({SAMPLE})"));
    }

    #[test]
    fn errors_say_what_is_wrong() {
        assert_eq!(ParseGuidError::Empty.to_string(), "the ID is empty");
        assert_eq!(
            ParseGuidError::Malformed.to_string(),
            "the ID does not have the form xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
        );
        assert_eq!(ParseGuidError::Nil.to_string(), "the ID is all zeros");
    }

    /// The grammar written out independently of the parser: 8-4-4-4-12 hexadecimal digits.
    fn is_hyphenated_guid(text: &str) -> bool {
        let groups: Vec<&str> = text.split('-').collect();
        groups.len() == 5
            && groups.iter().zip([8, 4, 4, 4, 12]).all(|(group, len)| {
                group.len() == len && group.bytes().all(|b| b.is_ascii_hexdigit())
            })
    }

    proptest! {
        #[test]
        fn bytes_round_trip_through_text(bytes in any::<[u8; 16]>()) {
            prop_assume!(bytes != [0; 16]);
            let id = TenantId::from_bytes(bytes).unwrap();
            let text = id.to_string();
            prop_assert!(is_hyphenated_guid(&text));
            prop_assert_eq!(text.parse::<TenantId>(), Ok(id));
            prop_assert_eq!(text.to_uppercase().parse::<TenantId>(), Ok(id));
            prop_assert_eq!(id.to_bytes(), bytes);
        }

        #[test]
        fn any_text_parses_exactly_when_it_is_a_hyphenated_guid(text in any::<String>()) {
            let parsed = text.parse::<ObjectId>();
            let trimmed = text.trim();
            let expected_ok = is_hyphenated_guid(trimmed)
                && trimmed != "00000000-0000-0000-0000-000000000000";
            prop_assert_eq!(parsed.is_ok(), expected_ok, "{:?}", text);
        }

        #[test]
        fn guid_shaped_text_parses_exactly_when_hexadecimal(
            text in "[0-9a-fA-Fg-zG-Z]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"
        ) {
            let parsed = text.parse::<ClientId>();
            prop_assert_eq!(parsed.is_ok(), is_hyphenated_guid(&text) && !text.bytes().filter(|b| *b != b'-').all(|b| b == b'0'));
        }
    }
}
