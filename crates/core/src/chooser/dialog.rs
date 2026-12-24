//! Windows and macOS: the system's own dialogs.

use my_mail_system::chooser::{Choice, choose as ask};

use super::{Chosen, FileChoice, title};
use crate::accounts::{Bus, ParentWindow};

/// The endings of the kinds of picture a text can show.
const PICTURES: [&str; 5] = ["png", "jpg", "jpeg", "gif", "webp"];

/// Lets the user choose, and waits for it as long as it takes. The dialog finds its window itself.
pub(crate) async fn choose(bus: &Bus, choice: &FileChoice, _window: &ParentWindow) -> Chosen {
    // A bus of another address is a test's, which has no dialogs: nothing may open on the screen of whoever runs it.
    if matches!(bus, Bus::Address(_)) {
        return Chosen::Failed;
    }
    let asked = match choice {
        FileChoice::SaveAs(name) => Choice::SaveAs(name.as_str()),
        FileChoice::SaveIn => Choice::Folder,
        FileChoice::Open { pictures } => {
            Choice::Files(pictures.then_some(("Pictures", &PICTURES[..])))
        }
        FileChoice::GoogleClient => Choice::Files(Some(("Files from Google", &["json"]))),
    };
    let mut paths = ask(title(choice), asked).await;
    match choice {
        _ if paths.is_empty() => Chosen::Cancelled,
        FileChoice::Open { .. } => Chosen::Files(paths),
        FileChoice::SaveAs(_) | FileChoice::SaveIn | FileChoice::GoogleClient => {
            Chosen::Path(paths.swap_remove(0))
        }
    }
}
