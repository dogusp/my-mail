//! What contacts can do at Google. The fields are those of the same list for Microsoft (`crates/graph`).

use my_mail_gmail::sign_in::scope::GrantedScopes;

use crate::scope::Feature;

/// What an account's contacts can do at Google.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "each is a question of its own, answered yes or no"
)]
pub struct ContactAbilities {
    /// Groups of contacts, with an id of their own: they can be empty and be renamed.
    pub groups: bool,
    /// Favourites are kept at the server: stars.
    pub favourites: bool,
    /// The organisation's directory can be searched now. Without the permission it can still be asked for,
    /// when the account belongs to an organisation
    /// ([`GoogleAccount::domain`](my_mail_gmail::sign_in::GoogleAccount::domain)).
    pub directory: bool,
    /// An email address says what it is for.
    pub kinds_of_email: bool,
    /// Any number of addresses, numbers and the like, each with a label.
    pub any_number: bool,
    /// A birthday without its year.
    pub birthday_without_year: bool,
}

impl ContactAbilities {
    /// What the permissions the user granted allow; `None` when the account has no contacts here.
    #[must_use]
    pub fn of(granted: &GrantedScopes) -> Option<Self> {
        Feature::Contacts.is_granted(granted).then_some(Self {
            groups: true,
            favourites: true,
            directory: Feature::Directory.is_granted(granted),
            kinds_of_email: true,
            any_number: true,
            birthday_without_year: true,
        })
    }
}
