#![allow(
    clippy::unreadable_literal,
    reason = "AADSTS codes are written as Microsoft writes them, so each can be searched for in its documentation"
)]

//! Which Microsoft Entra error codes (`AADSTS…`) mean which sign-in state.
//!
//! The source of every code is Microsoft's "Microsoft Entra authentication and authorization error
//! codes" reference, <https://learn.microsoft.com/entra/identity-platform/reference-error-codes>
//! (read 2026-12-15, page updated 2026-12-05), unless a line says otherwise. A code that is not
//! listed here is shown as it is, with its details ("Anything else", `docs/DESIGN.md` §3.3).

/// What an error code means for the person signing in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// The user said no on Microsoft's page.
    Cancelled,
    /// Only an administrator can allow the app in this organisation.
    AdminConsent,
    /// The organisation's rules (Conditional Access and the like) do not allow this sign-in.
    Policy,
    /// The app registration (client id, tenant, platform, redirect URI) does not fit this sign-in.
    Misconfigured,
    /// The refresh token no longer works; the user has to sign in again in the browser.
    SignInAgain,
}

/// `UserDeclinedConsent`: the user declined to consent to access the app.
pub(crate) const CANCELLED: &[u32] = &[65004];

/// The administrator has to approve the app.
pub(crate) const ADMIN_CONSENT: &[u32] = &[
    65001, // DelegationDoesNotExist: the user or administrator hasn't consented to the app
    90094, // AdminConsentRequired
    90095, // AdminConsentRequiredRequestAccess: the admin consent workflow's "ask your admin"
    90008, // TokenForItselfRequiresGraphPermission: the user or administrator hasn't consented
    90099, // the application has not been authorized in the tenant (partner pre-consent)
    650056, // misconfigured application: no permissions listed, or the admin has not consented in
           // the tenant; my-mail always lists its permissions, so for it the second applies
];

/// The organisation's rules forbid the sign-in. Besides these, every code of the Conditional
/// Access series (`53xxx` and `530xxx`, see [`is_conditional_access_series`]) belongs here.
pub(crate) const POLICY: &[u32] = &[
    53000,   // DeviceNotCompliant
    53001,   // DeviceNotDomainJoined
    53002,   // ApplicationUsedIsNotAnApprovedApp
    53003,   // BlockedByConditionalAccess
    53004,   // ProofUpBlockedDueToRisk
    53010,   // ProofUpBlockedDueToSecurityInfoAcr
    53011,   // user blocked due to risk on home tenant
    530032,  // BlockedByConditionalAccessOnSecurityPolicy
    530034,  // DelegatedAdminBlockedDueToSuspiciousActivity
    530035,  // BlockedBySecurityDefaults
    50005,   // DevicePolicyError: platform not supported by a Conditional Access policy
    50097,   // DeviceAuthenticationRequired
    50129,   // DeviceIsNotWorkplaceJoined
    50131,   // ConditionalAccessFailed
    50105,   // EntitlementGrantsNotFound: the user isn't assigned to the app
    70001,   // UnauthorizedClient: the application is disabled
    7000112, // UnauthorizedClientApplicationDisabled
    1000031, // the application can't be accessed at this time; contact your administrator
    50002,   // NotAllowedTenant: restricted proxy access on the tenant
    500021,  // tenant restrictions: access to the tenant is denied
    500022,  // tenant restrictions: access to the tenant is denied
    500212,  // NotAllowedByOutboundPolicyTenant: cross-tenant access policy
    500213,  // NotAllowedByInboundPolicyTenant: cross-tenant access policy
];

/// The app registration does not fit: mostly an organisation's own registration set up for
/// another kind of app, or a mistyped client or tenant id.
pub(crate) const MISCONFIGURED: &[u32] = &[
    50011,   // InvalidReplyTo: the redirect URI is not registered (http://localhost)
    70004,   // InvalidRedirectUri
    900971,  // no reply address provided
    700016,  // UnauthorizedClient_DoesNotMatchRequest: application not found in the tenant
    700011,  // UnauthorizedClientAppNotFoundInOrgIdTenant
    50194,   // not a multitenant application; /common is not supported for it
    650059,  // signInAudience AzureADMyOrg limits the application to its own tenant
    7000218, // the request must contain client_assertion or client_secret: registered as a web
    // app, not as "Mobile and desktop" (public client)
    65005,  // MisconfiguredApplication: the required resource access list does not fit
    650057, // invalid resource: not listed in the registration's requested permissions
    90002,  // InvalidTenantName: the tenant was not found (a mistyped tenant)
    50128,  // invalid domain name: no tenant-identifying information found
    50059,  // MissingTenantRealmAndNoUserInformationProvided
];

/// The refresh token stopped working, or the organisation wants the user back in the browser
/// (a new factor, a changed password). Only a sign-in in the browser helps.
pub(crate) const SIGN_IN_AGAIN: &[u32] = &[
    70000,   // InvalidGrant: the refresh token isn't valid
    70008,   // ExpiredOrRevokedGrant
    700082,  // ExpiredOrRevokedGrantInactiveToken
    700084,  // refresh token issued to a single page app has expired
    70043,   // BadTokenDueToSignInFrequency (Conditional Access sign-in frequency)
    50173,   // the grant was revoked; a fresh auth token is needed (password changed or reset)
    50132,   // SsoArtifactInvalidOrExpired
    50133,   // SsoArtifactRevoked
    50089,   // flow token expired
    50076,   // UserStrongAuthClientAuthNRequired: multifactor authentication is required
    50079,   // UserStrongAuthEnrollmentRequired
    50078,   // UserStrongAuthExpired
    50072,   // UserStrongAuthEnrollmentRequiredInterrupt
    50074,   // UserStrongAuthClientAuthNRequiredInterrupt
    50158,   // external security challenge not satisfied
    50055,   // InvalidPasswordExpiredPassword
    50144,   // InvalidPasswordExpiredOnPremPassword
    50135,   // PasswordChangeCompromisedPassword
    50137,   // password needs to be changed due to a security policy rule
    50142,   // password change is required due to a Conditional Access policy
    50125,   // PasswordResetRegistrationRequiredInterrupt
    50058,   // UserInformationNotProvided: the user isn't signed in
    50085,   // refresh token needs social IDP login
    700020,  // InteractionRequired
    16000,   // InteractionRequired
    9002341, // the user is required to permit single sign-on
];

/// Whether a code is in Microsoft's Conditional Access series: `AADSTS53xxx` and `AADSTS530xxx`.
/// Every code of both ranges in the reference is a Conditional Access or security-policy block
/// (`53000`–`53011`, `530032`–`530035`), and Microsoft documents further ones of the same series
/// outside that table (for example `AADSTS530003`, "your device is required to be managed to
/// access this resource", in its Intune and Conditional Access troubleshooting articles); the range
/// covers them and codes added later.
pub(crate) fn is_conditional_access_series(code: u32) -> bool {
    (53_000..=53_999).contains(&code) || (530_000..=530_999).contains(&code)
}

/// The class of one code, if it has one.
pub(crate) fn classify(code: u32) -> Option<Class> {
    if CANCELLED.contains(&code) {
        Some(Class::Cancelled)
    } else if ADMIN_CONSENT.contains(&code) {
        Some(Class::AdminConsent)
    } else if POLICY.contains(&code) || is_conditional_access_series(code) {
        Some(Class::Policy)
    } else if MISCONFIGURED.contains(&code) {
        Some(Class::Misconfigured)
    } else if SIGN_IN_AGAIN.contains(&code) {
        Some(Class::SignInAgain)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn every_listed_code_has_its_class() {
        for (codes, class) in [
            (CANCELLED, Class::Cancelled),
            (ADMIN_CONSENT, Class::AdminConsent),
            (POLICY, Class::Policy),
            (MISCONFIGURED, Class::Misconfigured),
            (SIGN_IN_AGAIN, Class::SignInAgain),
        ] {
            for code in codes {
                assert_eq!(classify(*code), Some(class), "AADSTS{code}");
            }
        }
    }

    #[test]
    fn no_code_is_listed_twice() {
        let mut seen = HashSet::new();
        for code in CANCELLED
            .iter()
            .chain(ADMIN_CONSENT)
            .chain(POLICY)
            .chain(MISCONFIGURED)
            .chain(SIGN_IN_AGAIN)
        {
            assert!(seen.insert(code), "AADSTS{code} is in two lists");
        }
    }

    #[test]
    fn the_conditional_access_series_is_a_policy_block() {
        for code in [53_000, 53_009, 53_999, 530_000, 530_003, 530_999] {
            assert!(is_conditional_access_series(code), "AADSTS{code}");
            assert_eq!(classify(code), Some(Class::Policy), "AADSTS{code}");
        }
        for code in [52_999, 54_000, 529_999, 531_000, 5_300_000, 5300] {
            assert!(!is_conditional_access_series(code), "AADSTS{code}");
        }
    }

    #[test]
    fn codes_about_the_account_itself_are_left_as_they_are() {
        // A disabled or locked account, a wrong password, a user who is not in the tenant, a
        // redeemed code, a PKCE mismatch, a throttled tenant: shown with their details.
        for code in [
            50057,
            50053,
            50126,
            50034,
            50020,
            54005,
            501481,
            90055,
            0,
            u32::MAX,
        ] {
            assert_eq!(classify(code), None, "AADSTS{code}");
        }
    }
}
