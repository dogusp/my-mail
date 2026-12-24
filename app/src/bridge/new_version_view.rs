//! The words of the row about new versions in Settings → About, and of the line at the foot of the window (DESIGN §3.47).
//! Plain Rust, tested without Qt.

use my_mail_core::{Day, NewVersion, Package};

/// What the row's icon is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Sign {
    #[default]
    None,
    /// This is the newest.
    Good,
    /// It is old.
    Warning,
    /// There is a newer one: the row is a box.
    News,
}

impl Sign {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Good => "good",
            Self::Warning => "warning",
            Self::News => "news",
        }
    }
}

/// What the row shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) sign: Sign,
    pub(crate) title: String,
    pub(crate) text: String,
    /// The button that asks; empty while GitHub is asked.
    pub(crate) ask: &'static str,
    /// It is the main thing to do.
    pub(crate) urgent: bool,
    /// The button that opens the page; empty without one.
    pub(crate) page: &'static str,
}

/// The row.
#[derive(Debug, Default)]
pub(crate) struct NewVersionView {
    asking: bool,
    answer: Option<NewVersion>,
}

impl NewVersionView {
    /// The button was pressed. False when GitHub is being asked already.
    pub(crate) fn ask(&mut self) -> bool {
        self.answer = None;
        !std::mem::replace(&mut self.asking, true)
    }

    /// The user does not want to know any more. False when nobody was asked.
    pub(crate) fn cancel(&mut self) -> bool {
        std::mem::take(&mut self.asking)
    }

    /// The page was left. What was said about this moment is old when it is opened again; a newer version stays one.
    pub(crate) fn leave(&mut self) -> bool {
        if !matches!(self.answer, Some(NewVersion::Out { .. })) {
            self.answer = None;
        }
        self.cancel()
    }

    /// An answer; false when nobody waits for one.
    pub(crate) fn answered(&mut self, answer: NewVersion) -> bool {
        let waited = self.cancel();
        if waited {
            self.answer = Some(answer);
        }
        waited
    }

    /// What the row shows of this version `own`, released on `released`, `months` ago; `date` writes a day.
    pub(crate) fn face(
        &self,
        own: &str,
        released: Option<Day>,
        months: Option<u32>,
        package: Option<Package>,
        date: impl Fn(Day) -> String,
    ) -> Face {
        const AGAIN: &str = "Check again";
        const ASK: &str = "Check for a new version";
        let face = |title: String, text: &str, ask| Face {
            title,
            text: text.to_owned(),
            ask,
            ..Face::default()
        };
        if self.asking {
            return face(
                "Asking GitHub…".to_owned(),
                "It learns your internet address and nothing about you or your mail.",
                "",
            );
        }
        match &self.answer {
            None => match months {
                Some(months) if months >= OLD => Face {
                    sign: Sign::Warning,
                    urgent: true,
                    ..face(
                        format!("This version is {months} months old"),
                        "Newer ones repair security faults.",
                        ASK,
                    )
                },
                _ => face(
                    released.map_or_else(
                        || BUILT.to_owned(),
                        |day| format!("Released on {}", date(day)),
                    ),
                    "my-mail never looks for a newer version by itself.",
                    ASK,
                ),
            },
            Some(NewVersion::None) => Face {
                sign: Sign::Good,
                ..face(
                    format!("{own} is the newest version"),
                    "Checked just now.",
                    AGAIN,
                )
            },
            Some(NewVersion::Offline) => face(
                "You're offline".to_owned(),
                "Connect to the internet, then check again.",
                AGAIN,
            ),
            Some(NewVersion::NoAnswer) => Face {
                page: "Open the page",
                ..face(
                    "GitHub didn't answer".to_owned(),
                    "Try again in a moment, or look at the page yourself.",
                    "Try again",
                )
            },
            Some(NewVersion::Ahead { newest }) => face(
                format!("This version is newer than the newest one, {newest}"),
                BUILT,
                AGAIN,
            ),
            Some(NewVersion::Out { version, released }) => Face {
                sign: Sign::News,
                page: "Open its page",
                ..face(
                    match released {
                        Some(day) => {
                            format!("my-mail {version} is out, released on {}", date(*day))
                        }
                        None => format!("my-mail {version} is out"),
                    },
                    &package.map(how_to_install).unwrap_or_default(),
                    AGAIN,
                )
            },
        }
    }
}

const BUILT: &str = "It was built from the source code.";

/// The age in months at which a version is old.
const OLD: u32 = 3;

/// What is done with the file of a newer version.
fn how_to_install(package: Package) -> String {
    let file = package.file();
    let rest = match package {
        Package::Windows => {
            "open it. Your accounts and mail stay. Windows may warn again; the guide says why."
        }
        Package::MacOs => {
            "drag my-mail to Applications. macOS then has to be told once more that you trust it."
        }
        Package::Flatpak => {
            "open it with your software app. The web engine is updated by your system already."
        }
        Package::Deb | Package::Rpm | Package::AppImage => {
            "open it with your software app. Your accounts and mail stay."
        }
    };
    format!("Download the {file} there and {rest}")
}

/// "my-mail is 3 months old", at the foot of the window.
pub(crate) fn age(months: u32) -> String {
    format!("my-mail is {months} months old")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(view: &NewVersionView, months: Option<u32>) -> Face {
        let released = months.and(Day::new(2027, 1, 20));
        let date = |day: Day| format!("{:?}", day.date());
        view.face("1.0.0", released, months, Some(Package::Deb), date)
    }

    fn after(answer: NewVersion) -> Face {
        let mut view = NewVersionView::default();
        assert!(view.ask());
        assert!(view.answered(answer));
        face(&view, Some(5))
    }

    #[test]
    fn before_anybody_is_asked_it_says_how_old_it_is() {
        let view = NewVersionView::default();
        let new = face(&view, Some(2));
        assert_eq!(new.title, "Released on (2027, 1, 20)");
        assert_eq!((new.ask, new.urgent), ("Check for a new version", false));
        let old = face(&view, Some(3));
        assert_eq!(old.title, "This version is 3 months old");
        assert_eq!(old.text, "Newer ones repair security faults.");
        assert_eq!((old.sign, old.urgent, old.page), (Sign::Warning, true, ""));
        assert_eq!(
            face(&view, None).title,
            "It was built from the source code."
        );
    }

    #[test]
    fn asking_can_be_given_up_and_a_late_answer_is_none() {
        let mut view = NewVersionView::default();
        assert!(!view.cancel(), "nobody is asked");
        assert!(view.ask());
        assert!(!view.ask(), "once is enough");
        let asking = face(&view, Some(0));
        assert_eq!((asking.title.as_str(), asking.ask), ("Asking GitHub…", ""));
        assert!(view.cancel());
        assert!(!view.answered(NewVersion::None));
        assert!(face(&view, Some(0)).title.starts_with("Released on"));
    }

    #[test]
    fn each_answer_has_its_words_and_a_way_on() {
        let newest = after(NewVersion::None);
        assert_eq!(newest.title, "1.0.0 is the newest version");
        assert_eq!((newest.sign, newest.ask), (Sign::Good, "Check again"));
        assert_eq!(after(NewVersion::Offline).title, "You're offline");
        let failed = after(NewVersion::NoAnswer);
        assert_eq!((failed.page, failed.ask), ("Open the page", "Try again"));
        let newest = "0.9.0".to_owned();
        let ahead = after(NewVersion::Ahead { newest });
        assert_eq!(
            ahead.title,
            "This version is newer than the newest one, 0.9.0"
        );
        let out = |released| {
            let version = "1.1.0".to_owned();
            after(NewVersion::Out { version, released })
        };
        let dated = out(Day::new(2027, 2, 14));
        assert_eq!(
            dated.title,
            "my-mail 1.1.0 is out, released on (2027, 2, 14)"
        );
        assert_eq!((dated.sign, dated.page), (Sign::News, "Open its page"));
        assert_eq!(out(None).title, "my-mail 1.1.0 is out");
    }

    #[test]
    fn leaving_the_page_forgets_all_but_a_newer_version() {
        let mut view = NewVersionView::default();
        view.ask();
        assert!(view.leave(), "GitHub's answer is not wanted any more");
        view.ask();
        view.answered(NewVersion::None);
        assert!(!view.leave());
        assert!(face(&view, Some(0)).title.starts_with("Released on"));
        view.ask();
        let version = "1.1.0".to_owned();
        view.answered(NewVersion::Out {
            version,
            released: None,
        });
        view.leave();
        assert_eq!(face(&view, Some(0)).title, "my-mail 1.1.0 is out");
    }

    #[test]
    fn every_package_has_its_sentence() {
        for (package, start) in [
            (Package::Windows, "Download the .exe there and open it. "),
            (
                Package::MacOs,
                "Download the .dmg there and drag my-mail to Applications. ",
            ),
            (
                Package::Flatpak,
                "Download the .flatpak there and open it with your software app. The web engine",
            ),
            (
                Package::Deb,
                "Download the .deb there and open it with your software app. Your accounts",
            ),
            (
                Package::Rpm,
                "Download the .rpm there and open it with your software app. Your accounts",
            ),
            (
                Package::AppImage,
                "Download the .AppImage there and open it",
            ),
        ] {
            let sentence = how_to_install(package);
            assert!(sentence.starts_with(start), "{sentence}");
            assert!(sentence.ends_with('.'));
        }
        assert_eq!(age(3), "my-mail is 3 months old");
    }
}
