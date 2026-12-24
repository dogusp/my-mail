//! The words of Settings → About (DESIGN §3.21). Plain Rust, tested without Qt.

use my_mail_core::{AppPage, Licence, Package, REPOSITORY, VERSION};

use super::reading_view::{Notice, Offer};

/// "Version 1.0.0 · Flatpak": how this copy was installed; the version alone for one built from the source code.
pub(crate) fn version(package: Option<Package>) -> String {
    let package = package.map_or_else(String::new, |package| format!(" · {}", package.name()));
    format!("Version {VERSION}{package}")
}

/// The address of the source without "https://".
pub(crate) fn source() -> &'static str {
    REPOSITORY.strip_prefix("https://").unwrap_or(REPOSITORY)
}

/// "Qt, SQLite, Ubuntu Sans and 214 Rust libraries".
pub(crate) fn made_with(licences: &[Licence]) -> String {
    // Of what is not a Rust package only my-mail itself, the first, has a version.
    let packages = licences.iter().skip(1);
    let packages = packages.filter(|own| !own.version.is_empty()).count();
    format!("Qt, SQLite, Ubuntu Sans and {packages} Rust libraries")
}

/// The browser did not open.
pub(crate) fn page_failed(page: AppPage) -> Notice {
    Notice {
        text: "Couldn't open your browser.".to_owned(),
        offer: Some(("Copy the link", Offer::Copy(page.url().to_owned()))),
        error: true,
        undoable: false,
    }
}

/// A licence as the list names it: "GPL 3 or later" for `GPL-3.0-or-later`.
pub(crate) fn licence_name(expression: &str) -> String {
    let name = |id: &str| match id {
        "GPL-3.0-or-later" => "GPL 3 or later".to_owned(),
        "LGPL-3.0-only" => "LGPL 3".to_owned(),
        "LGPL-2.1-or-later" => "LGPL 2.1 or later".to_owned(),
        "BSD-2-Clause" | "BSD-3-Clause" => "BSD".to_owned(),
        "Apache-2.0" => "Apache 2.0".to_owned(),
        "Ubuntu-font-1.0" => "Ubuntu Font Licence".to_owned(),
        "Unicode-3.0" => "Unicode 3".to_owned(),
        "MPL-2.0" => "MPL 2.0".to_owned(),
        other => other.to_owned(),
    };
    let plain = expression.replace(['(', ')'], " ").replace('/', " OR ");
    let mut names: Vec<String> = Vec::new();
    for part in plain.split(" AND ").flat_map(|part| part.split(" OR ")) {
        // An exception only allows more than its licence.
        let id = part.split(" WITH ").next().unwrap_or_default().trim();
        let name = name(id);
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(", ")
}

#[cfg(test)]
mod tests {
    use my_mail_core::licences;

    use super::*;

    #[test]
    fn the_version_says_where_it_came_from() {
        assert_eq!(version(None), format!("Version {VERSION}"));
        assert_eq!(
            version(Some(Package::Flatpak)),
            format!("Version {VERSION} · Flatpak")
        );
    }

    #[test]
    fn the_source_is_written_short() {
        assert_eq!(source(), "github.com/dogusp/my-mail");
    }

    #[test]
    fn the_libraries_are_counted() {
        let words = made_with(licences());
        let count = words
            .strip_prefix("Qt, SQLite, Ubuntu Sans and ")
            .and_then(|rest| rest.strip_suffix(" Rust libraries"))
            .and_then(|count| count.parse::<usize>().ok());
        let count = count.expect("a number");
        assert!(count > 50 && count < licences().len(), "{count}");
    }

    #[test]
    fn licences_have_short_names() {
        for (expression, name) in [
            ("GPL-3.0-or-later", "GPL 3 or later"),
            ("MIT OR Apache-2.0", "MIT, Apache 2.0"),
            ("MIT/Apache-2.0", "MIT, Apache 2.0"),
            (
                "(MIT OR Apache-2.0) AND Unicode-3.0",
                "MIT, Apache 2.0, Unicode 3",
            ),
            ("Apache-2.0 WITH LLVM-exception", "Apache 2.0"),
            ("BSD-2-Clause OR BSD-3-Clause", "BSD"),
            ("Public domain", "Public domain"),
            ("ISC", "ISC"),
        ] {
            assert_eq!(licence_name(expression), name, "{expression}");
        }
        for own in licences() {
            let name = licence_name(own.licence);
            assert!(!name.is_empty(), "{}", own.name);
            assert!(!name.contains(['(', ')']), "{name}");
            assert!(!name.contains("AND") && !name.contains(" OR"), "{name}");
        }
    }

    #[test]
    fn a_browser_that_does_not_open_leaves_the_link() {
        let notice = page_failed(AppPage::Report);
        assert!(notice.error);
        let link = AppPage::Report.url().to_owned();
        assert_eq!(notice.offer, Some(("Copy the link", Offer::Copy(link))));
    }
}
