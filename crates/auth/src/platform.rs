//! The Microsoft identity platform's endpoints and the authorisation request.

use std::net::IpAddr;

use url::Url;

use crate::AuthError;
use crate::ids::{SignInRegistration, Tenant};

/// Microsoft's global identity platform.
const MICROSOFT: &str = "https://login.microsoftonline.com/";

/// The scopes my-mail asks for (`docs/ARCHITECTURE.md` §5). `openid` and `profile` bring the ID
/// token with `oid`, `tid`, `preferred_username` and `name` (Microsoft: "the profile scope is
/// required to receive" `oid` and `name`); `offline_access` brings the refresh token. Graph
/// permissions are named without the `https://graph.microsoft.com/` prefix, which the platform
/// assumes when a scope has no resource.
pub const SCOPES: &[&str] = &[
    "openid",
    "profile",
    "offline_access",
    "User.Read",
    "Mail.ReadWrite",
    "Mail.Send",
    "MailboxSettings.ReadWrite",
    "Calendars.ReadWrite",
];

/// The longest `login_hint` sent: a sign-in name is an address or a phone number.
const MAX_LOGIN_HINT: usize = 256;

/// Where the identity platform is: Microsoft's global one by default. Tests point it at a local
/// server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdentityPlatform {
    base: Url,
}

impl Default for IdentityPlatform {
    fn default() -> Self {
        Self::microsoft()
    }
}

impl IdentityPlatform {
    /// `https://login.microsoftonline.com`.
    #[must_use]
    pub fn microsoft() -> Self {
        Self {
            base: Url::parse(MICROSOFT).unwrap_or_else(|_| unreachable!("a valid constant URL")),
        }
    }

    /// Another host of the identity platform (a national cloud), or, in builds with the
    /// `test-endpoints` feature (the tests' own), a fake one on this computer.
    ///
    /// # Errors
    ///
    /// [`AuthError::InvalidEndpoint`] unless the address is `https` with no query, fragment or
    /// credentials. With the `test-endpoints` feature, `http` on a loopback address is accepted
    /// too; without it (every build of the app), plain `http` never is, so no configuration can
    /// send a refresh token over an unencrypted connection.
    pub fn at(base: Url) -> Result<Self, AuthError> {
        Self::checked(base, cfg!(feature = "test-endpoints"))
    }

    fn checked(base: Url, loopback_http: bool) -> Result<Self, AuthError> {
        let loopback = match base.host() {
            Some(url::Host::Ipv4(ip)) => IpAddr::V4(ip).is_loopback(),
            Some(url::Host::Ipv6(ip)) => IpAddr::V6(ip).is_loopback(),
            Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
            None => false,
        };
        match base.scheme() {
            "https" => {}
            "http" if loopback_http && loopback => {}
            _ => {
                return Err(AuthError::InvalidEndpoint(if loopback_http {
                    "the address must be https (or http on a loopback address)"
                } else {
                    "the address must be https"
                }));
            }
        }
        if base.host().is_none() {
            return Err(AuthError::InvalidEndpoint("the address has no host"));
        }
        if base.query().is_some() || base.fragment().is_some() {
            return Err(AuthError::InvalidEndpoint(
                "the address must not have a query or a fragment",
            ));
        }
        if !base.username().is_empty() || base.password().is_some() {
            return Err(AuthError::InvalidEndpoint(
                "the address must not carry credentials",
            ));
        }
        let mut base = base;
        if !base.path().ends_with('/') {
            let path = format!("{}/", base.path());
            base.set_path(&path);
        }
        Ok(Self { base })
    }

    /// Whether the platform is on this computer (tests): then no proxy is used for it.
    pub(crate) fn is_loopback(&self) -> bool {
        self.base.scheme() == "http"
    }

    fn endpoint(&self, tenant: &Tenant, name: &str) -> Result<Url, AuthError> {
        self.base
            .join(&format!("{}/oauth2/v2.0/{name}", tenant.as_path_segment()))
            .map_err(|_| AuthError::InvalidEndpoint("the endpoint address cannot be built"))
    }

    /// `{base}/{tenant}/oauth2/v2.0/authorize`.
    pub(crate) fn authorize_endpoint(&self, tenant: &Tenant) -> Result<Url, AuthError> {
        self.endpoint(tenant, "authorize")
    }

    /// `{base}/{tenant}/oauth2/v2.0/token`.
    pub(crate) fn token_endpoint(&self, tenant: &Tenant) -> Result<Url, AuthError> {
        self.endpoint(tenant, "token")
    }
}

/// Everything the authorisation request carries.
pub(crate) struct AuthorizeRequest<'a> {
    pub(crate) registration: &'a SignInRegistration,
    pub(crate) redirect_uri: &'a str,
    pub(crate) state: &'a str,
    pub(crate) code_challenge: &'a str,
    pub(crate) login_hint: Option<&'a str>,
}

/// The URL the browser opens: authorisation code with PKCE (`S256`), the answer in the query.
///
/// Without a hint, `prompt=select_account` makes Microsoft show its account picker, so adding a
/// second account does not silently reuse the browser's session of the first. With a hint (signing
/// an account in again), Microsoft goes straight to that account.
pub(crate) fn authorization_url(
    platform: &IdentityPlatform,
    request: &AuthorizeRequest<'_>,
) -> Result<Url, AuthError> {
    let mut url = platform.authorize_endpoint(request.registration.tenant())?;
    {
        let mut query = url.query_pairs_mut();
        query
            .append_pair("client_id", &request.registration.client_id().to_string())
            .append_pair("response_type", "code")
            .append_pair("redirect_uri", request.redirect_uri)
            .append_pair("response_mode", "query")
            .append_pair("scope", &SCOPES.join(" "))
            .append_pair("state", request.state)
            .append_pair("code_challenge", request.code_challenge)
            .append_pair("code_challenge_method", "S256");
        let hint = request
            .login_hint
            .map(str::trim)
            .filter(|hint| !hint.is_empty() && hint.len() <= MAX_LOGIN_HINT);
        match hint {
            Some(hint) => {
                query.append_pair("login_hint", hint);
            }
            None => {
                query.append_pair("prompt", "select_account");
            }
        }
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use my_mail_model::ClientId;

    const CLIENT: ClientId =
        ClientId::from_hyphenated("00001111-aaaa-2222-bbbb-3333cccc4444").unwrap();

    fn pairs(url: &Url) -> HashMap<String, String> {
        let mut map = HashMap::new();
        for (key, value) in url.query_pairs() {
            assert!(
                map.insert(key.to_string(), value.to_string()).is_none(),
                "{key} appears twice"
            );
        }
        map
    }

    #[test]
    fn microsofts_endpoints_are_per_tenant() {
        let platform = IdentityPlatform::default();
        assert_eq!(platform, IdentityPlatform::microsoft());
        assert!(!platform.is_loopback());
        assert_eq!(
            platform.token_endpoint(&Tenant::Common).unwrap().as_str(),
            "https://login.microsoftonline.com/common/oauth2/v2.0/token"
        );
        let tenant: Tenant = "contoso.onmicrosoft.com".parse().unwrap();
        assert_eq!(
            platform.authorize_endpoint(&tenant).unwrap().as_str(),
            "https://login.microsoftonline.com/contoso.onmicrosoft.com/oauth2/v2.0/authorize"
        );
        let tenant: Tenant = "AAAABBBB-0000-CCCC-1111-DDDD2222EEEE".parse().unwrap();
        assert_eq!(
            platform.token_endpoint(&tenant).unwrap().as_str(),
            "https://login.microsoftonline.com/aaaabbbb-0000-cccc-1111-dddd2222eeee/oauth2/v2.0/token"
        );
    }

    #[test]
    fn a_base_with_a_path_keeps_it() {
        let platform =
            IdentityPlatform::checked(Url::parse("http://127.0.0.1:8080/idp").unwrap(), true)
                .unwrap();
        assert!(platform.is_loopback());
        assert_eq!(
            platform
                .token_endpoint(&Tenant::Consumers)
                .unwrap()
                .as_str(),
            "http://127.0.0.1:8080/idp/consumers/oauth2/v2.0/token"
        );
        let platform = IdentityPlatform::at(Url::parse("https://login.example/").unwrap()).unwrap();
        assert_eq!(
            platform
                .authorize_endpoint(&Tenant::Organizations)
                .unwrap()
                .as_str(),
            "https://login.example/organizations/oauth2/v2.0/authorize"
        );
    }

    #[test]
    fn only_https_is_accepted_and_loopback_http_only_for_tests() {
        let accepted = |text: &str, loopback_http: bool| {
            IdentityPlatform::checked(Url::parse(text).unwrap(), loopback_http).is_ok()
        };
        for loopback in [
            "http://127.0.0.1:1234",
            "http://[::1]:1234",
            "http://localhost:1234",
            "http://LOCALHOST",
        ] {
            assert!(accepted(loopback, true), "{loopback}");
            // The app's builds: never plain http, not even on this computer.
            assert!(!accepted(loopback, false), "{loopback}");
        }
        assert!(matches!(
            IdentityPlatform::checked(Url::parse("http://127.0.0.1").unwrap(), false),
            Err(AuthError::InvalidEndpoint("the address must be https"))
        ));
        for loopback_http in [false, true] {
            assert!(accepted("https://login.microsoftonline.us", loopback_http));
            for bad in [
                "http://login.microsoftonline.com",
                "http://10.0.0.1",
                "ftp://127.0.0.1",
                "https://login.example/?x=1",
                "https://login.example/#x",
                "https://user:pass@login.example/",
                "https://user@login.example/",
                "file:///tmp/x",
                "data:text/plain,x",
            ] {
                assert!(
                    matches!(
                        IdentityPlatform::checked(Url::parse(bad).unwrap(), loopback_http),
                        Err(AuthError::InvalidEndpoint(_))
                    ),
                    "{bad}"
                );
            }
        }
        // `at` follows the build's feature: the tests enable `test-endpoints`.
        assert_eq!(
            IdentityPlatform::at(Url::parse("http://127.0.0.1:1").unwrap()).is_ok(),
            cfg!(feature = "test-endpoints")
        );
    }

    #[test]
    fn the_authorization_url_carries_exactly_the_documented_parameters() {
        let registration = SignInRegistration::organisation(CLIENT, "contoso.com".parse().unwrap());
        let url = authorization_url(
            &IdentityPlatform::microsoft(),
            &AuthorizeRequest {
                registration: &registration,
                redirect_uri: "http://localhost:43123",
                state: "state-value",
                code_challenge: "challenge-value",
                login_hint: None,
            },
        )
        .unwrap();
        assert_eq!(
            url.as_str().split('?').next(),
            Some("https://login.microsoftonline.com/contoso.com/oauth2/v2.0/authorize")
        );
        let pairs = pairs(&url);
        let expected: HashMap<String, String> = [
            ("client_id", "00001111-aaaa-2222-bbbb-3333cccc4444"),
            ("response_type", "code"),
            ("redirect_uri", "http://localhost:43123"),
            ("response_mode", "query"),
            (
                "scope",
                "openid profile offline_access User.Read Mail.ReadWrite Mail.Send \
                 MailboxSettings.ReadWrite Calendars.ReadWrite",
            ),
            ("state", "state-value"),
            ("code_challenge", "challenge-value"),
            ("code_challenge_method", "S256"),
            ("prompt", "select_account"),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value.to_owned()))
        .collect();
        assert_eq!(pairs, expected);
        // Spaces in the scope are encoded, never sent raw.
        assert!(url.as_str().contains("scope=openid+profile+offline_access"));
    }

    #[test]
    fn a_login_hint_replaces_the_account_picker() {
        let registration = SignInRegistration::organisation(CLIENT, Tenant::Common);
        let build = |hint: Option<&str>| {
            pairs(
                &authorization_url(
                    &IdentityPlatform::microsoft(),
                    &AuthorizeRequest {
                        registration: &registration,
                        redirect_uri: "http://localhost:1",
                        state: "s",
                        code_challenge: "c",
                        login_hint: hint,
                    },
                )
                .unwrap(),
            )
        };
        let with_hint = build(Some("  person@example.com "));
        assert_eq!(
            with_hint.get("login_hint").map(String::as_str),
            Some("person@example.com")
        );
        assert!(!with_hint.contains_key("prompt"));
        // A hint with characters that mean something in a URL is encoded, not interpreted.
        let tricky = build(Some("a&prompt=none#x"));
        assert_eq!(
            tricky.get("login_hint").map(String::as_str),
            Some("a&prompt=none#x")
        );
        assert_eq!(tricky.get("prompt").map(String::as_str), None);
        for unusable in [Some(""), Some("   "), None] {
            let pairs = build(unusable);
            assert!(!pairs.contains_key("login_hint"));
            assert_eq!(
                pairs.get("prompt").map(String::as_str),
                Some("select_account")
            );
        }
        let too_long = "a".repeat(MAX_LOGIN_HINT + 1);
        assert!(!build(Some(&too_long)).contains_key("login_hint"));
    }
}
