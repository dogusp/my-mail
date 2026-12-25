//! Messages that are files (`.eml`), as a start is told of them: by a `file:` address, as the system gives it to the
//! running application, or by a path on the command line.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use url::Url;

/// What a start is handed over with for this argument, when it names a file with a message: the file's address, whole, as the
/// running my-mail has another working directory. `None` for anything else.
///
/// Whether a message is in it is found out when it is read. An address is taken whatever the name, as the system chose my-mail
/// for the file; a path must end in `.eml`, as arguments of other kinds look like paths.
#[must_use]
pub fn file_link(argument: &OsStr) -> Option<String> {
    if let Some(path) = argument.to_str().and_then(path_of) {
        return Url::from_file_path(path).ok().map(Into::into);
    }
    let path = Path::new(argument);
    let is_mail = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("eml"));
    if !is_mail || argument.as_encoded_bytes().starts_with(b"-") {
        return None;
    }
    let path = std::path::absolute(path).ok()?;
    Url::from_file_path(path).ok().map(Into::into)
}

/// The file a link leads to; `None` when it leads elsewhere, also to a file of another computer.
pub(super) fn path_of(link: &str) -> Option<PathBuf> {
    let url = Url::parse(link).ok().filter(|url| url.scheme() == "file")?;
    if url.host_str().is_some_and(|host| host != "localhost") {
        return None;
    }
    url.to_file_path().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_files_with_messages_are_taken() {
        let folder = std::env::current_dir().unwrap();
        let there = |name: &str| String::from(Url::from_file_path(folder.join(name)).unwrap());
        let link = |argument: &str| file_link(OsStr::new(argument));
        assert_eq!(link("offer 2014.eml"), Some(there("offer 2014.eml")));
        assert_eq!(link("OFFER.EML"), Some(there("OFFER.EML")));
        let whole = folder.join("a%20b.eml");
        let address = link(whole.to_str().unwrap()).unwrap();
        assert_eq!(
            path_of(&address),
            Some(whole),
            "the sign is part of the name"
        );
        assert_eq!(link(&there("message")), Some(there("message")));
        for other in [
            "-x.eml",
            "wayland",
            "notes.txt",
            ".eml",
            "mailto:a@example.com",
            "",
        ] {
            assert_eq!(link(other), None, "{other}");
        }
    }

    #[test]
    fn nothing_of_another_computer_is_opened() {
        for other in [
            "file://server.example.com/share/offer.eml",
            "https://example.com/offer.eml",
            "mailto:a@example.com",
            "offer.eml",
        ] {
            assert_eq!(path_of(other), None, "{other}");
        }
    }
}
