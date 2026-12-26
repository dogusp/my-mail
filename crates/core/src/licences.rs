//! The licences of my-mail and of everything it is made with, for the page that shows them. The packages
//! are listed by the build script (`build.rs`).

/// Something my-mail is made with, and its licence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Licence {
    /// Its name.
    pub name: &'static str,
    /// Its version; empty where the build does not know it.
    pub version: &'static str,
    /// Its licence as an SPDX expression, or `Public domain`.
    pub licence: &'static str,
    /// The whole text.
    pub text: &'static str,
}

const FONTS: &str = include_str!("../../../app/resources/fonts/LICENCE.txt");

/// What is not a Rust package; my-mail itself is the first.
const OTHERS: &[Licence] = &[
    Licence {
        name: "my-mail",
        version: env!("CARGO_PKG_VERSION"),
        licence: "GPL-3.0-or-later",
        text: include_str!("../../../LICENSE"),
    },
    Licence {
        name: "Mozilla's list of trusted roots for mail",
        version: "",
        licence: "MPL-2.0",
        text: concat!(
            "Its source, as it is and with what my-mail leaves out: \
             https://github.com/dogusp/my-mail/tree/main/crates/trust/roots, made from Mozilla's NSS \
             (https://github.com/mozilla/nss), ",
            include_str!("../../trust/roots/SOURCE"),
            "\n\n",
            include_str!("../../trust/roots/LICENSE-MPL-2.0.txt"),
        ),
    },
    Licence {
        name: "OpenSSL",
        version: "",
        licence: "Apache-2.0",
        text: include_str!("../licences/OpenSSL.txt"),
    },
    Licence {
        name: "Qt",
        version: "",
        licence: "LGPL-3.0-only",
        text: include_str!("../licences/LGPL-3.0-only.txt"),
    },
    Licence {
        name: "Qt WebEngine",
        version: "",
        licence: "LGPL-3.0-only AND LGPL-2.1-or-later AND BSD-3-Clause",
        text: concat!(
            "Qt WebEngine contains Chromium, and with it the work of many others. All of their licences: \
             https://doc.qt.io/qt-6/qtwebengine-licensing.html\n\n\n",
            include_str!("../licences/LGPL-3.0-only.txt"),
            "\n\n\n",
            include_str!("../licences/LGPL-2.1-or-later.txt"),
            "\n\n\n",
            include_str!("../licences/Chromium.txt"),
        ),
    },
    Licence {
        name: "Rust's standard library",
        version: "",
        licence: "MIT OR Apache-2.0",
        text: concat!(
            include_str!("../licences/Rust.txt"),
            "\n\n\n",
            // The Apache licence, whose text names nobody.
            include_str!("../licences/OpenSSL.txt"),
        ),
    },
    Licence {
        name: "SQLite",
        version: "",
        licence: "Public domain",
        text: include_str!("../licences/SQLite.txt"),
    },
    Licence {
        name: "Thunderbird's list of mail servers",
        version: "",
        licence: "MPL-2.0",
        text: concat!(
            "Its source, as it is in my-mail: \
             https://github.com/dogusp/my-mail/tree/main/crates/discover/table, made from \
             https://github.com/thunderbird/autoconfig, commit ",
            include_str!("../../discover/table/COMMIT"),
            "\n\n",
            include_str!("../../discover/table/LICENSE-MPL-2.0.txt"),
        ),
    },
    Licence {
        name: "Ubuntu Sans",
        version: "",
        licence: "Ubuntu-font-1.0",
        text: FONTS,
    },
    Licence {
        name: "Ubuntu Sans Mono",
        version: "",
        licence: "Ubuntu-font-1.0",
        text: FONTS,
    },
    Licence {
        name: "Unicode CLDR",
        version: "",
        licence: "Unicode-3.0",
        text: include_str!("../licences/CLDR.txt"),
    },
];

/// The packages linked into the application, by their names.
const PACKAGES: &[Licence] = include!(concat!(env!("OUT_DIR"), "/licences.rs"));

static ALL: [Licence; OTHERS.len() + PACKAGES.len()] = {
    let mut all = [OTHERS[0]; OTHERS.len() + PACKAGES.len()];
    let mut at = 0;
    while at < OTHERS.len() {
        all[at] = OTHERS[at];
        at += 1;
    }
    while at < all.len() {
        all[at] = PACKAGES[at - OTHERS.len()];
        at += 1;
    }
    all
};

/// my-mail's own licence, then those of everything it is made with.
#[must_use]
pub fn licences() -> &'static [Licence] {
    &ALL
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_that_is_linked_has_its_licence_and_its_text() {
        let all = licences();
        assert_eq!(
            (all[0].name, all[0].licence),
            ("my-mail", "GPL-3.0-or-later")
        );
        for own in all {
            assert!(!own.licence.is_empty(), "{}", own.name);
            assert!(own.text.trim().len() > 100, "{}", own.name);
        }
        let of = |name: &str| all.iter().find(|own| own.name == name);
        assert!(
            of("tokio")
                .unwrap()
                .text
                .contains("Permission is hereby granted")
        );
        assert!(of("cxx-qt").unwrap().text.contains("KDAB"));
        assert!(of("rusqlite").is_some_and(|own| !own.version.is_empty()));
        // What the programs beside my-mail are made with.
        assert!(
            of("sequoia-openpgp")
                .unwrap()
                .text
                .starts_with("The source code of sequoia-openpgp is at https://")
        );
        assert!(of("OpenSSL").unwrap().text.contains("Apache License"));
        for (name, source) in [
            (
                "Thunderbird's list of mail servers",
                "thunderbird/autoconfig, commit 713ec",
            ),
            ("Mozilla's list of trusted roots for mail", "NSS_3_135_RTM"),
        ] {
            let own = of(name).unwrap();
            assert!(
                own.text.contains(source) && own.text.contains("Mozilla Public License"),
                "{name}"
            );
        }
        assert!(
            of("Rust's standard library")
                .unwrap()
                .text
                .contains("Permission is hereby granted")
        );
        for beside in ["openssl", "postcard"] {
            assert!(of(beside).is_some(), "{beside}");
        }
        // Only what this system's build has.
        assert_eq!(of("landlock").is_some(), cfg!(target_os = "linux"));
        // Neither the tests' tools, nor what runs in the compiler, nor our own crates.
        for not_linked in ["wiremock", "proptest", "serde_derive", "my-mail-store"] {
            assert_eq!(of(not_linked), None);
        }
    }
}
