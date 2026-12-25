//! The keys of a Mac (DESIGN §4.7), where they are others than on Linux and Windows. They are written in Qt's way, in which
//! `Ctrl` is ⌘ and `Meta` is ⌃ there; [`signs`] writes them as a Mac does.

use super::CommandId;

/// The keys of this command on a Mac; `None` where they are the same as everywhere.
pub(super) const fn keys(id: CommandId) -> Option<&'static [&'static str]> {
    use CommandId as C;
    Some(match id {
        C::Archive => &["Meta+E"],
        C::Delete => &["Backspace", "Delete"],
        C::DeleteForever => &["Shift+Backspace", "Shift+Delete"],
        C::Move => &["Ctrl+Shift+M"],
        C::Snooze => &["Ctrl+Shift+H"],
        C::ToggleFlag => &["Ctrl+Shift+L"],
        C::MarkRead => &["Ctrl+T"],
        C::MarkUnread => &["Ctrl+Shift+T"],
        C::NewMail => &["Ctrl+N"],
        // Apple has these two itself. The menu bar has the commands, and each place its ⌘N.
        C::NewEvent | C::NewContact => &[],
        C::Forward => &["Ctrl+J"],
        C::Search => &["Ctrl+Alt+F"],
        C::NextMessage => &["Meta+]"],
        C::PreviousMessage => &["Meta+["],
        C::NextTab => &["Meta+Tab"],
        C::PreviousTab => &["Meta+Shift+Tab"],
        C::NewFolder => &["Ctrl+Shift+N"],
        C::ToggleFolders => &["Ctrl+Meta+S"],
        // The menu bar has it all.
        C::MainMenu => &[],
        C::SyncNow => &["Ctrl+Meta+K"],
        // ⌘? opens the Help menu.
        C::Shortcuts => &["?"],
        _ => return None,
    })
}

/// `keys` as a Mac writes them: "⇧⌘M" for "Ctrl+Shift+M", in Apple's order ⌃⌥⇧⌘. Two of them, and what is no key, stay
/// as they are: "⌘+ / ⌘-".
#[must_use]
pub fn signs(keys: &str) -> String {
    keys.split(" / ").map(sign).collect::<Vec<_>>().join(" / ")
}

fn sign(keys: &str) -> String {
    let (mut control, mut option, mut shift, mut command) = ("", "", "", "");
    let mut key = keys;
    // The key itself can be a plus.
    while let Some((modifier, rest)) = key.split_once('+').filter(|(_, rest)| !rest.is_empty()) {
        match modifier {
            "Meta" => control = "⌃",
            "Alt" => option = "⌥",
            "Shift" => shift = "⇧",
            "Ctrl" => command = "⌘",
            _ => break,
        }
        key = rest;
    }
    let key = match key {
        "Backspace" => "⌫",
        "Delete" => "⌦",
        "Return" | "Enter" => "↩",
        "Tab" => "⇥",
        "Up" => "↑",
        "Down" => "↓",
        "Left" => "←",
        "Right" => "→",
        "PgUp" => "⇞",
        "PgDown" => "⇟",
        "-" => "−",
        key => key,
    };
    format!("{control}{option}{shift}{command}{key}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_written_with_apples_signs_in_apples_order() {
        for (keys, written) in [
            ("Ctrl+Shift+M", "⇧⌘M"),
            ("Ctrl+Alt+F", "⌥⌘F"),
            ("Ctrl+Meta+S", "⌃⌘S"),
            ("Ctrl+Alt+Shift+V", "⌥⇧⌘V"),
            ("Meta+[", "⌃["),
            ("Meta+Tab", "⌃⇥"),
            ("Backspace", "⌫"),
            ("Shift+Backspace", "⇧⌫"),
            ("Ctrl++", "⌘+"),
            ("Ctrl++ / Ctrl+-", "⌘+ / ⌘−"),
            ("Ctrl+Return", "⌘↩"),
            ("Ctrl+\\", "⌘\\"),
            ("F2", "F2"),
            ("?", "?"),
            ("Esc", "Esc"),
            ("+", "+"),
            ("", ""),
            ("Up / Down", "↑ / ↓"),
        ] {
            assert_eq!(signs(keys), written, "{keys}");
        }
    }
}
