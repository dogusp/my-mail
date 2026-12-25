//! Opening the sign-in page and links in the user's browser, and attachments in the user's
//! applications, through the freedesktop `OpenURI` portal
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
use std::fs::File;
use std::os::fd::{AsFd as _, BorrowedFd};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use futures_util::StreamExt as _;
use zbus::{Fd, OwnedObjectPath, OwnedVariant, Variant};

use super::super::{Bus, ParentWindow};
use super::BrowserError;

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

    /// Opens the file behind `fd` with the user's application for it.
    #[zbus(name = "OpenFile")]
    fn open_file(
        &self,
        parent_window: &str,
        fd: Fd<'_>,
        options: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;

    /// Shows the folder the file behind `fd` is in, or the folder behind `fd` itself.
    #[zbus(name = "OpenDirectory")]
    fn open_directory(
        &self,
        parent_window: &str,
        fd: Fd<'_>,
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
pub(crate) fn request_path(sender: &str, token: &str) -> String {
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

/// What the portal is to open.
enum Target<'a> {
    Uri(&'a str),
    File(BorrowedFd<'a>),
    /// The folder this file is in.
    FolderOf(BorrowedFd<'a>),
    Folder(BorrowedFd<'a>),
}

/// Opens `url` in the user's browser for `window` and waits for the portal's answer.
pub(crate) async fn open_uri(
    bus: &Bus,
    url: &str,
    window: &ParentWindow,
) -> Result<(), BrowserError> {
    open(bus, Target::Uri(url), window).await
}

/// Opens `file`, open for reading, with the user's application for it, which gets it to read only,
/// and waits for the portal's answer.
pub(crate) async fn open_file(
    bus: &Bus,
    _path: &Path,
    file: &File,
    window: &ParentWindow,
) -> Result<(), BrowserError> {
    open(bus, Target::File(file.as_fd()), window).await
}

/// Shows the folder `file`, open for reading, is in, and waits for the portal's answer.
pub(crate) async fn open_folder_of(
    bus: &Bus,
    _path: &Path,
    file: &File,
    window: &ParentWindow,
) -> Result<(), BrowserError> {
    open(bus, Target::FolderOf(file.as_fd()), window).await
}

/// Shows the folder at `path` in the user's file manager, and waits for the portal's answer.
pub(crate) async fn open_folder(
    bus: &Bus,
    path: &Path,
    window: &ParentWindow,
) -> Result<(), BrowserError> {
    // 2: as when the portal can't.
    let folder = File::open(path).map_err(|_| BrowserError::Refused(2))?;
    if !folder.metadata().is_ok_and(|about| about.is_dir()) {
        return Err(BrowserError::Refused(2));
    }
    open(bus, Target::Folder(folder.as_fd()), window).await
}

async fn open(bus: &Bus, target: Target<'_>, window: &ParentWindow) -> Result<(), BrowserError> {
    let asking = Asking::start(bus).await?;
    let portal = OpenUriProxy::new(&asking.connection).await?;
    let options = HashMap::from([asking.token()]);
    let handle = match target {
        Target::Uri(url) => portal.open_uri(window.as_str(), url, options).await?,
        Target::File(file) => {
            portal
                .open_file(window.as_str(), Fd::from(file), options)
                .await?
        }
        Target::FolderOf(file) => {
            portal
                .open_directory(window.as_str(), Fd::from(file), options)
                .await?
        }
        Target::Folder(folder) => {
            portal
                .open_directory(window.as_str(), Fd::from(folder), options)
                .await?
        }
    };
    asking.answer(handle).await.map(drop)
}

/// A request to a portal: it is listened for before the portal is called.
pub(crate) struct Asking {
    pub(crate) connection: zbus::Connection,
    token: String,
    expected: String,
    responses: ResponseStream,
}

impl Asking {
    pub(crate) async fn start(bus: &Bus) -> Result<Self, BrowserError> {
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
        let responses = request.receive_response().await?;
        Ok(Self {
            connection,
            token,
            expected,
            responses,
        })
    }

    /// The option every call to a portal takes with it.
    pub(crate) fn token(&self) -> (&'static str, Variant<'_>) {
        ("handle_token", Variant::from(self.token.as_str()))
    }

    /// Waits for the answer to the call that gave `handle`.
    pub(crate) async fn answer(
        mut self,
        handle: OwnedObjectPath,
    ) -> Result<HashMap<String, OwnedVariant>, BrowserError> {
        if handle.as_str() != self.expected {
            // A portal older than the request-path convention: follow the path it gave.
            let request = RequestProxy::builder(&self.connection)
                .path(handle)
                .build()
                .await?;
            self.responses = request.receive_response().await?;
        }
        let response = self.responses.next().await.ok_or(BrowserError::NoAnswer)?;
        let args = response.args()?;
        match args.response {
            0 => Ok(args.results),
            code => Err(BrowserError::Refused(code)),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::io::{Read as _, Seek as _, Write as _};
    use std::sync::{Arc, Mutex};

    use zbus::OwnedFd;

    use super::*;
    use crate::accounts::network::tests::PrivateBus;

    /// A fake portal for files, which reads what it is given and answers with `code`; an old one
    /// makes up its own request path.
    pub(crate) struct FakeFiles {
        code: u32,
        old: bool,
        read: Read,
    }

    /// What was asked for: `file` or `folder`, for which window, and what is in the file.
    pub(crate) type Read = Arc<Mutex<Vec<(&'static str, String, String)>>>;

    impl FakeFiles {
        /// One on `bus`, for as long as the connection is kept.
        pub(crate) async fn serve(
            bus: &PrivateBus,
            code: u32,
            old: bool,
        ) -> (zbus::Connection, Read) {
            let read = Read::default();
            let portal = Self {
                code,
                old,
                read: Arc::clone(&read),
            };
            let serving = zbus::connection::Builder::address(bus.address.as_str())
                .name("org.freedesktop.portal.Desktop")
                .serve_at("/org/freedesktop/portal/desktop", portal)
                .build()
                .await
                .unwrap();
            (serving, read)
        }

        fn take(
            &self,
            (what, parent_window, fd): (&'static str, String, OwnedFd),
            options: &HashMap<String, OwnedVariant>,
            header: &zbus::message::Header<'_>,
            connection: &zbus::Connection,
        ) -> OwnedObjectPath {
            assert!(!options.contains_key("writable"), "to read only");
            let mut bytes = Vec::new();
            let mut file = std::fs::File::from(std::os::fd::OwnedFd::from(fd));
            file.read_to_end(&mut bytes).unwrap();
            let text = String::from_utf8_lossy(&bytes).into_owned();
            self.read.lock().unwrap().push((what, parent_window, text));
            let sender = header.sender().unwrap().to_string();
            let token = options.get("handle_token").unwrap().clone();
            let path = if self.old {
                "/org/freedesktop/portal/desktop/request/old".to_owned()
            } else {
                request_path(&sender, &String::try_from(token).unwrap())
            };
            let (connection, code, answered) = (connection.clone(), self.code, path.clone());
            let late = if self.old { 300 } else { 0 };
            tokio::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_millis(late)).await;
                let results = HashMap::<String, OwnedVariant>::new();
                let (to, body) = (Some(sender.as_str()), (code, results));
                let interface = "org.freedesktop.portal.Request";
                connection
                    .emit_signal(to, answered.as_str(), interface, "Response", &body)
                    .await
                    .unwrap();
            });
            OwnedObjectPath::try_from(path).unwrap()
        }
    }

    #[zbus::interface(name = "org.freedesktop.portal.OpenURI")]
    impl FakeFiles {
        // zbus hands D-Bus arguments over by value.
        #[allow(clippy::needless_pass_by_value)]
        #[zbus(name = "OpenFile")]
        fn open_file(
            &self,
            parent_window: String,
            fd: OwnedFd,
            options: HashMap<String, OwnedVariant>,
            #[zbus(header)] header: zbus::message::Header<'_>,
            #[zbus(connection)] connection: &zbus::Connection,
        ) -> OwnedObjectPath {
            self.take(("file", parent_window, fd), &options, &header, connection)
        }

        #[allow(clippy::needless_pass_by_value)]
        #[zbus(name = "OpenDirectory")]
        fn open_directory(
            &self,
            parent_window: String,
            fd: OwnedFd,
            options: HashMap<String, OwnedVariant>,
            #[zbus(header)] header: zbus::message::Header<'_>,
            #[zbus(connection)] connection: &zbus::Connection,
        ) -> OwnedObjectPath {
            self.take(("folder", parent_window, fd), &options, &header, connection)
        }
    }

    #[tokio::test]
    async fn a_file_or_its_folder_is_handed_over_as_a_descriptor() {
        for (code, old) in [(0, false), (0, true), (1, false), (2, false)] {
            let bus = PrivateBus::start();
            let (_serving, read) = FakeFiles::serve(&bus, code, old).await;
            let mut file = tempfile::tempfile().unwrap();
            file.write_all(b"content").unwrap();
            let bus = Bus::Address(bus.address.clone());
            for what in ["file", "folder"] {
                file.rewind().unwrap();
                let (path, window) = (Path::new("unused"), ParentWindow::none());
                let answer = if what == "file" {
                    open_file(&bus, path, &file, &window).await
                } else {
                    open_folder_of(&bus, path, &file, &window).await
                };
                match answer {
                    Ok(()) => assert_eq!(code, 0),
                    Err(BrowserError::Refused(refused)) => assert_eq!(refused, code),
                    Err(other) => panic!("{other:?}"),
                }
                let asked = std::mem::take(&mut *read.lock().unwrap());
                assert_eq!(asked, [(what, String::new(), "content".to_owned())]);
            }
        }
    }

    /// A fake portal for folders, which notes the one it is given.
    struct FakeFolders(Arc<Mutex<Vec<String>>>);

    #[zbus::interface(name = "org.freedesktop.portal.OpenURI")]
    impl FakeFolders {
        // zbus hands D-Bus arguments over by value.
        #[allow(clippy::needless_pass_by_value)]
        #[zbus(name = "OpenDirectory")]
        fn open_directory(
            &self,
            parent_window: String,
            fd: OwnedFd,
            options: HashMap<String, OwnedVariant>,
            #[zbus(header)] header: zbus::message::Header<'_>,
            #[zbus(connection)] connection: &zbus::Connection,
        ) -> OwnedObjectPath {
            assert_eq!(parent_window, "");
            let folder = std::fs::File::from(std::os::fd::OwnedFd::from(fd));
            let here = std::os::fd::AsRawFd::as_raw_fd(&folder);
            let path = std::fs::read_link(format!("/proc/self/fd/{here}")).unwrap();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            self.0.lock().unwrap().push(name);
            let sender = header.sender().unwrap().to_string();
            let token = String::try_from(options.get("handle_token").unwrap().clone()).unwrap();
            let path = request_path(&sender, &token);
            let (connection, answered) = (connection.clone(), path.clone());
            tokio::spawn(async move {
                let body = (0u32, HashMap::<String, OwnedVariant>::new());
                let interface = "org.freedesktop.portal.Request";
                let to = Some(sender.as_str());
                let said =
                    connection.emit_signal(to, answered.as_str(), interface, "Response", &body);
                said.await.unwrap();
            });
            OwnedObjectPath::try_from(path).unwrap()
        }
    }

    #[tokio::test]
    async fn a_folder_is_shown_and_nothing_else() {
        let bus = PrivateBus::start();
        let shown = Arc::default();
        let _serving = zbus::connection::Builder::address(bus.address.as_str())
            .name("org.freedesktop.portal.Desktop")
            .serve_at(
                "/org/freedesktop/portal/desktop",
                FakeFolders(Arc::clone(&shown)),
            )
            .build()
            .await
            .unwrap();
        let place = tempfile::tempdir().unwrap();
        let folder = place.path().join("Personal");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(place.path().join("file"), "text").unwrap();
        let bus = Bus::Address(bus.address.clone());
        let window = ParentWindow::none();
        open_folder(&bus, &folder, &window).await.unwrap();
        for other in ["file", "gone"] {
            let refused = open_folder(&bus, &place.path().join(other), &window).await;
            assert!(matches!(refused, Err(BrowserError::Refused(2))), "{other}");
        }
        assert_eq!(*shown.lock().unwrap(), ["Personal"]);
    }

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
