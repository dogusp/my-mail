//! Who signed in, from the ID token's claims.
//!
//! The ID token's signature is **not** checked, and does not need to be. The token comes in the
//! token endpoint's answer, over a TLS connection to the identity platform that my-mail opened
//! itself and whose certificate was verified, in exchange for a code only this sign-in's PKCE
//! verifier can redeem. `OpenID` Connect Core 1.0 §3.1.3.7 (6) allows exactly this: "If the ID
//! Token is received via direct communication between the Client and the Token Endpoint (which it
//! is in this flow), the TLS server validation MAY be used to validate the issuer in place of
//! checking the token signature." Microsoft's libraries for public clients (MSAL) do the same.
//! The claims are only used to name the account and to tell accounts apart, never to grant
//! access; Microsoft Graph checks the access token on every call.
//!
//! What is checked is that the token belongs to this sign-in: its audience is the client id, and
//! its tenant fits the authority that was asked.

use base64::Engine as _;
use base64::alphabet::URL_SAFE;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use my_mail_model::{ClientId, IdentityKey, ObjectId, TenantId, is_default_ignorable};
use serde::Deserialize;

use crate::AuthError;
use crate::ids::{AccountIdentity, SignInRegistration, Tenant};

/// The largest ID token read. Microsoft's are one or two kilobytes.
const MAX_TOKEN_BYTES: usize = 64 * 1024;
/// The longest name or sign-in name kept.
const MAX_NAME_CHARS: usize = 256;

/// base64url with or without padding (JWS uses none; some issuers add it).
const BASE64URL: GeneralPurpose = GeneralPurpose::new(
    &URL_SAFE,
    GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
);

/// `aud` is one string in Microsoft's ID tokens; JWT also allows a list.
#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}

#[derive(Deserialize)]
struct Claims {
    aud: Option<Audience>,
    tid: Option<String>,
    oid: Option<String>,
    preferred_username: Option<String>,
    name: Option<String>,
}

/// Keeps a display value printable, honest and short; an empty one is none. Control characters
/// become spaces; invisible characters (Unicode's default-ignorable code points, among them the
/// bidirectional controls that can make `moc.elpmaxe@` read as `@example.com`, and the zero-width
/// ones that make two names look alike) are removed.
fn display_value(text: Option<String>) -> Option<String> {
    text.map(|text| {
        text.chars()
            .filter(|c| !is_default_ignorable(*c))
            .map(|c| if c.is_control() { ' ' } else { c })
            .take(MAX_NAME_CHARS)
            .collect::<String>()
            .trim()
            .to_owned()
    })
    .filter(|text| !text.is_empty())
}

/// Reads the account from an ID token issued to `registration`.
pub(crate) fn identity(
    id_token: &str,
    registration: &SignInRegistration,
) -> Result<AccountIdentity, AuthError> {
    if id_token.len() > MAX_TOKEN_BYTES {
        return Err(AuthError::InvalidIdToken("it is too large"));
    }
    let mut parts = id_token.split('.');
    let (Some(_header), Some(payload), Some(_signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(AuthError::InvalidIdToken("it is not a signed JWT"));
    };
    let payload = BASE64URL
        .decode(payload)
        .map_err(|_| AuthError::InvalidIdToken("its claims are not base64url"))?;
    let claims: Claims = serde_json::from_slice(&payload)
        .map_err(|_| AuthError::InvalidIdToken("its claims are not the expected JSON"))?;

    let client_id = registration.client_id();
    let is_ours = |audience: &String| audience.parse::<ClientId>() == Ok(client_id);
    let audience_ok = match &claims.aud {
        Some(Audience::One(audience)) => is_ours(audience),
        Some(Audience::Many(audiences)) => audiences.iter().any(is_ours),
        None => false,
    };
    if !audience_ok {
        return Err(AuthError::InvalidIdToken("it was issued to another app"));
    }
    let tenant: TenantId = claims
        .tid
        .as_deref()
        .and_then(|tid| tid.parse().ok())
        .ok_or(AuthError::InvalidIdToken("it has no tenant (tid)"))?;
    let object: ObjectId = claims
        .oid
        .as_deref()
        .and_then(|oid| oid.parse().ok())
        .ok_or(AuthError::InvalidIdToken("it has no object id (oid)"))?;
    let tenant_ok = match registration.tenant() {
        Tenant::Id(expected) => tenant == *expected,
        Tenant::Consumers => tenant == TenantId::PERSONAL_ACCOUNTS,
        Tenant::Organizations => tenant != TenantId::PERSONAL_ACCOUNTS,
        // `common` takes every tenant; a domain cannot be compared with a tenant id.
        Tenant::Common | Tenant::Domain(_) => true,
    };
    if !tenant_ok {
        return Err(AuthError::InvalidIdToken(
            "it is for another tenant than the one asked",
        ));
    }
    Ok(AccountIdentity {
        id: IdentityKey {
            tenant_id: tenant,
            object_id: object,
        },
        username: display_value(claims.preferred_username),
        display_name: display_value(claims.name),
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use serde_json::{Value, json};

    use super::*;

    pub(crate) const CLIENT: &str = "00001111-aaaa-2222-bbbb-3333cccc4444";
    pub(crate) const TENANT: &str = "aaaabbbb-0000-cccc-1111-dddd2222eeee";
    pub(crate) const OBJECT: &str = "11112222-bbbb-3333-cccc-4444dddd5555";

    /// An unsigned JWT with these claims (the signature part is a placeholder).
    pub(crate) fn token(claims: &Value) -> String {
        let header = URL_SAFE_NO_PAD.encode(br#"{"typ":"JWT","alg":"RS256","kid":"test"}"#);
        let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
        format!("{header}.{payload}.c2lnbmF0dXJl")
    }

    fn claims() -> Value {
        json!({
            "ver": "2.0",
            "iss": format!("https://login.microsoftonline.com/{TENANT}/v2.0"),
            "aud": CLIENT,
            "tid": TENANT,
            "oid": OBJECT,
            "preferred_username": "person@example.com",
            "name": "Test Person",
            "exp": 4_000_000_000_u64,
        })
    }

    fn registration(tenant: Tenant) -> SignInRegistration {
        SignInRegistration::organisation(CLIENT.parse().unwrap(), tenant)
    }

    #[test]
    fn the_account_comes_from_tid_and_oid() {
        let account = identity(&token(&claims()), &registration(Tenant::Common)).unwrap();
        assert_eq!(account.id.tenant_id.to_string(), TENANT);
        assert_eq!(account.id.object_id.to_string(), OBJECT);
        assert_eq!(account.username.as_deref(), Some("person@example.com"));
        assert_eq!(account.display_name.as_deref(), Some("Test Person"));
    }

    #[test]
    fn names_are_optional_and_cleaned() {
        let mut value = claims();
        value["preferred_username"] = json!("  ");
        value["name"] = json!(format!("A\u{0}B\n{}", "x".repeat(1000)));
        let account = identity(&token(&value), &registration(Tenant::Common)).unwrap();
        assert_eq!(account.username, None);
        let name = account.display_name.unwrap();
        assert!(name.starts_with("A B "));
        assert_eq!(name.chars().count(), MAX_NAME_CHARS);

        let mut value = claims();
        value.as_object_mut().unwrap().remove("preferred_username");
        value.as_object_mut().unwrap().remove("name");
        let account = identity(&token(&value), &registration(Tenant::Common)).unwrap();
        assert_eq!((account.username, account.display_name), (None, None));
    }

    #[test]
    fn invisible_characters_never_reach_a_name() {
        let mut value = claims();
        // A right-to-left override that would show "person@example.com" for a reversed name,
        // zero-width characters that make two names look alike, and a byte order mark.
        value["preferred_username"] =
            json!("\u{202e}moc.elpmaxe@nosrep\u{202c}\u{2066}x\u{2069}\u{061c}\u{200e}\u{200f}");
        value["name"] = json!(
            "T\u{200b}e\u{200c}s\u{200d}t\u{2060} \u{feff}Person\u{202a}\u{202b}\u{202d}\u{2067}\u{2068}"
        );
        let account = identity(&token(&value), &registration(Tenant::Common)).unwrap();
        assert_eq!(account.username.as_deref(), Some("moc.elpmaxe@nosrepx"));
        assert_eq!(account.display_name.as_deref(), Some("Test Person"));
        // A name made only of invisible characters is no name.
        let mut value = claims();
        value["name"] = json!("\u{200b}\u{202e}\u{feff}");
        let account = identity(&token(&value), &registration(Tenant::Common)).unwrap();
        assert_eq!(account.display_name, None);
    }

    #[test]
    fn padding_and_an_audience_list_are_accepted() {
        let mut value = claims();
        value["aud"] = json!(["api://other", CLIENT.to_uppercase()]);
        let padded = {
            let header = base64::engine::general_purpose::URL_SAFE.encode(b"{}");
            let payload = base64::engine::general_purpose::URL_SAFE.encode(value.to_string());
            format!("{header}.{payload}.sig")
        };
        assert!(identity(&padded, &registration(Tenant::Common)).is_ok());
    }

    #[test]
    fn a_token_for_another_app_is_refused() {
        for audience in [
            json!("99998888-aaaa-2222-bbbb-3333cccc4444"),
            json!(["x"]),
            json!(5),
            Value::Null,
        ] {
            let mut value = claims();
            value["aud"] = audience.clone();
            let error = identity(&token(&value), &registration(Tenant::Common)).unwrap_err();
            assert!(
                matches!(
                    error,
                    AuthError::InvalidIdToken(
                        "it was issued to another app" | "its claims are not the expected JSON"
                    )
                ),
                "{audience}: {error:?}"
            );
        }
        let mut value = claims();
        value.as_object_mut().unwrap().remove("aud");
        assert!(matches!(
            identity(&token(&value), &registration(Tenant::Common)),
            Err(AuthError::InvalidIdToken("it was issued to another app"))
        ));
    }

    #[test]
    fn missing_or_broken_ids_are_refused() {
        for (claim, bad, message) in [
            ("tid", json!("not-a-guid"), "it has no tenant (tid)"),
            ("tid", Value::Null, "it has no tenant (tid)"),
            (
                "oid",
                json!("00000000-0000-0000-0000-000000000000"),
                "it has no object id (oid)",
            ),
            ("oid", Value::Null, "it has no object id (oid)"),
        ] {
            let mut value = claims();
            value[claim] = bad;
            let error = identity(&token(&value), &registration(Tenant::Common)).unwrap_err();
            assert!(
                matches!(error, AuthError::InvalidIdToken(m) if m == message),
                "{claim}: {error:?}"
            );
        }
    }

    #[test]
    fn the_tenant_must_fit_the_authority() {
        let ours: TenantId = TENANT.parse().unwrap();
        let other: TenantId = "99999999-0000-cccc-1111-dddd2222eeee".parse().unwrap();
        let mut personal = claims();
        personal["tid"] = json!(TenantId::PERSONAL_ACCOUNTS.to_string());
        let work = claims();
        let cases = [
            (Tenant::Id(ours), &work, true),
            (Tenant::Id(other), &work, false),
            (Tenant::Consumers, &personal, true),
            (Tenant::Consumers, &work, false),
            (Tenant::Organizations, &work, true),
            (Tenant::Organizations, &personal, false),
            (Tenant::Common, &personal, true),
            (
                Tenant::Domain(match "contoso.com".parse().unwrap() {
                    Tenant::Domain(d) => d,
                    _ => unreachable!(),
                }),
                &work,
                true,
            ),
        ];
        for (tenant, value, ok) in cases {
            let result = identity(&token(value), &registration(tenant.clone()));
            assert_eq!(result.is_ok(), ok, "{tenant:?}");
            if !ok {
                assert!(matches!(
                    result,
                    Err(AuthError::InvalidIdToken(
                        "it is for another tenant than the one asked"
                    ))
                ));
            }
        }
    }

    #[test]
    fn malformed_tokens_are_refused() {
        let huge = "a".repeat(MAX_TOKEN_BYTES + 1);
        for (text, message) in [
            ("", "it is not a signed JWT"),
            ("a.b", "it is not a signed JWT"),
            ("a.b.c.d", "it is not a signed JWT"),
            ("a.!!!.c", "its claims are not base64url"),
            ("a.bm90IGpzb24.c", "its claims are not the expected JSON"),
            (huge.as_str(), "it is too large"),
        ] {
            let error = identity(text, &registration(Tenant::Common)).unwrap_err();
            assert!(
                matches!(error, AuthError::InvalidIdToken(m) if m == message),
                "{text:.20}: {error:?}"
            );
        }
    }
}
