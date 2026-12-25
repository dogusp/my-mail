//! Linux: the freedesktop `FileChooser` portal (`org.freedesktop.portal.FileChooser`). Inside Flatpak it gives access to
//! exactly what the user chose, and to nothing else.

use std::collections::HashMap;
use std::path::PathBuf;

use zbus::{OwnedObjectPath, OwnedVariant, Variant};

use super::{Chosen, FileChoice, OLD_MAIL, endings, title};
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

/// Lets the user choose, and waits for it as long as it takes.
pub(crate) async fn choose(bus: &Bus, choice: &FileChoice, window: &ParentWindow) -> Chosen {
    match ask(bus, choice, window).await {
        Ok(results) => {
            let mut paths = paths_of(&results);
            let chosen = match choice {
                FileChoice::Open { .. } | FileChoice::OldMail => {
                    (!paths.is_empty()).then_some(Chosen::Files(paths))
                }
                FileChoice::SaveAs(_)
                | FileChoice::SaveIn
                | FileChoice::Key { .. }
                | FileChoice::GoogleClient
                | FileChoice::OldMailFolder
                | FileChoice::MailFolder => paths.drain(..).next().map(Chosen::Path),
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
        FileChoice::Key { .. } => "Open",
        FileChoice::SaveAs(_) | FileChoice::SaveIn => "Save",
        FileChoice::GoogleClient
        | FileChoice::OldMail
        | FileChoice::OldMailFolder
        | FileChoice::MailFolder => "Choose",
    };
    let mut options = HashMap::from([asking.token(), ("accept_label", Variant::from(accept))]);
    let handle = match choice {
        FileChoice::SaveAs(name) => {
            options.insert("current_name", Variant::from(name.as_str()));
            portal
                .save_file(window.as_str(), title(choice), options)
                .await?
        }
        FileChoice::SaveIn | FileChoice::OldMailFolder | FileChoice::MailFolder => {
            options.insert("directory", Variant::from(true));
            portal
                .open_file(window.as_str(), title(choice), options)
                .await?
        }
        FileChoice::Key { own } => {
            // Patterns, as not every system knows the kinds of these files. Capitals too: the pattern is taken by the letter.
            let both = |ending: &str| {
                let patterns = [ending.to_owned(), ending.to_uppercase()];
                patterns.map(|ending| (0, format!("*.{ending}")))
            };
            let types: Vec<(u32, String)> = endings(*own).into_iter().flat_map(both).collect();
            let filters = vec![("Keys and certificates".to_owned(), types)];
            options.insert("filters", Variant::from(filters));
            portal
                .open_file(window.as_str(), title(choice), options)
                .await?
        }
        FileChoice::GoogleClient => {
            let kinds = vec![(1u32, "application/json".to_owned())];
            let filters = vec![("Files from Google".to_owned(), kinds)];
            options.insert("filters", Variant::from(filters));
            portal
                .open_file(window.as_str(), title(choice), options)
                .await?
        }
        FileChoice::Open { pictures } => {
            options.insert("multiple", Variant::from(true));
            if *pictures {
                // What every mail program shows (DESIGN §3.9).
                let types: Vec<(u32, String)> = PICTURES.map(|kind| (1, kind.to_owned())).into();
                let filters = vec![("Pictures".to_owned(), types)];
                options.insert("filters", Variant::from(filters));
            }
            portal
                .open_file(window.as_str(), title(choice), options)
                .await?
        }
        FileChoice::OldMail => {
            options.insert("multiple", Variant::from(true));
            let names: Vec<(u32, String)> =
                OLD_MAIL.iter().map(|ending| (0, ends_in(ending))).collect();
            let filters = vec![
                ("Mail files".to_owned(), names),
                ("All files".to_owned(), vec![(0, "*".to_owned())]),
            ];
            options.insert("filters", Variant::from(filters));
            portal
                .open_file(window.as_str(), title(choice), options)
                .await?
        }
    };
    asking.answer(handle).await
}

/// A pattern for the names that end in `ending`, large or small letters: a portal tells them apart.
fn ends_in(ending: &str) -> String {
    let letters = ending.chars().map(|letter| {
        let (small, large) = (letter.to_ascii_lowercase(), letter.to_ascii_uppercase());
        format!("[{small}{large}]")
    });
    format!("*.{}", letters.collect::<String>())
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

    use my_mail_model::SafeFileName;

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
            (
                FileChoice::Key { own: true },
                (0, vec!["file:///home/someone/alex%20key.asc"]),
                path("/home/someone/alex key.asc"),
            ),
            (
                FileChoice::Key { own: false },
                (1, Vec::new()),
                Chosen::Cancelled,
            ),
            (
                FileChoice::GoogleClient,
                (0, vec!["file:///home/someone/client.json"]),
                path("/home/someone/client.json"),
            ),
            (
                FileChoice::OldMail,
                (0, vec!["file:///home/someone/old.pst", "file:///tmp/Inbox"]),
                Chosen::Files(vec!["/home/someone/old.pst".into(), "/tmp/Inbox".into()]),
            ),
            (FileChoice::OldMail, (0, Vec::new()), Chosen::Failed),
            (
                FileChoice::OldMailFolder,
                (0, vec!["file:///tmp/Mail"]),
                path("/tmp/Mail"),
            ),
            (
                FileChoice::MailFolder,
                (0, vec!["file:///home/someone/Documents"]),
                path("/home/someone/Documents"),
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
                FileChoice::SaveIn | FileChoice::OldMailFolder | FileChoice::MailFolder => {
                    ("open", window, None, true)
                }
                FileChoice::Open { .. }
                | FileChoice::Key { .. }
                | FileChoice::GoogleClient
                | FileChoice::OldMail => ("open", window, None, false),
            };
            assert_eq!(*asked.lock().unwrap(), [expected]);
        }
    }

    #[test]
    fn endings_are_found_in_large_and_small_letters() {
        assert_eq!(ends_in("pst"), "*.[pP][sS][tT]");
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
}
