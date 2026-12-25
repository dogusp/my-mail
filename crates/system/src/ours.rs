//! What my-mail makes in its folders, by name, so that all of it can be found again: whoever removes my-mail with everything
//! on Windows deletes by these names and nothing else (`app/src/uninstall.rs`).
//!
//! There is no second list. Whoever makes something there names it with [`ours!`](crate::ours) and takes its path from
//! that name.

use std::path::Path;

/// Whether something that nobody can bring back is in a folder ([`Kind::Precious`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Precious {
    /// There is nothing.
    None,
    /// It could not be found out.
    Unknown,
    /// There is.
    There,
}

/// One thing my-mail makes in a folder of its own.
#[derive(Debug, Clone, Copy)]
pub struct Ours {
    /// Its name in the folder.
    pub name: &'static str,
    /// What it is.
    pub kind: Kind,
}

/// What can be deleted with the name.
#[derive(Debug, Clone, Copy)]
pub enum Kind {
    /// A file.
    File,
    /// A folder, and what is in it, at any depth, with a name this knows. The user may have put something beside it.
    Folder(fn(&str) -> bool),
    /// The same, but nobody can bring back what is in it. It goes only if the user was told so and said yes, or if this says that there is
    /// nothing of the kind.
    Precious(fn(&str) -> bool, fn(&Path) -> Precious),
    /// A folder with all that is in it: what can go at any time.
    Everything,
}

/// Whether it is the name of something in a folder on every system, and nothing that leads elsewhere.
#[must_use]
pub const fn is_name(name: &str) -> bool {
    let name = name.as_bytes();
    let mut at = 0;
    while at < name.len() {
        let plain = name[at].is_ascii_alphanumeric() || matches!(name[at], b'.' | b'-' | b'_');
        if !plain {
            return false;
        }
        at += 1;
    }
    // Windows leaves a point at the end out: "..." is the folder itself, and "lock." is "lock".
    !name.is_empty() && name[name.len() - 1] != b'.'
}

/// Names what a module makes in one of my-mail's folders: an enum of it all, whose `ALL` is what a removal goes through.
///
/// ```
/// use my_mail_system::ours::Kind;
///
/// my_mail_system::ours! {
///     /// What is kept.
///     pub enum Kept {
///         /// The notes.
///         Notes = "notes.txt", Kind::File;
///     }
/// }
/// assert_eq!(Kept::ALL[0].name, Kept::Notes.name());
/// ```
///
/// What is no plain name in the folder ([`is_name`](crate::ours::is_name)) does not compile: a removal would go elsewhere by it.
///
/// ```compile_fail,E0080
/// use my_mail_system::ours::Kind;
///
/// my_mail_system::ours! {
///     pub enum Kept {
///         Above = "..", Kind::Everything;
///     }
/// }
/// ```
#[macro_export]
macro_rules! ours {
    (
        $(#[$about:meta])*
        $visible:vis enum $Name:ident {
            $($(#[$one:meta])* $What:ident = $name:literal, $kind:expr;)+
        }
    ) => {
        const _: () = {
            $(assert!($crate::ours::is_name($name), "not a name in the folder");)+
        };

        $(#[$about])*
        // Some are made by others for us, SQLite and Qt, and only have to be known.
        #[allow(dead_code)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        $visible enum $Name {
            $($(#[$one])* $What,)+
        }

        #[allow(dead_code)]
        impl $Name {
            /// All of it.
            $visible const ALL: &[$crate::ours::Ours] = &[
                $($crate::ours::Ours { name: $name, kind: $kind },)+
            ];

            /// Its name in the folder.
            $visible const fn name(self) -> &'static str {
                match self {
                    $(Self::$What => $name,)+
                }
            }

            /// Its path below `folder`.
            $visible fn below(self, folder: &::std::path::Path) -> ::std::path::PathBuf {
                folder.join(self.name())
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::is_name;

    #[test]
    fn only_a_plain_name_is_one() {
        for name in [
            "mail.db-wal",
            "QtWebEngine",
            "state.json.new",
            ".tmp",
            "a_b",
            "..a",
        ] {
            assert!(is_name(name), "{name}");
        }
        for name in [
            "", ".", "..", "...", "lock.", "/", "a/b", "../a", "a\\b", "C:", "a:b", "a b", " ",
            "a\0", "*", "?", "\u{e9}",
        ] {
            assert!(!is_name(name), "{name:?}");
        }
    }
}
