//! The identifiers of a sign-in: which registration and which accounts it is for ([`Tenant`],
//! [`SignInRegistration`]) and who signed in ([`AccountIdentity`]). The identifiers themselves
//! (client, tenant and object ids, the account's [`IdentityKey`]) are my-mail-model's.

use std::fmt;
use std::str::FromStr;

use my_mail_model::{AccountKind, AppRegistration, ClientId, IdentityKey, TenantId};

/// my-mail's own app registration in Microsoft Entra ID: one multi-tenant app ("accounts in any
/// organisational directory and personal Microsoft accounts"), platform "Mobile and desktop",
/// redirect URI `http://localhost` (`docs/ARCHITECTURE.md` §5), registered by the owner.
///
/// A client id is public (it is in every sign-in URL and on Microsoft's consent page), so it
/// belongs in the source. It is also the id the message for the IT team names when an
/// organisation must approve the app (`docs/DESIGN.md` §3.3).
#[allow(
    clippy::panic,
    reason = "evaluated at compile time: a mistyped id is a compile error, never a runtime panic"
)]
pub const OUR_CLIENT_ID: ClientId =
    match ClientId::from_hyphenated("31fc2592-a617-428d-94d9-d556bbd1859e") {
        Some(id) => id,
        None => panic!("OUR_CLIENT_ID is not a GUID"),
    };

/// Why a directory (tenant) the user typed was refused. The variant names the field, so the
/// interface can put the line under it and focus it (`docs/DESIGN.md` §3.3). A client id is a
/// [`ClientId`] and is refused with its own [`ParseGuidError`](my_mail_model::ParseGuidError).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum InvalidId {
    /// The directory (tenant) id is neither a GUID nor a domain name.
    #[error(
        "a directory (tenant) ID has the form xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx or is a domain such as contoso.onmicrosoft.com"
    )]
    Tenant,
}

/// A verified domain of a tenant, such as `contoso.onmicrosoft.com`: lower-case ASCII, at least
/// two labels, each 1 to 63 letters, digits or hyphens, not starting or ending with a hyphen, at
/// most 253 characters, and a top-level label that is not all digits (so an IP address is not a
/// domain). Internationalised names are accepted in their `xn--` form.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct TenantDomain(String);

impl TenantDomain {
    /// The domain, lower case.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn parse(text: &str) -> Option<Self> {
        if text.is_empty() || text.len() > 253 {
            return None;
        }
        let lower = text.to_ascii_lowercase();
        let labels: Vec<&str> = lower.split('.').collect();
        if labels.len() < 2 {
            return None;
        }
        let label_ok = |label: &str| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        };
        if !labels.iter().all(|label| label_ok(label)) {
            return None;
        }
        let top = labels.last()?;
        if top.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        Some(Self(lower))
    }
}

impl FromStr for TenantDomain {
    type Err = InvalidId;

    /// Parses a domain name; whitespace around it is ignored.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Self::parse(text.trim()).ok_or(InvalidId::Tenant)
    }
}

impl fmt::Display for TenantDomain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for TenantDomain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TenantDomain({})", self.0)
    }
}

/// Which accounts may sign in: the `{tenant}` segment of the Microsoft identity platform's
/// endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Tenant {
    /// Work, school and personal accounts (`common`): the default for my-mail's own registration.
    Common,
    /// Work and school accounts only (`organizations`).
    Organizations,
    /// Personal Microsoft accounts only (`consumers`).
    Consumers,
    /// One organisation, by its directory (tenant) id.
    Id(TenantId),
    /// One organisation, by one of its domains.
    Domain(TenantDomain),
}

impl Tenant {
    /// The path segment for the endpoints. Every variant is made of characters that are safe in a
    /// URL path, so it is used as is.
    #[must_use]
    pub fn as_path_segment(&self) -> String {
        match self {
            Self::Common => "common".to_owned(),
            Self::Organizations => "organizations".to_owned(),
            Self::Consumers => "consumers".to_owned(),
            Self::Id(id) => id.to_string(),
            Self::Domain(domain) => domain.0.clone(),
        }
    }
}

impl FromStr for Tenant {
    type Err = InvalidId;

    /// Parses what the user typed in "Directory (tenant) ID": a GUID or a domain name. Whitespace
    /// around it is ignored. The audiences `common`, `organizations` and `consumers` are not
    /// accepted here: an organisation's own registration names its own tenant.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let text = text.trim();
        if let Some(id) = TenantId::from_hyphenated(text) {
            return Ok(Self::Id(id));
        }
        // A mistyped GUID has no dot, so it is not a domain either.
        TenantDomain::parse(text)
            .map(Self::Domain)
            .ok_or(InvalidId::Tenant)
    }
}

impl fmt::Display for Tenant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_path_segment())
    }
}

/// The app registration a sign-in or a refresh uses: whose app (client id) and which accounts
/// (tenant). The account keeps it as my-mail-model's [`AppRegistration`]; this is the same with
/// the tenant as the endpoints need it, which at sign-in may still be a domain the user typed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SignInRegistration {
    client_id: ClientId,
    tenant: Tenant,
    ours: bool,
}

impl SignInRegistration {
    /// my-mail's own registration with the `common` authority (work, school and personal accounts).
    #[must_use]
    pub fn ours() -> Self {
        Self {
            client_id: OUR_CLIENT_ID,
            tenant: Tenant::Common,
            ours: true,
        }
    }

    /// An organisation's own registration in its own tenant (`docs/DESIGN.md` §3.3, "Your IT team
    /// registered its own app?").
    #[must_use]
    pub fn organisation(client_id: ClientId, tenant: Tenant) -> Self {
        Self {
            client_id,
            tenant,
            ours: false,
        }
    }

    /// The application (client) id.
    #[must_use]
    pub fn client_id(&self) -> ClientId {
        self.client_id
    }

    /// The tenant the endpoints are called for.
    #[must_use]
    pub fn tenant(&self) -> &Tenant {
        &self.tenant
    }

    /// Whether this is my-mail's own registration.
    #[must_use]
    pub fn is_ours(&self) -> bool {
        self.ours
    }

    /// The registration as an account keeps it: [`AppRegistration::MyMail`] for ours, an
    /// organisation's with its directory id otherwise. `None` for an organisation's registration
    /// whose tenant is not a directory id yet (a domain, or an audience such as `organizations`);
    /// [`SignedIn::app_registration`](crate::SignedIn::app_registration) always has one.
    #[must_use]
    pub fn app_registration(&self) -> Option<AppRegistration> {
        if self.ours {
            return Some(AppRegistration::MyMail);
        }
        match &self.tenant {
            Tenant::Id(tenant_id) => Some(AppRegistration::Organisation {
                client_id: self.client_id,
                tenant_id: *tenant_id,
            }),
            _ => None,
        }
    }

    /// The same registration after a sign-in to `tenant_id`: an organisation's registration is
    /// pinned to the directory the account signed in to, so a domain the user typed (which the
    /// organisation can rename or drop) is never needed again. Ours keeps `common`.
    pub(crate) fn resolved(self, tenant_id: TenantId) -> Self {
        if self.ours {
            return self;
        }
        Self {
            tenant: Tenant::Id(tenant_id),
            ..self
        }
    }
}

impl From<&AppRegistration> for SignInRegistration {
    /// The registration an added account refreshes with.
    fn from(registration: &AppRegistration) -> Self {
        match *registration {
            AppRegistration::MyMail => Self::ours(),
            AppRegistration::Organisation {
                client_id,
                tenant_id,
            } => Self::organisation(client_id, Tenant::Id(tenant_id)),
        }
    }
}

/// Who signed in, from the ID token's claims.
///
/// `Debug` leaves the sign-in name and the display name out (they name a person and usually
/// carry the address), so an account can be logged by its identity alone.
#[derive(Clone, PartialEq, Eq)]
pub struct AccountIdentity {
    /// The account's stable identity: its tenant (`tid`) and object id (`oid`).
    pub id: IdentityKey,
    /// The sign-in name (`preferred_username`), usually the mail address. Microsoft says it may
    /// change and may be missing; it is for display, never for identity.
    pub username: Option<String>,
    /// The account's display name (`name`), for display only.
    pub display_name: Option<String>,
}

impl AccountIdentity {
    /// Work or school, or personal: from the tenant.
    #[must_use]
    pub fn kind(&self) -> AccountKind {
        self.id.kind()
    }
}

/// Shows whether an optional personal value is there, never the value.
pub(crate) fn redacted(value: Option<&str>) -> &'static str {
    match value {
        Some(_) => "Some([redacted])",
        None => "None",
    }
}

impl fmt::Debug for AccountIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AccountIdentity")
            .field("id", &self.id)
            .field(
                "username",
                &format_args!("{}", redacted(self.username.as_deref())),
            )
            .field(
                "display_name",
                &format_args!("{}", redacted(self.display_name.as_deref())),
            )
            .finish()
    }
}

/// Reads a key written by [`IdentityKey::keyring_key`], `<oid>.<tid>`.
pub(crate) fn parse_identity_key(text: &str) -> Option<IdentityKey> {
    let (object, tenant) = text.split_once('.')?;
    Some(IdentityKey {
        tenant_id: TenantId::from_hyphenated(tenant)?,
        object_id: my_mail_model::ObjectId::from_hyphenated(object)?,
    })
}

#[cfg(test)]
mod tests {
    use my_mail_model::ObjectId;
    use proptest::prelude::*;

    use super::*;

    const SAMPLE: &str = "00001111-aaaa-2222-bbbb-3333cccc4444";

    fn key(object: &str, tenant: &str) -> IdentityKey {
        IdentityKey {
            tenant_id: tenant.parse().unwrap(),
            object_id: object.parse().unwrap(),
        }
    }

    #[test]
    fn our_client_id_is_the_registered_app() {
        assert_eq!(
            OUR_CLIENT_ID.to_string(),
            "31fc2592-a617-428d-94d9-d556bbd1859e"
        );
    }

    #[test]
    fn whitespace_around_a_pasted_tenant_is_ignored() {
        let tenant: Tenant = format!(" {SAMPLE}\t\n").parse().unwrap();
        assert_eq!(tenant.to_string(), SAMPLE);
        let upper: Tenant = SAMPLE.to_uppercase().parse().unwrap();
        assert_eq!(upper, tenant);
    }

    #[test]
    fn a_tenant_is_a_guid_or_a_domain() {
        assert_eq!(
            SAMPLE.parse::<Tenant>(),
            Ok(Tenant::Id(SAMPLE.parse().unwrap()))
        );
        for domain in [
            "contoso.onmicrosoft.com",
            "Contoso.COM",
            "a.b",
            "xn--bcher-kva.example",
            "my-company.co.uk",
            "123.example",
        ] {
            let tenant: Tenant = domain.parse().unwrap();
            assert_eq!(tenant.to_string(), domain.to_ascii_lowercase());
            let Tenant::Domain(parsed) = tenant else {
                panic!("{domain} is a domain");
            };
            assert_eq!(parsed.as_str(), domain.to_ascii_lowercase());
            assert!(format!("{parsed:?}").starts_with("TenantDomain("));
        }
    }

    #[test]
    fn a_tenant_that_is_neither_is_refused() {
        let long_label = format!("{}.com", "a".repeat(64));
        let long_name = format!("{}.com", vec!["a".repeat(63); 4].join("."));
        for text in [
            "",
            "contoso",
            "common",
            "organizations",
            "consumers",
            ".contoso.com",
            "contoso.com.",
            "contoso..com",
            "-contoso.com",
            "contoso-.com",
            "con_toso.com",
            "contoso.com/evil",
            "contoso.com?x=1",
            "contoso.com#x",
            "contoso.com:443",
            "user@contoso.com",
            "10.0.0.1",
            "b\u{fc}cher.example",
            "contoso\u{200b}.com",
            "contoso.com\u{202e}",
            long_label.as_str(),
            long_name.as_str(),
            "00001111-aaaa-2222-bbbb-3333cccc444g",
            "{00001111-aaaa-2222-bbbb-3333cccc4444}",
            "00000000-0000-0000-0000-000000000000",
            "../common",
        ] {
            assert_eq!(text.parse::<Tenant>(), Err(InvalidId::Tenant), "{text:?}");
        }
    }

    #[test]
    fn the_audiences_have_their_documented_segments() {
        assert_eq!(Tenant::Common.as_path_segment(), "common");
        assert_eq!(Tenant::Organizations.as_path_segment(), "organizations");
        assert_eq!(Tenant::Consumers.as_path_segment(), "consumers");
    }

    #[test]
    fn an_invalid_tenant_says_what_the_form_is() {
        assert!(
            InvalidId::Tenant
                .to_string()
                .contains("contoso.onmicrosoft.com")
        );
    }

    #[test]
    fn our_registration_is_the_owners_app_for_every_account() {
        let ours = SignInRegistration::ours();
        assert!(ours.is_ours());
        assert_eq!(ours.client_id(), OUR_CLIENT_ID);
        assert_eq!(ours.tenant(), &Tenant::Common);
        assert_eq!(ours.app_registration(), Some(AppRegistration::MyMail));
        // Signing in does not pin ours to the account's tenant: it stays `common`.
        let tenant: TenantId = SAMPLE.parse().unwrap();
        assert_eq!(ours.clone().resolved(tenant), ours);
        assert_eq!(
            SignInRegistration::from(&AppRegistration::MyMail),
            SignInRegistration::ours()
        );
    }

    #[test]
    fn an_organisations_registration_is_pinned_to_its_directory() {
        let client_id: ClientId = SAMPLE.parse().unwrap();
        let tenant_id: TenantId = "aaaabbbb-0000-cccc-1111-dddd2222eeee".parse().unwrap();
        let domain: Tenant = "contoso.onmicrosoft.com".parse().unwrap();
        let typed = SignInRegistration::organisation(client_id, domain.clone());
        assert!(!typed.is_ours());
        assert_eq!(typed.tenant(), &domain);
        assert_eq!(typed.client_id(), client_id);
        // A domain is not kept with the account; the directory id from the token is.
        assert_eq!(typed.app_registration(), None);
        let resolved = typed.resolved(tenant_id);
        assert_eq!(resolved.tenant(), &Tenant::Id(tenant_id));
        let kept = AppRegistration::Organisation {
            client_id,
            tenant_id,
        };
        assert_eq!(resolved.app_registration(), Some(kept));
        assert_eq!(SignInRegistration::from(&kept), resolved);
        for audience in [Tenant::Common, Tenant::Organizations, Tenant::Consumers] {
            let registration = SignInRegistration::organisation(client_id, audience);
            assert_eq!(registration.app_registration(), None);
            assert_eq!(
                registration.resolved(tenant_id).tenant(),
                &Tenant::Id(tenant_id)
            );
        }
    }

    #[test]
    fn an_identity_shows_who_it_is_but_not_their_name_or_address() {
        let account = AccountIdentity {
            id: key(SAMPLE, "aaaabbbb-0000-cccc-1111-dddd2222eeee"),
            username: Some("someone@example.com".to_owned()),
            display_name: Some("Some One".to_owned()),
        };
        let shown = format!("{account:?}");
        assert!(!shown.contains("example.com"), "{shown}");
        assert!(!shown.contains("Some One"), "{shown}");
        assert!(shown.contains(SAMPLE), "{shown}");
        assert!(shown.contains("username: Some([redacted])"), "{shown}");
        let anonymous = AccountIdentity {
            username: None,
            display_name: None,
            ..account.clone()
        };
        assert!(format!("{anonymous:?}").contains("display_name: None"));
        assert_eq!(account.kind(), AccountKind::WorkOrSchool);
        let personal = AccountIdentity {
            id: IdentityKey {
                tenant_id: TenantId::PERSONAL_ACCOUNTS,
                object_id: SAMPLE.parse().unwrap(),
            },
            ..anonymous
        };
        assert_eq!(personal.kind(), AccountKind::Personal);
    }

    #[test]
    fn an_identity_key_reads_back_from_the_keyring() {
        let account = key(SAMPLE, "aaaabbbb-0000-cccc-1111-dddd2222eeee");
        assert_eq!(
            account.keyring_key(),
            "00001111-aaaa-2222-bbbb-3333cccc4444.aaaabbbb-0000-cccc-1111-dddd2222eeee"
        );
        assert_eq!(parse_identity_key(&account.keyring_key()), Some(account));
        let tenant = account.tenant_id.to_string();
        for bad in [
            "",
            ".",
            "x.y",
            tenant.as_str(),
            &format!("{}.", account.keyring_key()),
            &format!("{tenant}.{tenant}.{tenant}"),
            &format!("00000000-0000-0000-0000-000000000000.{tenant}"),
        ] {
            assert_eq!(parse_identity_key(bad), None, "{bad:?}");
        }
    }

    proptest! {
        #[test]
        fn every_guid_tenant_round_trips(value in 1u128..) {
            let id = TenantId::from_bytes(value.to_be_bytes()).unwrap();
            let text = id.to_string();
            let tenant: Tenant = text.to_uppercase().parse().unwrap();
            prop_assert_eq!(&tenant, &Tenant::Id(id));
            prop_assert_eq!(tenant.to_string(), text);
        }

        #[test]
        fn every_identity_key_round_trips(object in 1u128.., tenant in 1u128..) {
            let account = IdentityKey {
                tenant_id: TenantId::from_bytes(tenant.to_be_bytes()).unwrap(),
                object_id: ObjectId::from_bytes(object.to_be_bytes()).unwrap(),
            };
            prop_assert_eq!(parse_identity_key(&account.keyring_key()), Some(account));
        }

        #[test]
        fn parsing_any_text_never_panics_and_accepts_only_safe_segments(text in "\\PC{0,80}") {
            if let Ok(tenant) = text.parse::<Tenant>() {
                let segment = tenant.as_path_segment();
                prop_assert!(segment.bytes().all(|byte| byte.is_ascii_lowercase()
                    || byte.is_ascii_digit() || byte == b'-' || byte == b'.'));
                prop_assert!(!segment.contains(".."));
            }
        }

        #[test]
        fn valid_domains_are_accepted(labels in proptest::collection::vec("[a-z0-9]([a-z0-9-]{0,20}[a-z0-9])?", 1..5), top in "[a-z]{2,10}") {
            let domain = format!("{}.{top}", labels.join("."));
            prop_assert_eq!(domain.parse::<Tenant>().map(|t| t.to_string()), Ok(domain));
        }
    }
}
