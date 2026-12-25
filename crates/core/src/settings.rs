//! User preferences the core owns: the theme choice of this run, and the settings that are kept
//! between runs ([`values`]) in a file of the user's ([`file`]).

mod calendar;
mod file;
mod spelling;
mod values;

use std::fmt;
use std::path::Path;
use std::str::FromStr;

use tokio::sync::{mpsc, oneshot, watch};

pub use calendar::{CalendarChange, CalendarSettings, REMINDERS, ZoneName};
pub(crate) use file::InSettings;
pub use file::default_settings_directory;
pub use spelling::SpellingLanguages;
pub use values::{
    AccentPreference, AfterRemoving, ContactSort, Density, KeepOffline, MarkRead, MotionPreference,
    NotificationContent, SettingChange, Settings, TEXT_SIZE_STEP, TEXT_SIZES, WindowSize,
};

use crate::driver::Work;

/// The settings of a running core: what they are now, and the way to the task that keeps them.
#[derive(Debug, Default)]
pub(crate) struct Keeper {
    /// What they are now, for the parts of the core that follow them.
    current: watch::Sender<Settings>,
    /// `None` when they are not kept.
    file: Option<mpsc::UnboundedSender<file::Input>>,
}

impl Keeper {
    /// Reads the settings in `directory`; the work, if any, keeps them there. It blocks on the
    /// disk.
    pub(crate) fn open(directory: Option<&Path>) -> (Self, Option<Work>) {
        let Some(directory) = directory else {
            return (Self::default(), None);
        };
        let file = file::SettingsFile::open(directory);
        let (inputs, receiver) = mpsc::unbounded_channel();
        let keeper = Self {
            current: watch::Sender::new(file.settings()),
            file: Some(inputs),
        };
        (keeper, Some(Box::pin(file::keep(file, receiver))))
    }

    pub(crate) fn current(&self) -> Settings {
        *self.current.borrow()
    }

    /// Follows them.
    pub(crate) fn follow(&self) -> watch::Receiver<Settings> {
        self.current.subscribe()
    }

    /// Makes one change; the settings after it, unless they are the same.
    pub(crate) fn change(&mut self, change: SettingChange) -> Option<Settings> {
        let before = self.current();
        let after = before.after(change);
        if after == before {
            return None;
        }
        self.current.send_replace(after);
        if let Some(file) = &self.file
            && file.send(file::Input::Save(after)).is_err()
        {
            tracing::error!("the settings are not kept any more: their task has stopped");
        }
        Some(after)
    }

    /// Writes what is not written yet.
    pub(crate) fn stop(&self) -> Option<Work> {
        let (reply, done) = oneshot::channel();
        self.file.as_ref()?.send(file::Input::Stop(reply)).ok()?;
        Some(Box::pin(async move {
            let _ = done.await;
        }))
    }
}

/// Which colour theme the interface uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ThemePreference {
    /// Follow the desktop's light or dark preference (the freedesktop colour-scheme setting).
    #[default]
    System,
    /// Always light.
    Light,
    /// Always dark.
    Dark,
}

impl ThemePreference {
    /// Every preference, in the order a settings screen lists them.
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    /// The stable name used on the command line, in the environment and by the interface.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

impl fmt::Display for ThemePreference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The text was not one of `system`, `light` or `dark`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown theme {0:?}: expected one of system, light, dark")]
pub struct ParseThemePreferenceError(pub String);

impl FromStr for ThemePreference {
    type Err = ParseThemePreferenceError;

    /// Parses `system`, `light` or `dark`, ignoring case and surrounding whitespace.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let wanted = text.trim();
        Self::ALL
            .into_iter()
            .find(|preference| preference.as_str().eq_ignore_ascii_case(wanted))
            .ok_or_else(|| ParseThemePreferenceError(text.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_follows_the_system() {
        assert_eq!(ThemePreference::default(), ThemePreference::System);
    }

    #[test]
    fn every_name_round_trips() {
        for preference in ThemePreference::ALL {
            assert_eq!(preference.as_str().parse(), Ok(preference));
            assert_eq!(preference.to_string(), preference.as_str());
        }
    }

    #[test]
    fn parsing_ignores_case_and_surrounding_whitespace() {
        assert_eq!("DARK".parse(), Ok(ThemePreference::Dark));
        assert_eq!(" Light\n".parse(), Ok(ThemePreference::Light));
        assert_eq!("\tSyStEm ".parse(), Ok(ThemePreference::System));
    }

    #[test]
    fn unknown_names_are_rejected_with_the_original_text() {
        for bad in ["", " ", "dim", "darkk", "light dark", "ダーク", "dark\0"] {
            let error = bad.parse::<ThemePreference>().unwrap_err();
            assert_eq!(error, ParseThemePreferenceError(bad.to_owned()));
            assert!(
                error
                    .to_string()
                    .contains("expected one of system, light, dark")
            );
        }
    }

    #[test]
    fn names_are_distinct_lowercase_and_listed_once() {
        let names: Vec<&str> = ThemePreference::ALL.iter().map(|p| p.as_str()).collect();
        assert_eq!(names, ["system", "light", "dark"]);
        for name in names {
            assert_eq!(name, name.to_ascii_lowercase());
        }
    }

    #[test]
    fn unicode_whitespace_around_a_name_is_ignored() {
        assert_eq!("\u{a0}dark\u{3000}".parse(), Ok(ThemePreference::Dark));
    }

    #[test]
    fn lookalike_letters_are_not_accepted() {
        // Kelvin sign, dotless i, full-width letters, a zero-width space inside or around.
        for bad in [
            "dar\u{212A}",
            "l\u{131}ght",
            "\u{ff24}\u{ff21}\u{ff32}\u{ff2b}",
            "\u{200b}dark",
            "da\u{200b}rk",
            "s y s t e m",
        ] {
            assert_eq!(
                bad.parse::<ThemePreference>(),
                Err(ParseThemePreferenceError(bad.to_owned())),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn the_error_quotes_the_text_escaped() {
        let error = "a\"b\n".parse::<ThemePreference>().unwrap_err();
        assert_eq!(
            error.to_string(),
            "unknown theme \"a\\\"b\\n\": expected one of system, light, dark"
        );
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::*;

        fn preference() -> impl Strategy<Value = ThemePreference> {
            proptest::sample::select(ThemePreference::ALL.to_vec())
        }

        fn ascii_whitespace() -> impl Strategy<Value = String> {
            proptest::collection::vec(proptest::sample::select(vec![' ', '\t', '\n', '\r']), 0..4)
                .prop_map(|chars| chars.into_iter().collect())
        }

        /// A preference's name with each letter's case chosen at random, padded with whitespace.
        fn spelled() -> impl Strategy<Value = (ThemePreference, String)> {
            (
                preference(),
                any::<u64>(),
                ascii_whitespace(),
                ascii_whitespace(),
            )
                .prop_map(|(preference, cases, before, after)| {
                    let name: String = preference
                        .as_str()
                        .chars()
                        .enumerate()
                        .map(|(i, c)| {
                            if cases >> i & 1 == 1 {
                                c.to_ascii_uppercase()
                            } else {
                                c
                            }
                        })
                        .collect();
                    (preference, format!("{before}{name}{after}"))
                })
        }

        /// Any text, and texts close to a name, where mistakes would hide.
        fn text() -> impl Strategy<Value = String> {
            prop_oneof![
                any::<String>(),
                "(?i)\\s{0,2}(system|light|dark)[a-z0-9 ]{0,2}\\s{0,2}",
                "(?i)[a-z]{0,2}(system|light|dark)",
                "(?i)(sys|lig|dar|ystem|ight|ark)",
            ]
        }

        proptest! {
            #[test]
            fn any_spelling_of_a_name_parses_to_it((preference, text) in spelled()) {
                prop_assert_eq!(text.parse::<ThemePreference>(), Ok(preference));
            }

            #[test]
            fn parsing_accepts_exactly_the_trimmed_names(text in text()) {
                let expected = ThemePreference::ALL
                    .into_iter()
                    .find(|preference| text.trim().eq_ignore_ascii_case(preference.as_str()));
                match (text.parse::<ThemePreference>(), expected) {
                    (Ok(parsed), Some(expected)) => prop_assert_eq!(parsed, expected),
                    (Err(error), None) => {
                        prop_assert_eq!(&error.0, &text);
                        prop_assert!(error.to_string().starts_with("unknown theme "));
                    }
                    (got, expected) => {
                        prop_assert!(false, "{text:?} parsed to {got:?}, expected {expected:?}");
                    }
                }
            }

            #[test]
            fn display_round_trips(preference in preference()) {
                prop_assert_eq!(preference.to_string().parse::<ThemePreference>(), Ok(preference));
            }
        }
    }
}
