//! File names that come from a message, made safe to save under.

use std::fmt;

use icu_normalizer::ComposingNormalizerBorrowed;

use crate::text::{is_blank, is_default_ignorable};

/// The longest file name made, in bytes. Linux file systems take 255; the rest is left for what
/// saving adds to a name (" (2)" when the file exists, a temporary suffix while it is written).
pub const MAX_FILE_NAME_LEN: usize = 200;
/// The longest extension kept whole when a name is cut, in bytes, without its dot: more than those of programs
/// have (`searchconnector-ms`), as a file must not lose what tells that it is one.
const MAX_EXTENSION_LEN: usize = 32;
/// The name of a file whose own name leaves nothing to use.
const UNNAMED: &str = "attachment";
/// Names that mean a device on Windows, with any extension: a file called so cannot be made, opened or
/// deleted there. They are harmless on Linux and macOS, but a USB stick or a share made there may be read
/// elsewhere. The digits written above the line count as digits.
const DEVICE_NAMES: &[&str] = &[
    "con", "prn", "aux", "nul", "com0", "com1", "com2", "com3", "com4", "com5", "com6", "com7",
    "com8", "com9", "lpt0", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    "com¹", "com²", "com³", "lpt¹", "lpt²", "lpt³", "conin$", "conout$", "clock$",
];

/// One file's name, safe to join to a folder the user chose.
///
/// A message names its attachments as it likes, so the name is made here from whatever it says:
///
/// - it is one component: `/` and `\` become `_`, and it is never empty, `.` or `..`;
/// - it is not hidden (no leading dot) and cannot be read as an option by a command (no leading
///   `-`);
/// - it holds no control and no invisible character, the bidirectional ones among them, so the
///   extension shown is the real one (`gpj.exe` cannot be drawn as `exe.jpg`), and runs of white
///   space, which could push the extension out of sight, are one space;
/// - the characters FAT and NTFS refuse (`< > : " | ? *`) become `_`, and a device name (`CON`,
///   `nul.txt`) gets a `_` in front;
/// - its letters are written in one way (Unicode's NFC): macOS writes `é` as two characters and others as
///   one, and the same name should be the same text;
/// - it is at most [`MAX_FILE_NAME_LEN`] bytes, cut before the extension, not through it.
///
/// It says nothing about whether the file is safe to open. `Debug` does not show the name: it is
/// the message's content.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct SafeFileName(String);

impl SafeFileName {
    /// The safe form of the name a message gives a file; `attachment` when nothing of it is left.
    #[must_use]
    pub fn new(untrusted: &str) -> Self {
        Self(cut(guarded(clean(untrusted)), ""))
    }

    /// The safe form of `untrusted` with `extension` (without its dot) at its end, added unless it
    /// is there already in any case. For what has a title and no file name, such as an attached
    /// message saved as `.eml`.
    #[must_use]
    pub fn with_extension(untrusted: &str, extension: &str) -> Self {
        let extension: String = extension
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .take(MAX_EXTENSION_LEN)
            .collect();
        let name = Self::new(untrusted);
        if extension.is_empty()
            || name
                .extension()
                .is_some_and(|known| known.eq_ignore_ascii_case(&extension))
        {
            return name;
        }
        Self(cut(guarded(clean(untrusted)), &format!(".{extension}")))
    }

    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// What follows the last dot, as written; `None` without a dot or with nothing after it.
    #[must_use]
    pub fn extension(&self) -> Option<&str> {
        extension_of(&self.0)
    }
}

impl fmt::Debug for SafeFileName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SafeFileName([redacted])")
    }
}

impl AsRef<std::path::Path> for SafeFileName {
    fn as_ref(&self) -> &std::path::Path {
        std::path::Path::new(&self.0)
    }
}

fn extension_of(name: &str) -> Option<&str> {
    name.rsplit_once('.')
        .map(|(_, extension)| extension)
        .filter(|extension| !extension.is_empty())
}

/// Replaces and removes characters, and trims the ends.
fn clean(untrusted: &str) -> String {
    let mut name = String::new();
    let mut pending_space = false;
    // Longer than any name kept; the end of the text is where the extension is, so a very long
    // name keeps its start and its end.
    for character in shortened(untrusted) {
        if is_default_ignorable(character) {
            continue;
        }
        if is_blank(character) || character.is_control() {
            pending_space = !name.is_empty();
            continue;
        }
        if pending_space {
            name.push(' ');
            pending_space = false;
        }
        name.push(match character {
            '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            other => other,
        });
    }
    let name = name.trim_start_matches(['.', ' ']);
    // FAT and NTFS drop trailing dots and spaces, which would make two names one.
    let name = name.trim_end_matches(['.', ' ']);
    ComposingNormalizerBorrowed::new_nfc()
        .normalize(name)
        .into_owned()
}

/// The characters of `text`, without the middle of one far longer than a file name.
fn shortened(text: &str) -> impl Iterator<Item = char> + '_ {
    const KEPT: usize = 4 * 1024;
    let (start, end) = if text.len() <= 2 * KEPT {
        (text, "")
    } else {
        (
            &text[..text.floor_char_boundary(KEPT)],
            &text[text.ceil_char_boundary(text.len() - KEPT)..],
        )
    };
    start.chars().chain(end.chars())
}

/// A cleaned name that is not empty, an option or a device.
fn guarded(name: String) -> String {
    if name.is_empty() {
        return UNNAMED.to_owned();
    }
    let stem = name.split('.').next().unwrap_or_default().trim_end();
    if name.starts_with('-')
        || DEVICE_NAMES
            .iter()
            .any(|dev| stem.eq_ignore_ascii_case(dev))
    {
        return format!("_{name}");
    }
    name
}

/// Adds `suffix` and cuts the name so that both fit; without a suffix, the name's own extension is
/// kept when it is of a usual length.
fn cut(name: String, suffix: &str) -> String {
    if name.len() + suffix.len() <= MAX_FILE_NAME_LEN {
        return name + suffix;
    }
    let (stem, suffix) = if suffix.is_empty() {
        match extension_of(&name) {
            Some(extension) if extension.len() <= MAX_EXTENSION_LEN => {
                name.split_at(name.len() - extension.len() - 1)
            }
            _ => (name.as_str(), ""),
        }
    } else {
        (name.as_str(), suffix)
    };
    let stem = &stem[..stem.floor_char_boundary(MAX_FILE_NAME_LEN - suffix.len())];
    format!("{}{suffix}", stem.trim_end_matches(['.', ' ']))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn safe(name: &str) -> String {
        SafeFileName::new(name).as_str().to_owned()
    }

    #[test]
    fn ordinary_names_stay_as_they_are() {
        for name in [
            "notes-tuesday.pdf",
            "Q1 planning (final).docx",
            "résumé.odt",
            "決算報告.xlsx",
            "archive.tar.gz",
            "README",
            "a_b.c-d",
        ] {
            assert_eq!(safe(name), name);
        }
    }

    #[test]
    fn a_name_is_never_a_path() {
        assert_eq!(safe("../../etc/passwd"), "_.._etc_passwd");
        assert_eq!(safe("/etc/passwd"), "_etc_passwd");
        assert_eq!(safe("C:\\Users\\x\\a.txt"), "C__Users_x_a.txt");
        for nothing in ["", ".", "..", "...", " . ", "\u{202E}", "\0\n\t", ". . ."] {
            assert_eq!(safe(nothing), "attachment", "{nothing:?}");
        }
    }

    #[test]
    fn a_name_is_not_hidden_an_option_or_a_device() {
        let blanks = "\u{2800}".repeat(100);
        assert_eq!(
            safe(&format!("invoice.pdf{blanks}.exe")),
            "invoice.pdf .exe"
        );
        assert_eq!(safe(".bashrc"), "bashrc");
        assert_eq!(safe("-rf"), "_-rf");
        assert_eq!(safe("CON"), "_CON");
        assert_eq!(safe("nul.txt"), "_nul.txt");
        assert_eq!(safe("aux .txt"), "_aux .txt");
        assert_eq!(safe("console.txt"), "console.txt");
        assert_eq!(safe("COM¹.txt"), "_COM¹.txt");
        assert_eq!(safe("lpt³"), "_lpt³");
        assert_eq!(safe("CONIN$"), "_CONIN$");
        assert_eq!(safe("conout$ .txt"), "_conout$ .txt");
        assert_eq!(safe("clock$"), "_clock$");
        assert_eq!(safe("com¹x"), "com¹x");
        assert_eq!(safe("a.txt:hidden.exe"), "a.txt_hidden.exe");
        assert_eq!(safe("a<b>c:d\"e|f?g*h"), "a_b_c_d_e_f_g_h");
    }

    #[test]
    fn a_letter_is_written_in_one_way() {
        assert_eq!(safe("cafe\u{301}.pdf"), "caf\u{e9}.pdf");
        // Also when something invisible stood between the letter and its accent.
        assert_eq!(safe("cafe\u{200b}\u{301}.pdf"), "caf\u{e9}.pdf");
        // The Kelvin sign is a K.
        assert_eq!(safe("\u{212a}.txt"), "K.txt");
    }

    #[test]
    fn the_extension_shown_is_the_real_one() {
        assert_eq!(safe("invoice\u{202E}fdp.exe"), "invoicefdp.exe");
        assert_eq!(safe("invoice.pdf\u{200B}.exe"), "invoice.pdf.exe");
        assert_eq!(
            safe(&format!("invoice.pdf{}.exe", " ".repeat(300))),
            "invoice.pdf .exe"
        );
        assert_eq!(safe("setup.exe. . "), "setup.exe");
        assert_eq!(safe("line\r\nbreak.txt"), "line break.txt");
        assert_eq!(SafeFileName::new("a.tar.GZ").extension(), Some("GZ"));
        assert_eq!(SafeFileName::new("README").extension(), None);
    }

    #[test]
    fn a_long_name_keeps_its_extension() {
        let long = safe(&format!("{}.pdf", "x".repeat(500)));
        assert_eq!(long.len(), MAX_FILE_NAME_LEN);
        assert_eq!(SafeFileName::new(&long).extension(), Some("pdf"));
        // Characters are never cut in half.
        let long = safe(&format!("{}.pdf", "é".repeat(500)));
        assert!(long.len() <= MAX_FILE_NAME_LEN && long.ends_with("é.pdf"));
        // An "extension" longer than any real one is part of the name.
        assert_eq!(
            safe(&format!("a.{}", "y".repeat(500))).len(),
            MAX_FILE_NAME_LEN
        );
        // The end of a huge name is still read.
        let huge = SafeFileName::new(&format!("{}.exe", "é".repeat(100_000)));
        assert_eq!(huge.extension(), Some("exe"));
    }

    #[test]
    fn an_extension_is_added_once() {
        let named = |name, extension| {
            SafeFileName::with_extension(name, extension)
                .as_str()
                .to_owned()
        };
        assert_eq!(named("Re: plans", "eml"), "Re_ plans.eml");
        assert_eq!(named("saved.EML", "eml"), "saved.EML");
        assert_eq!(named("v1.2", "eml"), "v1.2.eml");
        assert_eq!(named("", "ics"), "attachment.ics");
        assert_eq!(named("CON", "ics"), "_CON.ics");
        assert_eq!(named("a", "../x"), "a.x");
        assert_eq!(named("a", "/"), "a");
        let long = named(&"z".repeat(400), "eml");
        assert_eq!(long.len(), MAX_FILE_NAME_LEN);
        assert!(long.ends_with("z.eml"));
    }

    #[test]
    fn debug_hides_the_name() {
        let name = SafeFileName::new("payslip.pdf");
        assert_eq!(format!("{name:?}"), "SafeFileName([redacted])");
        let path = std::path::Path::new("/tmp").join(&name);
        assert_eq!(path, std::path::Path::new("/tmp/payslip.pdf"));
    }

    proptest! {
        #[test]
        fn any_name_is_one_safe_component(
            name in prop_oneof![any::<String>(), "[./\\\\ a-z\u{202e}-]{0,40}", "[é.x ]{150,400}"],
            extension in "[a-z./]{0,20}",
        ) {
            for safe in [SafeFileName::new(&name), SafeFileName::with_extension(&name, &extension)] {
                let text = safe.as_str();
                prop_assert!(!text.is_empty() && text.len() <= MAX_FILE_NAME_LEN);
                prop_assert!(!text.starts_with(['.', '-', ' ']) && !text.ends_with(['.', ' ']));
                prop_assert!(!text.contains(['/', '\\']));
                prop_assert!(!text.chars().any(|c| c.is_control() || is_default_ignorable(c)));
                let mut parts = std::path::Path::new(text).components();
                prop_assert!(matches!(parts.next(), Some(std::path::Component::Normal(_))));
                prop_assert!(parts.next().is_none());
                // Making a safe name safe changes nothing.
                prop_assert_eq!(SafeFileName::new(text), safe.clone());
            }
        }
    }
}
