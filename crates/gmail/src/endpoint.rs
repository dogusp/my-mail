//! Where the Gmail API is, and which addresses the client may use.

use std::net::IpAddr;

use url::Url;

use crate::error::GmailError;

/// The Gmail API (`rootUrl` of its discovery document).
const GOOGLE: &str = "https://gmail.googleapis.com/";
/// Where Google's own examples of an upload session lead
/// (<https://developers.google.com/workspace/gmail/api/guides/uploads>).
const GOOGLE_UPLOADS: &str = "https://www.googleapis.com/";

/// Why an address cannot be the base of a service.
pub(crate) fn checked_base(mut base: Url, loopback_http: bool) -> Result<Url, &'static str> {
    let loopback = match base.host() {
        Some(url::Host::Ipv4(ip)) => IpAddr::V4(ip).is_loopback(),
        Some(url::Host::Ipv6(ip)) => IpAddr::V6(ip).is_loopback(),
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        None => return Err("the address has no host"),
    };
    match base.scheme() {
        "https" => {}
        "http" if loopback_http && loopback => {}
        _ => return Err("the address must be https"),
    }
    if base.query().is_some() || base.fragment().is_some() {
        return Err("the address must not have a query or a fragment");
    }
    if !base.username().is_empty() || base.password().is_some() {
        return Err("the address must not carry credentials");
    }
    if !base.path().ends_with('/') {
        let path = format!("{}/", base.path());
        base.set_path(&path);
    }
    Ok(base)
}

/// `segments` under `base`, each percent-encoded: an id from Google is never read as a path or a
/// query.
pub(crate) fn under<'a>(base: &Url, segments: impl IntoIterator<Item = &'a str>) -> Url {
    let mut url = base.clone();
    {
        // A base with a host always has a path that can take segments.
        let Ok(mut path) = url.path_segments_mut() else {
            unreachable!("a checked address can take path segments")
        };
        path.pop_if_empty().extend(segments);
    }
    url
}

/// The address of the Gmail API: Google's by default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GmailEndpoint {
    base: Url,
}

impl Default for GmailEndpoint {
    fn default() -> Self {
        Self::google()
    }
}

impl GmailEndpoint {
    /// `https://gmail.googleapis.com/`.
    #[must_use]
    pub fn google() -> Self {
        Self {
            base: Url::parse(GOOGLE).unwrap_or_else(|_| unreachable!("a valid constant URL")),
        }
    }

    /// Another address, for the tests: with the `test-endpoints` feature a fake Gmail on this
    /// computer over plain `http`; without it (every build of the app) only `https`, so no
    /// configuration can send an access token over an unencrypted connection.
    ///
    /// # Errors
    ///
    /// [`GmailError::InvalidEndpoint`] for any other address, and for one with a query, a fragment
    /// or credentials.
    pub fn at(base: Url) -> Result<Self, GmailError> {
        checked_base(base, cfg!(feature = "test-endpoints"))
            .map(|base| Self { base })
            .map_err(GmailError::InvalidEndpoint)
    }

    /// Whether the service is on this computer (tests): then no proxy is used for it.
    pub(crate) fn is_loopback(&self) -> bool {
        self.base.scheme() == "http"
    }

    /// `{base}gmail/v1/users/me/{segments…}`.
    pub(crate) fn me<'a>(&self, segments: impl IntoIterator<Item = &'a str>) -> Url {
        under(
            &self.base,
            ["gmail", "v1", "users", "me"].into_iter().chain(segments),
        )
    }

    /// `{base}upload/gmail/v1/users/me/{segments…}?uploadType=resumable`.
    pub(crate) fn upload<'a>(&self, segments: impl IntoIterator<Item = &'a str>) -> Url {
        let start = ["upload", "gmail", "v1", "users", "me"];
        let mut url = under(&self.base, start.into_iter().chain(segments));
        url.query_pairs_mut().append_pair("uploadType", "resumable");
        url
    }

    /// `{base}batch/gmail/v1` (<https://developers.google.com/workspace/gmail/api/guides/batch>:
    /// "The default path is `/batch/api_name/api_version`").
    pub(crate) fn batch(&self) -> Url {
        under(&self.base, ["batch", "gmail", "v1"])
    }

    /// An address of [`GmailEndpoint::me`] as a request inside a batch names it: "only the path
    /// portion of the URL".
    pub(crate) fn path_in_batch(url: &Url) -> String {
        match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_owned(),
        }
    }

    /// Whether an upload session's address (the `Location` of an answer) is Google's: the message
    /// is sent nowhere else.
    pub(crate) fn owns_upload(&self, link: &Url) -> bool {
        let google = || Url::parse(GOOGLE_UPLOADS).ok();
        [
            Some(self.base.clone()),
            google().filter(|_| *self == Self::google()),
        ]
        .into_iter()
        .flatten()
        .any(|base| {
            link.origin() == base.origin()
                && link.username().is_empty()
                && link.password().is_none()
                && link.fragment().is_none()
                && ["upload/gmail/v1/", "resumable/upload/gmail/v1/"]
                    .iter()
                    .any(|path| {
                        link.path()
                            .strip_prefix(base.path())
                            .is_some_and(|rest| rest.starts_with(path))
                    })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn addresses_are_built_from_encoded_segments() {
        let gmail = GmailEndpoint::default();
        assert!(!gmail.is_loopback());
        assert_eq!(
            gmail.me(["messages", "a/../b?c#d"]).as_str(),
            "https://gmail.googleapis.com/gmail/v1/users/me/messages/a%2F..%2Fb%3Fc%23d"
        );
        assert_eq!(
            gmail.upload(["drafts"]).as_str(),
            "https://gmail.googleapis.com/upload/gmail/v1/users/me/drafts?uploadType=resumable"
        );
        assert_eq!(
            gmail.batch().as_str(),
            "https://gmail.googleapis.com/batch/gmail/v1"
        );
        let mut message = gmail.me(["messages", "m"]);
        assert_eq!(
            GmailEndpoint::path_in_batch(&message),
            "/gmail/v1/users/me/messages/m"
        );
        message.set_query(Some("format=minimal"));
        assert_eq!(
            GmailEndpoint::path_in_batch(&message),
            "/gmail/v1/users/me/messages/m?format=minimal"
        );
    }

    #[test]
    fn plain_http_is_for_the_tests_alone() {
        for (text, app, tests) in [
            ("https://gmail.example/x", true, true),
            ("http://127.0.0.1:80", false, true),
            ("http://[::1]:80", false, true),
            ("http://LOCALHOST", false, true),
            ("http://gmail.googleapis.com", false, false),
            ("http://192.0.2.1", false, false),
            ("https://a.example/?q", false, false),
            ("https://a.example/#f", false, false),
            ("https://user@a.example/", false, false),
            ("https://u:p@a.example/", false, false),
            ("ftp://127.0.0.1", false, false),
            ("data:text/plain,x", false, false),
        ] {
            assert_eq!(checked_base(url(text), false).is_ok(), app, "{text}");
            assert_eq!(checked_base(url(text), true).is_ok(), tests, "{text}");
        }
        assert!(matches!(
            GmailEndpoint::at(url("http://192.0.2.1")),
            Err(GmailError::InvalidEndpoint("the address must be https"))
        ));
        let fake = GmailEndpoint::at(url("http://127.0.0.1:8080/x")).unwrap();
        assert!(fake.is_loopback());
        assert_eq!(
            fake.batch().as_str(),
            "http://127.0.0.1:8080/x/batch/gmail/v1"
        );
    }

    #[test]
    fn an_upload_session_is_only_at_google() {
        let gmail = GmailEndpoint::google();
        for good in [
            "https://gmail.googleapis.com/upload/gmail/v1/users/me/drafts?upload_id=x",
            "https://www.googleapis.com/upload/gmail/v1/users/me/drafts?upload_id=x",
            "https://gmail.googleapis.com/resumable/upload/gmail/v1/users/me/drafts?upload_id=x",
        ] {
            assert!(gmail.owns_upload(&url(good)), "{good}");
        }
        for bad in [
            "http://gmail.googleapis.com/upload/gmail/v1/x",
            "https://gmail.googleapis.com.example/upload/gmail/v1/x",
            "https://gmail.googleapis.com:444/upload/gmail/v1/x",
            "https://user@gmail.googleapis.com/upload/gmail/v1/x",
            "https://gmail.googleapis.com/upload/gmail/v1/x#y",
            "https://gmail.googleapis.com/upload/gmail/v1/../../../other",
            "https://gmail.googleapis.com/upload/drive/v3/x",
            "https://storage.googleapis.com/upload/gmail/v1/x",
        ] {
            assert!(!gmail.owns_upload(&url(bad)), "{bad}");
        }
        let fake = GmailEndpoint::at(url("http://127.0.0.1:8080")).unwrap();
        assert!(fake.owns_upload(&url("http://127.0.0.1:8080/upload/gmail/v1/x")));
        assert!(!fake.owns_upload(&url("https://www.googleapis.com/upload/gmail/v1/x")));
    }
}
