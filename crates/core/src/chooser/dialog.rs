//! Windows and macOS: the system's own dialogs.

use my_mail_system::chooser::{Choice, choose as ask};

use super::{Chosen, FileChoice, OLD_MAIL, endings, title};
use crate::accounts::{Bus, ParentWindow};

/// The endings of the kinds of picture a text can show.
const PICTURES: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

/// Lets the user choose, and waits for it as long as it takes. The dialog finds its window itself.
pub(crate) async fn choose(bus: &Bus, choice: &FileChoice, _window: &ParentWindow) -> Chosen {
    // A bus of another address is a test's, which has no dialogs: nothing may open on the screen of whoever runs it.
    if matches!(bus, Bus::Address(_)) {
        return Chosen::Failed;
    }
    let keys = matches!(choice, FileChoice::Key { own: true });
    let keys = endings(keys);
    let asked = match choice {
        FileChoice::SaveAs(name) => Choice::SaveAs(name.as_str()),
        FileChoice::SaveIn | FileChoice::OldMailFolder | FileChoice::MailFolder => Choice::Folder,
        FileChoice::OldMail => Choice::FilesFirst("Mail files", &OLD_MAIL),
        FileChoice::Key { .. } => Choice::File("Keys and certificates", &keys),
        FileChoice::Open { pictures } => {
            Choice::Files(pictures.then_some(("Pictures", &PICTURES[..])))
        }
        FileChoice::GoogleClient => Choice::Files(Some(("Files from Google", &["json"]))),
    };
    let mut paths = ask(title(choice), asked).await;
    match choice {
        _ if paths.is_empty() => Chosen::Cancelled,
        FileChoice::Open { .. } | FileChoice::OldMail => Chosen::Files(paths),
        FileChoice::SaveAs(_)
        | FileChoice::SaveIn
        | FileChoice::Key { .. }
        | FileChoice::GoogleClient
        | FileChoice::OldMailFolder
        | FileChoice::MailFolder => Chosen::Path(paths.swap_remove(0)),
    }
}
