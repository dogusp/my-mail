//! What Settings → Writing says about spelling (DESIGN §3.9), what a choice there changes, and the shape
//! of the line under a word. Plain Rust, tested without Qt.

use std::fmt::Write as _;
use std::path::Path;

use my_mail_core::{SettingChange, Settings, SpellingLanguages};
use my_mail_spell::{Choice, Languages, MOST_LANGUAGES};

use super::values::Switches;

/// The words of the first row, which leaves the choice to my-mail.
const DESKTOP: &str = "The languages of my desktop";

/// What the object shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Face {
    pub(crate) on: bool,
    pub(crate) languages: Vec<String>,
    pub(crate) marked: Switches,
    pub(crate) can_choose: Switches,
    pub(crate) chosen_text: String,
    pub(crate) note: String,
    pub(crate) warning: String,
}

/// What is known besides the settings.
#[derive(Debug, Default)]
pub(crate) struct SpellingView {
    languages: Languages,
    /// The dictionaries as the page lists them: their names, and what they are called.
    rows: Vec<(String, String)>,
    /// The desktop's languages, as they are called, that have no dictionary.
    missing: Vec<String>,
}

/// Who brings dictionaries to this computer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Installer {
    Packages,
    Flatpak,
    Windows,
    MacOs,
}

impl Installer {
    /// The one of this system.
    pub(crate) fn here() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else if Path::new("/.flatpak-info").exists() {
            Self::Flatpak
        } else {
            Self::Packages
        }
    }
}

fn language(name: &str) -> &str {
    name.split(['_', '-']).next().unwrap_or(name)
}

/// What the user chose, for the checker.
pub(crate) fn choice(settings: &Settings) -> Choice {
    Choice {
        on: settings.spelling,
        languages: settings
            .spelling_languages
            .as_ref()
            .map(|chosen| chosen.names().map(str::to_owned).collect()),
    }
}

impl SpellingView {
    /// Takes in what there is. `call` says what a dictionary's language is called, with its region
    /// or without; empty for one it does not know.
    pub(crate) fn languages(
        &mut self,
        languages: Languages,
        desktop: &[String],
        call: impl Fn(&str, bool) -> String,
    ) {
        let several = |name: &str| {
            let same = |other: &&String| language(other) == language(name);
            languages.installed.iter().filter(same).count() > 1
        };
        let called = |name: &str| {
            let words = call(name, several(name));
            if words.is_empty() {
                name.to_owned()
            } else {
                words
            }
        };
        self.rows = languages
            .installed
            .iter()
            .map(|name| (name.clone(), called(name)))
            .collect();
        self.rows.sort_by(|a, b| a.1.cmp(&b.1));
        self.missing.clear();
        for name in desktop {
            let installed = languages.installed.iter();
            let words = call(name, false);
            if !words.is_empty()
                && !self.missing.contains(&words)
                && !installed
                    .into_iter()
                    .any(|one| language(one) == language(name))
            {
                self.missing.push(words);
            }
        }
        self.languages = languages;
    }

    /// The row at `index` is chosen: the first leaves it to my-mail, another turns its language on
    /// or off.
    pub(crate) fn choose(&self, index: i32) -> Option<SettingChange> {
        let index = usize::try_from(index).ok()?;
        let Some(row) = index.checked_sub(1) else {
            return Some(SettingChange::SpellingLanguages(None));
        };
        let (name, _) = self.rows.get(row)?;
        if !self.can_choose(name) {
            return None;
        }
        let mut on: Vec<&str> = self.languages.on.iter().map(String::as_str).collect();
        if on.contains(&name.as_str()) {
            on.retain(|one| one != name);
        } else {
            on.push(name);
        }
        let on = SpellingLanguages::new(on)?;
        Some(SettingChange::SpellingLanguages(Some(on)))
    }

    /// One more, up to the most there can be; and never none, for that is the switch.
    fn can_choose(&self, name: &String) -> bool {
        let on = &self.languages.on;
        if on.contains(name) {
            on.len() > 1
        } else {
            on.len() < MOST_LANGUAGES
        }
    }

    fn called(&self, name: &str) -> &str {
        let row = self.rows.iter().find(|(one, _)| one == name);
        row.map_or("", |(_, called)| called)
    }

    pub(crate) fn face(&self, settings: &Settings, installer: Installer) -> Face {
        if self.rows.is_empty() {
            return Face {
                on: settings.spelling,
                chosen_text: "None installed".to_owned(),
                note: self.how_to_get(installer),
                ..Face::default()
            };
        }
        let rows = || self.rows.iter().map(|(name, _)| name);
        let first = std::iter::once(DESKTOP.to_owned());
        let on = |name| self.languages.on.contains(name);
        let chosen: Vec<&str> = self
            .languages
            .on
            .iter()
            .map(|name| self.called(name))
            .collect();
        let damaged: Vec<&str> = self
            .languages
            .damaged
            .iter()
            .map(|name| self.called(name))
            .collect();
        Face {
            on: settings.spelling,
            languages: first
                .chain(self.rows.iter().map(|(_, called)| called.clone()))
                .collect(),
            marked: Switches(
                std::iter::once(settings.spelling_languages.is_none())
                    .chain(rows().map(on))
                    .collect(),
            ),
            can_choose: Switches(
                std::iter::once(true)
                    .chain(rows().map(|name| self.can_choose(name)))
                    .collect(),
            ),
            chosen_text: if chosen.is_empty() {
                "None of these".to_owned()
            } else {
                chosen.join(", ")
            },
            note: if self.missing.is_empty() {
                "A word is right when one of them knows it.".to_owned()
            } else {
                self.how_to_get(installer)
            },
            warning: match damaged.as_slice() {
                [] => String::new(),
                [one] => format!("The dictionary for {one} is damaged, so it is not used."),
                all => format!(
                    "The dictionaries for {} are damaged, so they are not used.",
                    all.join(" and ")
                ),
            },
        }
    }

    /// The hint when a dictionary is missing: what, and where it comes from.
    fn how_to_get(&self, installer: Installer) -> String {
        let what = match self.missing.as_slice() {
            [] => "There is no dictionary on this computer.".to_owned(),
            missing => format!(
                "There is no dictionary for {} on this computer.",
                missing.join(" or ")
            ),
        };
        let how = match installer {
            Installer::Packages => "Your software centre has them, under “hunspell”.",
            Installer::Flatpak => "Flatpak installs those of the languages it is set to.",
            Installer::Windows => "Windows brings one with each language you add in its settings.",
            Installer::MacOs => "macOS has those of the languages in its settings, under Keyboard.",
        };
        format!("{what} {how}")
    }
}

/// The lines under words as an SVG path: a wave for each, `height` high, `length` from crest to
/// crest. `lines` has x, y (the top) and width of each.
pub(crate) fn waves(lines: &[f64], height: f64, length: f64) -> String {
    let mut path = String::new();
    if !(height > 0.0 && length > 0.0) {
        return path;
    }
    for &[x, y, width] in lines.as_chunks::<3>().0 {
        if !(x.is_finite() && y.is_finite() && width.is_finite()) || width <= 0.0 {
            continue;
        }
        // Whole waves, so that it ends where the word does.
        let waves = (width / length).round().clamp(1.0, 1000.0);
        let half = width / waves / 2.0;
        let middle = y + height / 2.0;
        // A curve of this kind goes half as far as the point that draws it.
        let _ = write!(
            path,
            "M{x:.2} {middle:.2}q{:.2} {:.2} {half:.2} 0",
            half / 2.0,
            -height
        );
        // Counted in whole numbers: at most two thousand.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        for _ in 1..(waves as usize * 2) {
            let _ = write!(path, "t{half:.2} 0");
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, region: bool) -> String {
        let words = match language(name) {
            "tr" => "Turkish",
            "en" => "English",
            "de" => "German",
            _ => return String::new(),
        };
        match name.split_once('_') {
            Some((_, place)) if region => format!("{words} ({place})"),
            _ => words.to_owned(),
        }
    }

    fn names(all: &[&str]) -> Vec<String> {
        all.iter().map(|name| (*name).to_owned()).collect()
    }

    fn view(installed: &[&str], on: &[&str], desktop: &[&str]) -> SpellingView {
        let mut view = SpellingView::default();
        let languages = Languages {
            installed: names(installed),
            on: names(on),
            damaged: Vec::new(),
        };
        view.languages(languages, &names(desktop), call);
        view
    }

    fn chosen(change: Option<SettingChange>) -> Option<Vec<String>> {
        match change? {
            SettingChange::SpellingLanguages(Some(all)) => {
                Some(all.names().map(str::to_owned).collect())
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_desktops_languages_are_on_until_one_is_chosen() {
        let view = view(
            &["en_GB", "en_US", "tr_TR", "xx"],
            &["tr_TR", "en_US"],
            &["tr_TR"],
        );
        let settings = Settings::default();
        let face = view.face(&settings, Installer::Packages);
        assert_eq!(
            face.languages,
            [DESKTOP, "English (GB)", "English (US)", "Turkish", "xx"]
        );
        assert_eq!(face.marked.0, [true, false, true, true, false]);
        assert_eq!(face.chosen_text, "Turkish, English (US)");
        assert_eq!(face.note, "A word is right when one of them knows it.");
        assert_eq!(face.warning, "");

        assert_eq!(chosen(view.choose(3)), Some(names(&["en_US"])));
        let more = view.choose(1);
        assert_eq!(chosen(more), Some(names(&["tr_TR", "en_US", "en_GB"])));
        let settings = settings.after(more.unwrap());
        assert_eq!(
            choice(&settings).languages,
            Some(names(&["tr_TR", "en_US", "en_GB"]))
        );
        assert!(!view.face(&settings, Installer::Packages).marked.0[0]);
        assert_eq!(view.choose(0), Some(SettingChange::SpellingLanguages(None)));
        for nowhere in [-1, 5, i32::MAX] {
            assert_eq!(view.choose(nowhere), None);
        }
    }

    #[test]
    fn there_is_always_one_and_never_too_many() {
        let one = view(&["en_US", "tr_TR"], &["tr_TR"], &[]);
        assert_eq!(
            one.face(&Settings::default(), Installer::Packages)
                .can_choose
                .0,
            [true, true, false]
        );
        assert_eq!(one.choose(2), None);
        let all = ["a1", "b1", "c1", "d1", "e1"];
        let full = view(&all, &all[..4], &[]);
        let can: Vec<bool> = full
            .face(&Settings::default(), Installer::Packages)
            .can_choose
            .0;
        assert_eq!(can, [true, true, true, true, true, false]);
        assert_eq!(full.choose(5), None);
        // Both sides count the same.
        let most = SpellingLanguages::new(all).unwrap().names().count();
        assert_eq!(most, MOST_LANGUAGES);
    }

    #[test]
    fn a_missing_dictionary_is_a_quiet_hint() {
        let settings = Settings::default();
        let none = view(&[], &[], &["tr_TR", "tr", "C"]).face(&settings, Installer::Packages);
        assert_eq!(none.chosen_text, "None installed");
        assert_eq!(none.languages, [""; 0]);
        assert_eq!(
            none.note,
            "There is no dictionary for Turkish on this computer. Your software centre has them, \
             under “hunspell”."
        );
        let some = view(&["en_US"], &["en_US"], &["en_US", "tr_TR", "de_DE"])
            .face(&settings, Installer::Flatpak);
        assert_eq!(
            some.note,
            "There is no dictionary for Turkish or German on this computer. Flatpak installs those \
             of the languages it is set to."
        );
        for (installer, how) in [
            (
                Installer::Windows,
                "Windows brings one with each language you add in its settings.",
            ),
            (
                Installer::MacOs,
                "macOS has those of the languages in its settings, under Keyboard.",
            ),
        ] {
            let missing = view(&[], &[], &["tr_TR"]);
            let what = "There is no dictionary for Turkish on this computer.";
            let expected = format!("{what} {how}");
            assert_eq!(missing.face(&settings, installer).note, expected);
        }
        let nothing = view(&[], &[], &[]).face(&settings, Installer::Packages);
        assert!(
            nothing
                .note
                .starts_with("There is no dictionary on this computer.")
        );
    }

    #[test]
    fn a_damaged_dictionary_is_said() {
        let mut view = view(&["en_US", "tr_TR"], &["en_US", "tr_TR"], &[]);
        view.languages.damaged = names(&["tr_TR"]);
        let face = view.face(&Settings::default(), Installer::Packages);
        assert_eq!(
            face.warning,
            "The dictionary for Turkish is damaged, so it is not used."
        );
        view.languages.damaged = names(&["en_US", "tr_TR"]);
        let face = view.face(&Settings::default(), Installer::Packages);
        assert_eq!(
            face.warning,
            "The dictionaries for English and Turkish are damaged, so they are not used."
        );
    }

    #[test]
    fn switched_off_the_choice_stays() {
        let view = view(&["en_US", "tr_TR"], &["tr_TR"], &[]);
        let settings = Settings::default().after(SettingChange::Spelling(false));
        let face = view.face(&settings, Installer::Packages);
        assert!(!face.on && !choice(&settings).on);
        assert_eq!(face.chosen_text, "Turkish");
    }

    #[test]
    fn a_chosen_language_that_was_uninstalled_is_not_shown_as_on() {
        let view = view(&["en_US"], &[], &[]);
        let gone = SettingChange::SpellingLanguages(SpellingLanguages::new(["tr_TR"]));
        let face = view.face(&Settings::default().after(gone), Installer::Packages);
        assert_eq!(face.chosen_text, "None of these");
        assert_eq!(face.can_choose.0, [true, true]);
    }

    #[test]
    fn a_wave_ends_where_its_word_does() {
        assert_eq!(
            waves(&[10.0, 20.0, 8.0], 2.0, 4.0),
            "M10.00 21.00q1.00 -2.00 2.00 0t2.00 0t2.00 0t2.00 0"
        );
        // Too short for a whole one: one all the same.
        assert_eq!(
            waves(&[0.0, 0.0, 1.0], 2.0, 4.0),
            "M0.00 1.00q0.25 -2.00 0.50 0t0.50 0"
        );
        for nothing in [
            &[1.0, 2.0][..],
            &[0.0, 0.0, 0.0],
            &[0.0, f64::NAN, 4.0],
            &[],
        ] {
            assert_eq!(waves(nothing, 2.0, 4.0), "");
        }
        assert_eq!(waves(&[0.0, 0.0, 9.0], 2.0, 0.0), "");
    }
}
