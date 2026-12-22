//! The system's file chooser, through the freedesktop `FileChooser` portal
//! (`org.freedesktop.portal.FileChooser`): where an attachment is saved, and which files are
//! attached. Inside Flatpak the portal
//! gives access to exactly what the user chose, and to nothing else.

use std::collections::HashMap;
use std::fmt;
use std::path::PathBuf;

use my_mail_model::SafeFileName;
use zbus::{OwnedObjectPath, OwnedVariant, Variant};

use crate::accounts::portal::{Asking, BrowserError};
use crate::accounts::{Bus, ParentWindow};

#[zbus::proxy(
    interface = "org.freedesktop.portal.FileChooser",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
trait FileChooser {
    /// Asks for a file, or with the option `directory` for a folder.
    fn open_file(
        &self,
        parent_window: &str,
        title: &str,
        options: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;

    /// Asks where a file is to be saved; the chooser itself asks before one is replaced.
    fn save_file(
        &self,
        parent_window: &str,
        title: &str,
        options: HashMap<&str, Variant<'_>>,
    ) -> zbus::Result<OwnedObjectPath>;
}

/// What the user is to choose.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FileChoice {
    /// Where to save one file, first proposed under this name.
    SaveAs(SafeFileName),
    /// A folder to save several files in.
    SaveIn,
    /// Files to attach, any number of them.
    Open {
        /// Only pictures, for the text.
        pictures: bool,
    },
}

impl fmt::Debug for FileChoice {
    /// Without the name.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SaveAs(_) => "SaveAs",
            Self::SaveIn => "SaveIn",
            Self::Open { .. } => "Open",
        })
    }
}

/// What came of it.
#[derive(Clone, PartialEq, Eq)]
pub enum Chosen {
    /// The user chose this.
    Path(PathBuf),
    /// The user chose these, to be attached; at least one.
    Files(Vec<PathBuf>),
    /// The user chose nothing.
    Cancelled,
    /// There is no file chooser, or it failed.
    Failed,
}

impl fmt::Debug for Chosen {
    /// Without the path.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Path(_) => "Path",
            Self::Files(_) => "Files",
            Self::Cancelled => "Cancelled",
            Self::Failed => "Failed",
        })
    }
}

/// Lets the user choose, and waits for it as long as it takes.
pub(crate) async fn choose(bus: &Bus, choice: &FileChoice, window: &ParentWindow) -> Chosen {
    match ask(bus, choice, window).await {
        Ok(results) => {
            let mut paths = paths_of(&results);
            let chosen = match choice {
                FileChoice::Open { .. } if !paths.is_empty() => Some(Chosen::Files(paths)),
                FileChoice::Open { .. } => None,
                FileChoice::SaveAs(_) | FileChoice::SaveIn => {
                    paths.drain(..).next().map(Chosen::Path)
                }
            };
            chosen.unwrap_or_else(|| {
                tracing::warn!("the file chooser named no file on this computer");
                Chosen::Failed
            })
        }
        Err(BrowserError::Refused(1)) => Chosen::Cancelled,
        Err(error) => {
            tracing::warn!(reason = error.kind(), "the file chooser could not be used");
            Chosen::Failed
        }
    }
}

async fn ask(
    bus: &Bus,
    choice: &FileChoice,
    window: &ParentWindow,
) -> Result<HashMap<String, OwnedVariant>, BrowserError> {
    let asking = Asking::start(bus).await?;
    let portal = FileChooserProxy::new(&asking.connection).await?;
    let accept = match choice {
        FileChoice::Open { .. } => "Attach",
        FileChoice::SaveAs(_) | FileChoice::SaveIn => "Save",
    };
    let mut options = HashMap::from([asking.token(), ("accept_label", Variant::from(accept))]);
    let handle = match choice {
        FileChoice::SaveAs(name) => {
            options.insert("current_name", Variant::from(name.as_str()));
            portal
                .save_file(window.as_str(), "Save file", options)
                .await?
        }
        FileChoice::SaveIn => {
            options.insert("directory", Variant::from(true));
            portal
                .open_file(window.as_str(), "Save all files in", options)
                .await?
        }
        FileChoice::Open { pictures } => {
            options.insert("multiple", Variant::from(true));
            let title = if *pictures {
                // What every mail program shows (DESIGN §3.9).
                let types: Vec<(u32, String)> = PICTURES.map(|kind| (1, kind.to_owned())).into();
                let filters = vec![("Pictures".to_owned(), types)];
                options.insert("filters", Variant::from(filters));
                "Insert pictures"
            } else {
                "Attach files"
            };
            portal.open_file(window.as_str(), title, options).await?
        }
    };
    asking.answer(handle).await
}

/// The kinds of picture a text can show.
const PICTURES: [&str; 4] = ["image/png", "image/jpeg", "image/gif", "image/webp"];

/// The chosen `uris` that are paths on this computer.
fn paths_of(results: &HashMap<String, OwnedVariant>) -> Vec<PathBuf> {
    let uris = results.get("uris").and_then(|uris| uris.try_clone().ok());
    let uris: Vec<String> = uris
        .and_then(|uris| uris.try_into().ok())
        .unwrap_or_default();
    uris.iter()
        .filter_map(|uri| url::Url::parse(uri).ok()?.to_file_path().ok())
        .collect()
}

#[cfg(test)]
// The code zbus writes for the fake portal reads the arguments the fake leaves alone.
#[allow(clippy::used_underscore_binding)]
mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use super::*;
    use crate::accounts::network::tests::PrivateBus;
    use crate::accounts::portal::request_path;

    /// What the fake chooser answers: a code and the URIs; `None` never answers.
    type Answer = Option<(u32, Vec<&'static str>)>;

    /// What it was asked: the call, the window, the name, and whether for a folder.
    type Asked = Arc<Mutex<Vec<(&'static str, String, Option<String>, bool)>>>;

    struct FakeChooser {
        answer: Answer,
        asked: Asked,
    }

    impl FakeChooser {
        fn reply(
            &self,
            call: &'static str,
            window: String,
            options: &HashMap<String, OwnedVariant>,
            header: &zbus::message::Header<'_>,
            connection: &zbus::Connection,
        ) -> OwnedObjectPath {
            let text = |name| {
                let value = options.get(name)?.try_clone().unwrap();
                Some(String::try_from(value).unwrap())
            };
            let folder = options
                .get("directory")
                .is_some_and(|value| bool::try_from(value).unwrap());
            self.asked
                .lock()
                .unwrap()
                .push((call, window, text("current_name"), folder));
            let sender = header.sender().unwrap().to_string();
            let path = request_path(&sender, &text("handle_token").unwrap());
            if let Some((code, uris)) = self.answer.clone() {
                let (connection, path) = (connection.clone(), path.clone());
                tokio::spawn(async move {
                    let mut results = HashMap::new();
                    if !uris.is_empty() {
                        results.insert("uris", Variant::from(uris));
                    }
                    let interface = "org.freedesktop.portal.Request";
                    connection
                        .emit_signal(
                            Some(sender.as_str()),
                            path.as_str(),
                            interface,
                            "Response",
                            &(code, results),
                        )
                        .await
                        .unwrap();
                });
            }
            OwnedObjectPath::try_from(path).unwrap()
        }
    }

    #[zbus::interface(name = "org.freedesktop.portal.FileChooser")]
    // zbus hands D-Bus arguments over by value.
    #[allow(clippy::needless_pass_by_value)]
    impl FakeChooser {
        fn save_file(
            &self,
            window: String,
            _title: String,
            options: HashMap<String, OwnedVariant>,
            #[zbus(header)] header: zbus::message::Header<'_>,
            #[zbus(connection)] connection: &zbus::Connection,
        ) -> OwnedObjectPath {
            self.reply("save", window, &options, &header, connection)
        }

        fn open_file(
            &self,
            window: String,
            _title: String,
            options: HashMap<String, OwnedVariant>,
            #[zbus(header)] header: zbus::message::Header<'_>,
            #[zbus(connection)] connection: &zbus::Connection,
        ) -> OwnedObjectPath {
            self.reply("open", window, &options, &header, connection)
        }
    }

    async fn serve(bus: &PrivateBus, answer: Answer) -> (zbus::Connection, Asked) {
        let asked = Asked::default();
        let chooser = FakeChooser {
            answer,
            asked: Arc::clone(&asked),
        };
        let serving = zbus::connection::Builder::address(bus.address.as_str())
            .name("org.freedesktop.portal.Desktop")
            .serve_at("/org/freedesktop/portal/desktop", chooser)
            .build()
            .await
            .unwrap();
        (serving, asked)
    }

    fn plan() -> FileChoice {
        FileChoice::SaveAs(SafeFileName::new("plan 1.pdf"))
    }

    #[tokio::test]
    async fn the_portal_is_asked_and_its_answer_told() {
        let path = |path: &str| Chosen::Path(PathBuf::from(path));
        for (choice, answer, chosen) in [
            (
                plan(),
                (0, vec!["file:///home/someone/plan%201.pdf"]),
                path("/home/someone/plan 1.pdf"),
            ),
            (
                FileChoice::SaveIn,
                (0, vec!["file:///home/someone/Files"]),
                path("/home/someone/Files"),
            ),
            (plan(), (1, Vec::new()), Chosen::Cancelled),
            (plan(), (2, Vec::new()), Chosen::Failed),
            (
                FileChoice::Open { pictures: false },
                (0, vec!["file:///home/someone/a%20b.txt", "file:///tmp/c"]),
                Chosen::Files(vec!["/home/someone/a b.txt".into(), "/tmp/c".into()]),
            ),
            (
                FileChoice::Open { pictures: true },
                (0, vec!["file:///tmp/c.png", "https://example.com/x"]),
                Chosen::Files(vec!["/tmp/c.png".into()]),
            ),
            (
                FileChoice::Open { pictures: false },
                (0, vec!["https://example.com/x"]),
                Chosen::Failed,
            ),
            (
                FileChoice::Open { pictures: false },
                (1, Vec::new()),
                Chosen::Cancelled,
            ),
            // Nothing that can be written to.
            (plan(), (0, Vec::new()), Chosen::Failed),
            (plan(), (0, vec!["https://example.com/x"]), Chosen::Failed),
            (plan(), (0, vec!["no uri"]), Chosen::Failed),
        ] {
            let bus = PrivateBus::start();
            let (_serving, asked) = serve(&bus, Some(answer)).await;
            let on = Bus::Address(bus.address.clone());
            assert_eq!(choose(&on, &choice, &ParentWindow::x11(26)).await, chosen);
            let window = "x11:1a".to_owned();
            let expected = match choice {
                FileChoice::SaveAs(name) => ("save", window, Some(name.as_str().to_owned()), false),
                FileChoice::SaveIn => ("open", window, None, true),
                FileChoice::Open { .. } => ("open", window, None, false),
            };
            assert_eq!(*asked.lock().unwrap(), [expected]);
        }
    }

    #[tokio::test]
    async fn without_a_portal_it_fails() {
        let bus = PrivateBus::start();
        let on = Bus::Address(bus.address.clone());
        assert_eq!(
            choose(&on, &FileChoice::SaveIn, &ParentWindow::none()).await,
            Chosen::Failed
        );
    }

    #[test]
    fn an_open_chooser_does_not_hold_the_core_up() {
        use crate::driver::{Handler as _, MailCore};
        use crate::event::EventSink;

        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let bus = PrivateBus::start();
            let (_serving, asked) = serve(&bus, None).await;
            let mut core = MailCore::default().with_portal(Bus::Address(bus.address.clone()));
            let (sink, mut events) = tokio::sync::mpsc::unbounded_channel();
            let sink = EventSink::new(sink);
            let command = crate::Command::ChooseFile {
                request: 1,
                choice: plan(),
                window: ParentWindow::none(),
            };
            let work = tokio::spawn(core.handle(command, &sink).unwrap());
            while asked.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            assert!(!work.is_finished());
            drop(core.shutdown());
            tokio::time::timeout(Duration::from_secs(10), work)
                .await
                .unwrap()
                .unwrap();
            assert!(events.try_recv().is_err(), "nobody is told");
        });
    }

    #[test]
    fn debug_names_no_file() {
        assert_eq!(format!("{:?}", plan()), "SaveAs");
        assert_eq!(format!("{:?}", FileChoice::SaveIn), "SaveIn");
        assert_eq!(format!("{:?}", FileChoice::Open { pictures: true }), "Open");
        assert_eq!(format!("{:?}", Chosen::Path("/secret".into())), "Path");
        assert_eq!(
            format!("{:?}", Chosen::Files(vec!["/secret".into()])),
            "Files"
        );
    }
}
