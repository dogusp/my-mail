//! Where Microsoft Graph is, and which addresses the client may send an access token to.

use std::net::IpAddr;

use url::Url;

use crate::GraphError;

/// Microsoft Graph's global service, version 1.0.
const MICROSOFT_GRAPH: &str = "https://graph.microsoft.com/v1.0/";

/// The address of Microsoft Graph: the global service by default.
///
/// Every request goes to an address under it. The links Graph hands back for the next page or
/// the next round (`@odata.nextLink`, `@odata.deltaLink`) are followed only when they are under
/// it too: the access token is never sent anywhere else.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphEndpoint {
    base: Url,
}

impl Default for GraphEndpoint {
    fn default() -> Self {
        Self::microsoft()
    }
}

impl GraphEndpoint {
    /// `https://graph.microsoft.com/v1.0/`.
    #[must_use]
    pub fn microsoft() -> Self {
        Self {
            base: Url::parse(MICROSOFT_GRAPH)
                .unwrap_or_else(|_| unreachable!("a valid constant URL")),
        }
    }

    /// Another Graph service (a national cloud, such as `https://graph.microsoft.us/v1.0/`), or,
    /// in builds with the `test-endpoints` feature (the tests' own), a fake one on this computer.
    ///
    /// # Errors
    ///
    /// [`GraphError::InvalidEndpoint`] unless the address is `https` with a host and no query,
    /// fragment or credentials. With the `test-endpoints` feature, `http` on a loopback address
    /// is accepted too; without it (every build of the app), plain `http` never is, so no
    /// configuration can send an access token over an unencrypted connection.
    pub fn at(base: Url) -> Result<Self, GraphError> {
        Self::checked(base, cfg!(feature = "test-endpoints"))
    }

    fn checked(base: Url, loopback_http: bool) -> Result<Self, GraphError> {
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
                return Err(GraphError::InvalidEndpoint(if loopback_http {
                    "the address must be https (or http on a loopback address)"
                } else {
                    "the address must be https"
                }));
            }
        }
        if base.host().is_none() {
            return Err(GraphError::InvalidEndpoint("the address has no host"));
        }
        if base.query().is_some() || base.fragment().is_some() {
            return Err(GraphError::InvalidEndpoint(
                "the address must not have a query or a fragment",
            ));
        }
        if !base.username().is_empty() || base.password().is_some() {
            return Err(GraphError::InvalidEndpoint(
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

    /// The base address, ending in `/`.
    #[must_use]
    pub fn base(&self) -> &Url {
        &self.base
    }

    /// Whether the service is on this computer (tests): then no proxy is used for it.
    pub(crate) fn is_loopback(&self) -> bool {
        self.base.scheme() == "http"
    }

    /// `{base}me/{segments…}`, each segment percent-encoded: an id from Graph is never read as
    /// a path or a query.
    pub(crate) fn me<'a>(&self, segments: impl IntoIterator<Item = &'a str>) -> Url {
        let mut url = self.base.clone();
        {
            // A base with a host always has a path that can take segments.
            let Ok(mut path) = url.path_segments_mut() else {
                unreachable!("a checked endpoint can take path segments")
            };
            path.pop_if_empty().push("me");
            for segment in segments {
                path.push(segment);
            }
        }
        url
    }

    /// `{base}$batch`.
    pub(crate) fn batch(&self) -> Url {
        let mut url = self.base.clone();
        let path = format!("{}$batch", self.base.path());
        url.set_path(&path);
        url
    }

    /// An address under the base as a request inside a batch names it: relative to the service,
    /// with its query (`/me/messages/…`).
    pub(crate) fn relative(&self, url: &Url) -> String {
        let path = url
            .path()
            .strip_prefix(self.base.path().trim_end_matches('/'))
            .unwrap_or_else(|| url.path());
        match url.query() {
            Some(query) => format!("{path}?{query}"),
            None => path.to_owned(),
        }
    }

    /// Whether a link Graph handed back may be followed with the access token: the same scheme,
    /// host and port as the base, a path under the base's, and no credentials or fragment.
    pub(crate) fn owns(&self, link: &Url) -> bool {
        link.scheme() == self.base.scheme()
            && link.host() == self.base.host()
            && link.port_or_known_default() == self.base.port_or_known_default()
            && link.username().is_empty()
            && link.password().is_none()
            && link.fragment().is_none()
            && link.path().starts_with(self.base.path())
            && !link.path()[self.base.path().len()..]
                .split('/')
                .any(|segment| segment == ".." || segment == ".")
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// What a link the token may follow must be, whatever text it came from.
    fn assert_safe(link: &Url) {
        assert_eq!(link.scheme(), "https", "{link}");
        assert_eq!(
            link.host(),
            Some(url::Host::Domain("graph.microsoft.com")),
            "{link}"
        );
        assert_eq!(link.port_or_known_default(), Some(443), "{link}");
        assert!(link.path().starts_with("/v1.0/"), "{link}");
        assert!(
            !link
                .path()
                .split('/')
                .any(|segment| segment == ".." || segment == "."),
            "{link}"
        );
        assert_eq!(link.username(), "", "{link}");
        assert_eq!(link.password(), None, "{link}");
        assert_eq!(link.fragment(), None, "{link}");
    }

    proptest! {
        #[test]
        fn only_safe_links_are_owned(
            start in prop::sample::select(vec![
                "https://graph.microsoft.com",
                "https://GRAPH.Microsoft.com:443",
                "https://graph.microsoft.com:8443",
                "http://graph.microsoft.com",
                "https://graph.microsoft.com.example",
                "https://example.com",
                "https://user@graph.microsoft.com",
                "https://user:pw@graph.microsoft.com",
                "https://graph.microsoft.com@example.com",
                "https://graph.microsoft.com\\@example.com",
                "https://graph%2emicrosoft.com",
                "https://xn--graph-microsoft-com",
                "wss://graph.microsoft.com",
                "https:graph.microsoft.com",
                "//graph.microsoft.com",
            ]),
            rest in "[/.v10a-z%2eE?#@:\\\\]{0,40}",
        ) {
            let text = format!("{start}{rest}");
            if let Ok(link) = Url::parse(&text)
                && GraphEndpoint::microsoft().owns(&link)
            {
                assert_safe(&link);
            }
        }

        #[test]
        fn any_text_owned_is_safe(text in "\\PC{0,80}") {
            if let Ok(link) = Url::parse(&text)
                && GraphEndpoint::microsoft().owns(&link)
            {
                assert_safe(&link);
            }
        }
    }

    #[test]
    fn a_batch_names_addresses_relative_to_the_service() {
        let endpoint = GraphEndpoint::microsoft();
        assert_eq!(
            endpoint.batch().as_str(),
            "https://graph.microsoft.com/v1.0/$batch"
        );
        let mut url = endpoint.me(["messages", "a/b?c=", "move"]);
        assert_eq!(endpoint.relative(&url), "/me/messages/a%2Fb%3Fc=/move");
        url.set_query(Some("$select=id"));
        assert_eq!(
            endpoint.relative(&url),
            "/me/messages/a%2Fb%3Fc=/move?$select=id"
        );
    }

    #[test]
    fn the_property_sees_owned_links() {
        // The strategies reach links that are owned, so the property is not empty.
        let link = Url::parse("https://GRAPH.Microsoft.com:443/v1.0/me/%2e%2e/x").unwrap();
        assert!(GraphEndpoint::microsoft().owns(&link));
        assert_safe(&link);
    }

    fn endpoint(text: &str) -> GraphEndpoint {
        GraphEndpoint::checked(Url::parse(text).unwrap(), true).unwrap()
    }

    #[test]
    fn microsoft_graph_is_the_default() {
        let graph = GraphEndpoint::default();
        assert_eq!(graph, GraphEndpoint::microsoft());
        assert_eq!(graph.base().as_str(), "https://graph.microsoft.com/v1.0/");
        assert!(!graph.is_loopback());
        assert_eq!(
            graph.me(["mailFolders", "delta"]).as_str(),
            "https://graph.microsoft.com/v1.0/me/mailFolders/delta"
        );
    }

    #[test]
    fn ids_are_encoded_as_one_segment() {
        let graph = GraphEndpoint::microsoft();
        assert_eq!(
            graph
                .me(["mailFolders", "AAMk/../x?y#z=", "messages", "delta"])
                .as_str(),
            "https://graph.microsoft.com/v1.0/me/mailFolders/AAMk%2F..%2Fx%3Fy%23z=/messages/delta"
        );
        // A base without a trailing slash gets one.
        let test = endpoint("http://127.0.0.1:9/v1.0");
        assert_eq!(test.base().as_str(), "http://127.0.0.1:9/v1.0/");
        assert_eq!(test.me(["x"]).as_str(), "http://127.0.0.1:9/v1.0/me/x");
        assert!(test.is_loopback());
    }

    #[test]
    fn only_https_is_accepted_and_loopback_http_only_for_tests() {
        let accepted = |text: &str, loopback_http: bool| {
            GraphEndpoint::checked(Url::parse(text).unwrap(), loopback_http).is_ok()
        };
        for loopback in [
            "http://127.0.0.1:1234/v1.0/",
            "http://[::1]:1234/",
            "http://localhost:1234",
            "http://LOCALHOST",
        ] {
            assert!(accepted(loopback, true), "{loopback}");
            assert!(!accepted(loopback, false), "{loopback}");
        }
        assert!(matches!(
            GraphEndpoint::checked(Url::parse("http://127.0.0.1").unwrap(), false),
            Err(GraphError::InvalidEndpoint("the address must be https"))
        ));
        assert!(matches!(
            GraphEndpoint::checked(Url::parse("ftp://127.0.0.1").unwrap(), true),
            Err(GraphError::InvalidEndpoint(
                "the address must be https (or http on a loopback address)"
            ))
        ));
        for loopback_http in [false, true] {
            assert!(accepted("https://graph.microsoft.us/v1.0", loopback_http));
            for bad in [
                "http://graph.microsoft.com/v1.0/",
                "http://10.0.0.1/",
                "https://graph.example/?x=1",
                "https://graph.example/#x",
                "https://user:pass@graph.example/",
                "https://user@graph.example/",
                "file:///tmp/x",
                "data:text/plain,x",
            ] {
                assert!(
                    matches!(
                        GraphEndpoint::checked(Url::parse(bad).unwrap(), loopback_http),
                        Err(GraphError::InvalidEndpoint(_))
                    ),
                    "{bad}"
                );
            }
        }
        assert_eq!(
            GraphEndpoint::at(Url::parse("http://127.0.0.1:1").unwrap()).is_ok(),
            cfg!(feature = "test-endpoints")
        );
    }

    #[test]
    fn only_links_under_the_base_are_followed() {
        let graph = GraphEndpoint::microsoft();
        let owns = |text: &str| graph.owns(&Url::parse(text).unwrap());
        assert!(owns(
            "https://graph.microsoft.com/v1.0/me/mailFolders/delta?$skiptoken=abc"
        ));
        assert!(owns(
            "https://graph.microsoft.com/v1.0/me/mailfolders('AQMk')/messages/delta?$deltatoken=x"
        ));
        assert!(owns("https://GRAPH.microsoft.com:443/v1.0/me/x"));
        for foreign in [
            "http://graph.microsoft.com/v1.0/me/x",
            "https://graph.microsoft.com.example/v1.0/me/x",
            "https://example.com/v1.0/me/x",
            "https://graph.microsoft.com:8443/v1.0/me/x",
            "https://graph.microsoft.com/beta/me/x",
            "https://graph.microsoft.com/v1.0x/me",
            "https://user@graph.microsoft.com/v1.0/me/x",
            "https://graph.microsoft.com/v1.0/me/x#fragment",
        ] {
            assert!(!owns(foreign), "{foreign}");
        }
        // `..` is resolved by the URL parser before it reaches the check, and never escapes.
        assert!(!owns("https://graph.microsoft.com/v1.0/../beta/me"));
        let test = endpoint("http://127.0.0.1:9000/v1.0/");
        assert!(test.owns(&Url::parse("http://127.0.0.1:9000/v1.0/me/x").unwrap()));
        assert!(!test.owns(&Url::parse("http://127.0.0.1:9001/v1.0/me/x").unwrap()));
        assert!(!test.owns(&Url::parse("http://localhost:9000/v1.0/me/x").unwrap()));
    }
}
