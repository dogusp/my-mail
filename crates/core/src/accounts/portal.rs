//! Opening the sign-in page in the user's browser through the freedesktop `OpenURI` portal
//! (`org.freedesktop.portal.OpenURI`), which every desktop that follows the freedesktop standards
//! offers, inside Flatpak and outside. The app starts no process: the portal opens the user's
//! default browser, and the browser inherits nothing from my-mail (ARCHITECTURE §7).
//!
//! The portal answers through a request object: the call returns its path, and the outcome comes
//! as that object's `Response` signal (0 done, 1 the user cancelled the desktop's question, 2
//! anything else). The subscription is made before the call, at the path the portal documents
//! (`/org/freedesktop/portal/desktop/request/<sender>/<token>`), so a fast answer is never missed;
//! an older portal that returns another path is followed there.

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use futures_util::StreamExt as _;
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

use super::Bus;
use super::view::ParentWindow;

#[zbus::proxy(
    interface = "org.freedesktop.portal.OpenURI",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
trait OpenUri {
    /// Opens `uri` with the user's default handler.
    #[zbus(name = "OpenURI")]
    fn open_uri(
        &self,
        parent_window: &str,
        uri: &str,
        options: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
}

#[zbus::proxy(
    interface = "org.freedesktop.portal.Request",
    default_service = "org.freedesktop.portal.Desktop"
)]
trait Request {
    /// The request's outcome.
    #[zbus(signal)]
    fn response(&self, response: u32, results: HashMap<String, OwnedVariant>) -> zbus::Result<()>;
}

/// Why the browser could not be opened. Every one leads to state 2 ("Couldn't open your
/// browser"), where the user copies the link instead.
#[derive(Debug)]
pub(crate) enum BrowserError {
    /// No session bus, or no portal on it, or the bus failed. The D-Bus error itself is not
    /// kept: nothing shows it, and its text can name the bus's address.
    Unreachable,
    /// The portal answered that it did not open the page: 1 when the user dismissed the desktop's
    /// question, 2 for any other reason.
    Refused(u32),
    /// The portal went away before it answered.
    NoAnswer,
}

impl BrowserError {
    /// The variant's name, for the log: never the D-Bus error's text, which can name the bus's
    /// address.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Unreachable => "unreachable",
            Self::Refused(1) => "dismissed",
            Self::Refused(_) => "refused",
            Self::NoAnswer => "no answer",
        }
    }
}

impl fmt::Display for BrowserError {
    /// One sentence without the D-Bus error's text.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreachable => f.write_str("the OpenURI portal cannot be reached"),
            Self::Refused(1) => f.write_str("the question which application to use was dismissed"),
            Self::Refused(code) => write!(f, "the OpenURI portal did not open the page ({code})"),
            Self::NoAnswer => f.write_str("the OpenURI portal went away without an answer"),
        }
    }
}

impl From<zbus::Error> for BrowserError {
    fn from(_: zbus::Error) -> Self {
        Self::Unreachable
    }
}

/// A token for the portal's request path: unique in this process, letters, digits and `_` only
/// (what the portal allows).
fn handle_token() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "my_mail_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// The request path the portal documents for `sender` (a unique bus name such as `:1.42`) and
/// `token`.
fn request_path(sender: &str, token: &str) -> String {
    format!(
        "/org/freedesktop/portal/desktop/request/{}/{token}",
        sender.trim_start_matches(':').replace('.', "_")
    )
}

async fn connect(bus: &Bus) -> zbus::Result<zbus::Connection> {
    match bus {
        Bus::Session => zbus::Connection::session().await,
        Bus::Address(address) => {
            zbus::connection::Builder::address(address.as_str())
                .build()
                .await
        }
    }
}

/// Opens `url` in the user's browser for `window` and waits for the portal's answer.
pub(crate) async fn open_uri(
    bus: &Bus,
    url: &str,
    window: &ParentWindow,
) -> Result<(), BrowserError> {
    let connection = connect(bus).await?;
    let token = handle_token();
    let sender = connection
        .unique_name()
        .map(ToString::to_string)
        .ok_or(BrowserError::NoAnswer)?;
    let expected = request_path(&sender, &token);
    let request = RequestProxy::builder(&connection)
        .path(expected.clone())
        .build()
        .await?;
    let mut responses = request.receive_response().await?;

    let portal = OpenUriProxy::new(&connection).await?;
    let options = HashMap::from([("handle_token", Variant::from(token.as_str()))]);
    let handle = portal.open_uri(window.as_str(), url, options).await?;
    if handle.as_str() != expected {
        // A portal older than the request-path convention: follow the path it gave.
        let request = RequestProxy::builder(&connection)
            .path(handle)
            .build()
            .await?;
        responses = request.receive_response().await?;
    }
    let response = responses.next().await.ok_or(BrowserError::NoAnswer)?;
    match response.args()?.response {
        0 => Ok(()),
        code => Err(BrowserError::Refused(code)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_paths_follow_the_portal_convention() {
        assert_eq!(
            request_path(":1.42", "my_mail_7_0"),
            "/org/freedesktop/portal/desktop/request/1_42/my_mail_7_0"
        );
    }

    #[test]
    fn tokens_are_unique_and_use_allowed_characters() {
        let first = handle_token();
        let second = handle_token();
        assert_ne!(first, second);
        for token in [first, second] {
            assert!(
                token.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'),
                "{token}"
            );
        }
    }

    #[test]
    fn errors_say_what_happened() {
        assert_eq!(
            BrowserError::Refused(1).to_string(),
            "the question which application to use was dismissed"
        );
        assert_eq!(
            BrowserError::Refused(2).to_string(),
            "the OpenURI portal did not open the page (2)"
        );
        assert_eq!(
            BrowserError::NoAnswer.to_string(),
            "the OpenURI portal went away without an answer"
        );
        let unreachable = BrowserError::from(zbus::Error::Address("unix:path=/secret".into()));
        assert_eq!(
            unreachable.to_string(),
            "the OpenURI portal cannot be reached",
            "the D-Bus error's text is left out"
        );
    }

    #[test]
    fn kinds_name_the_variant_only() {
        let kinds = [
            BrowserError::from(zbus::Error::Address("unix:path=/secret".into())).kind(),
            BrowserError::Refused(1).kind(),
            BrowserError::Refused(2).kind(),
            BrowserError::NoAnswer.kind(),
        ];
        assert_eq!(kinds, ["unreachable", "dismissed", "refused", "no answer"]);
    }
}
