//! What contacts can do at Microsoft, so that the interface offers nothing that would be refused or lost.

use my_mail_model::AccountKind;

/// What an account's contacts can do. Every other provider fills the same list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a question of its own, answered yes or no"
)]
pub struct ContactAbilities {
    /// Groups of contacts. At Microsoft they are the contacts' categories: a group is nothing but its name,
    /// has no id, and is there as long as somebody is in it. Outlook's own contact lists cannot be read.
    pub groups: bool,
    /// Favourites are kept at the server. Graph has no such property for a contact, so they stay on this
    /// computer.
    pub favourites: bool,
    /// The organisation's directory can be searched.
    pub directory: bool,
    /// Whether an email address says that it is one for work or for home. Graph's v1.0 contact has only the
    /// address and a name.
    pub kinds_of_email: bool,
    /// How much of a kind a contact holds.
    pub limits: ContactLimits,
}

/// How much of a kind a contact holds. Graph documents no numbers; these are those of Exchange's own contact, which
/// has a place for each (`EmailAddress1` to `3`, `ImAddress1` to `3`, `BusinessPhone` and `BusinessPhone2`,
/// `HomePhone` and `HomePhone2`):
/// <https://learn.microsoft.com/exchange/client-developer/web-service-reference/entry-emailaddress>,
/// `entry-imaddress`, `entry-phonenumber` (read 2026-12-23).
///
/// Exchange also has a fax, a pager, a car phone and more, which Graph does not show: they stay as they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs, reason = "the names say it")]
pub struct ContactLimits {
    pub emails: usize,
    pub chat_addresses: usize,
    pub business_phones: usize,
    pub home_phones: usize,
}

impl ContactLimits {
    /// Microsoft's.
    pub const MICROSOFT: Self = Self {
        emails: 3,
        chat_addresses: 3,
        business_phones: 2,
        home_phones: 2,
    };
}

impl ContactAbilities {
    /// What Microsoft offers an account.
    #[must_use]
    pub fn of(account: AccountKind) -> Self {
        Self {
            groups: true,
            favourites: false,
            // "Delegated (personal Microsoft account): Not supported." (`user-list`)
            directory: account == AccountKind::WorkOrSchool,
            kinds_of_email: false,
            limits: ContactLimits::MICROSOFT,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_work_accounts_have_a_directory() {
        assert!(ContactAbilities::of(AccountKind::WorkOrSchool).directory);
        assert!(!ContactAbilities::of(AccountKind::Personal).directory);
    }
}
