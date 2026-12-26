//! The command line and environment the application understands.
//!
//! Only our own options are read here, and nobody else reads the command line: Qt has options that load libraries, and on Windows a link
//! with a quote in it can bring arguments of its own. What isn't ours is ignored.

use std::ffi::OsString;
use std::fmt;

use my_mail_core::{ParseThemePreferenceError, Task, ThemePreference, file_link};

/// The environment variable that sets the theme when `--theme` is not given.
pub(crate) const THEME_ENV: &str = "MY_MAIL_THEME";

/// What the user asked for on the command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Invocation {
    /// Run the application.
    Run(Options),
    /// Print the usage and exit.
    Help,
    /// Print the version and exit.
    Version,
}

/// How to run the application.
#[derive(Clone, Default, PartialEq, Eq)]
pub(crate) struct Options {
    /// The colour theme: from `--theme`, else from `MY_MAIL_THEME`, else as the settings say.
    pub theme: Option<ThemePreference>,
    /// A `mailto:` link to write to, as the desktop hands it over (`Exec=my-mail %u`). It is as it
    /// came: the core reads it. Or the option of a [`Task`], or the address of a file with a message, which go the same way.
    pub link: Option<String>,
}

impl fmt::Debug for Options {
    /// Without the link, which has an address and a text.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Options")
            .field("theme", &self.theme)
            .field("has_link", &self.link.is_some())
            .finish()
    }
}

/// The command line could not be understood.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CliError {
    /// `--theme` was given without a value.
    MissingValue(&'static str),
    /// A theme was given that does not exist; `source` says where it came from.
    BadTheme {
        /// `--theme` or the environment variable's name.
        source: &'static str,
        /// What exactly was wrong.
        error: ParseThemePreferenceError,
    },
    /// An argument that is not valid Unicode where our options expect text.
    NotUnicode(&'static str),
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingValue(option) => write!(f, "{option} needs a value"),
            Self::BadTheme { source, error } => write!(f, "{source}: {error}"),
            Self::NotUnicode(option) => write!(f, "{option}: the value is not valid text"),
        }
    }
}

impl std::error::Error for CliError {}

/// The text `--help` prints.
pub(crate) fn usage() -> String {
    format!(
        "Usage: my-mail [OPTIONS] [MAILTO-LINK | FILE.eml]\n\
         \n\
         A mail client for Microsoft 365, Gmail and any other mail server. With a mailto:\n\
         link it writes a message to its address, and a message that is a file (.eml)\n\
         it shows.\n\
         \n\
         Options:\n\
         \x20 --theme <system|light|dark>  Colour theme (default: as in the settings)\n\
         \x20 --new-mail                   Write a new mail\n\
         \x20 --search                     Look for a mail\n\
         \x20 -h, --help                   Print this help and exit\n\
         \x20 -V, --version                Print the version and exit\n\
         \n\
         Environment:\n\
         \x20 {THEME_ENV}   Colour theme when --theme is not given\n\
         \n\
         Qt reads its own variables too (for example QT_QPA_PLATFORM=xcb), but not the\n\
         command line.\n"
    )
}

/// Reads our options from `args` (without the program name) and the theme variable's value.
///
/// `--help` and `--version` win over everything else, a malformed `--theme` included. A later
/// `--theme` overrides an earlier one; `--theme` overrides the environment.
///
/// # Errors
///
/// [`CliError`] when one of our options is malformed. Arguments that are not ours are ignored.
pub(crate) fn parse(
    args: impl IntoIterator<Item = OsString>,
    theme_env: Option<OsString>,
) -> Result<Invocation, CliError> {
    let mut theme_arg: Option<String> = None;
    let mut help = false;
    let mut version = false;
    let mut link: Option<String> = None;
    // The first malformed option. It is reported only after the whole line was read, so that
    // `--help` and `--version` still win.
    let mut malformed: Option<CliError> = None;

    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        if let Some(file) = file_link(&arg) {
            link.get_or_insert(file);
            continue;
        }
        let Some(text) = arg.to_str() else {
            // Not ours: ours are all plain ASCII.
            continue;
        };
        match text {
            "-h" | "--help" => help = true,
            "-V" | "--version" => version = true,
            "--theme" => {
                // An option is never taken as the value, so `--theme --help` still shows help.
                let has_value = args
                    .peek()
                    .is_some_and(|next| !next.as_encoded_bytes().starts_with(b"-"));
                if !has_value {
                    malformed.get_or_insert(CliError::MissingValue("--theme"));
                    continue;
                }
                match args.next().map(OsString::into_string) {
                    Some(Ok(value)) => theme_arg = Some(value),
                    _ => {
                        malformed.get_or_insert(CliError::NotUnicode("--theme"));
                    }
                }
            }
            _ => {
                if let Some(value) = text.strip_prefix("--theme=") {
                    theme_arg = Some(value.to_owned());
                } else if is_mail_link(text) || Task::of(text).is_some() {
                    // The desktop gives one (`%u`); of several, the first.
                    link.get_or_insert_with(|| text.to_owned());
                }
            }
        }
    }

    if help {
        return Ok(Invocation::Help);
    }
    if version {
        return Ok(Invocation::Version);
    }
    if let Some(error) = malformed {
        return Err(error);
    }

    let theme = match (theme_arg, theme_env) {
        (Some(value), _) => Some(parse_theme(&value, "--theme")?),
        (None, Some(value)) => {
            let value = value
                .into_string()
                .map_err(|_| CliError::NotUnicode(THEME_ENV))?;
            if value.trim().is_empty() {
                None
            } else {
                Some(parse_theme(&value, THEME_ENV)?)
            }
        }
        (None, None) => None,
    };
    Ok(Invocation::Run(Options { theme, link }))
}

/// Whether `text` is a `mailto:` link; a scheme's case does not matter (RFC 3986 §3.1).
fn is_mail_link(text: &str) -> bool {
    text.get(..7)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:"))
}

fn parse_theme(value: &str, source: &'static str) -> Result<ThemePreference, CliError> {
    value
        .parse()
        .map_err(|error| CliError::BadTheme { source, error })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_names::not_text_from;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    fn run(theme: impl Into<Option<ThemePreference>>) -> Invocation {
        Invocation::Run(Options {
            theme: theme.into(),
            link: None,
        })
    }

    #[test]
    fn a_mail_link_is_taken_as_it_is_and_only_the_first() {
        let line = [
            "-platform",
            "wayland",
            "MailTo:a@example.com?subject=x",
            "mailto:b",
        ];
        let Ok(Invocation::Run(options)) = parse(args(&line), None) else {
            panic!("not understood");
        };
        assert_eq!(
            options.link.as_deref(),
            Some("MailTo:a@example.com?subject=x")
        );
        assert_eq!(options.theme, None);
        let shown = format!("{options:?}");
        assert!(!shown.contains("example"), "{shown}");
        for other in ["mailt", "https://example.com/", "é€mailto:"] {
            assert_eq!(parse(args(&[other]), None), Ok(run(None)), "{other}");
        }
    }

    #[test]
    fn a_file_with_a_message_goes_where_a_link_goes() {
        let folder = std::env::current_dir().unwrap();
        for line in [
            &["offer.eml"][..],
            &["-platform", "wayland", "offer.eml", "mailto:b"],
        ] {
            let Ok(Invocation::Run(options)) = parse(args(line), None) else {
                panic!("not understood");
            };
            let link = options.link.unwrap();
            assert!(link.starts_with("file:///") && link.ends_with("/offer.eml"));
            assert_eq!(file_link(folder.join("offer.eml").as_os_str()), Some(link));
        }
        assert_eq!(parse(args(&["notes.txt"]), None), Ok(run(None)));
    }

    #[test]
    fn a_task_of_the_icons_menu_goes_where_a_link_goes() {
        for task in ["--new-mail", "--search"] {
            let Ok(Invocation::Run(options)) = parse(args(&["--theme=dark", task]), None) else {
                panic!("{task} is not understood");
            };
            assert_eq!(options.link.as_deref(), Some(task));
            assert_eq!(options.theme, Some(ThemePreference::Dark));
            assert!(usage().contains(task), "{task}");
        }
        assert_eq!(parse(args(&["--new-mails"]), None), Ok(run(None)));
    }

    #[test]
    fn no_arguments_follow_the_settings() {
        assert_eq!(parse(args(&[]), None), Ok(run(None)));
    }

    #[test]
    fn theme_as_one_or_two_arguments() {
        assert_eq!(
            parse(args(&["--theme=dark"]), None),
            Ok(run(ThemePreference::Dark))
        );
        assert_eq!(
            parse(args(&["--theme", "light"]), None),
            Ok(run(ThemePreference::Light))
        );
        assert_eq!(
            parse(args(&["--theme", "SYSTEM"]), None),
            Ok(run(ThemePreference::System))
        );
    }

    #[test]
    fn the_last_theme_wins() {
        assert_eq!(
            parse(args(&["--theme=dark", "--theme", "light"]), None),
            Ok(run(ThemePreference::Light))
        );
    }

    #[test]
    fn the_command_line_overrides_the_environment() {
        assert_eq!(
            parse(args(&["--theme=light"]), Some("dark".into())),
            Ok(run(ThemePreference::Light))
        );
    }

    #[test]
    fn the_environment_applies_without_the_option() {
        assert_eq!(
            parse(args(&[]), Some(" Dark ".into())),
            Ok(run(ThemePreference::Dark))
        );
    }

    #[test]
    fn an_empty_environment_value_means_unset() {
        assert_eq!(parse(args(&[]), Some(String::new().into())), Ok(run(None)));
        assert_eq!(parse(args(&[]), Some("  ".into())), Ok(run(None)));
    }

    #[test]
    fn a_bad_environment_value_is_an_error_naming_the_variable() {
        let error = parse(args(&[]), Some("sepia".into())).unwrap_err();
        assert!(matches!(
            error,
            CliError::BadTheme {
                source: THEME_ENV,
                ..
            }
        ));
        assert!(
            error
                .to_string()
                .starts_with("MY_MAIL_THEME: unknown theme")
        );
    }

    #[test]
    fn a_bad_theme_is_an_error_naming_the_option() {
        let error = parse(args(&["--theme=sepia"]), None).unwrap_err();
        assert!(matches!(
            error,
            CliError::BadTheme {
                source: "--theme",
                ..
            }
        ));
        assert_eq!(
            error.to_string(),
            "--theme: unknown theme \"sepia\": expected one of system, light, dark"
        );
        assert!(matches!(
            parse(args(&["--theme="]), None),
            Err(CliError::BadTheme { .. })
        ));
    }

    #[test]
    fn theme_without_a_value_is_an_error() {
        assert_eq!(
            parse(args(&["--theme"]), None),
            Err(CliError::MissingValue("--theme"))
        );
        // Something that looks like an option is not a value, even when it is not ours.
        assert_eq!(
            parse(args(&["--theme", "--fullscreen"]), None),
            Err(CliError::MissingValue("--theme"))
        );
        assert_eq!(
            parse(args(&["--theme", "-"]), None),
            Err(CliError::MissingValue("--theme"))
        );
        assert_eq!(
            CliError::MissingValue("--theme").to_string(),
            "--theme needs a value"
        );
    }

    #[test]
    fn a_theme_that_is_not_unicode_is_an_error() {
        let bad = not_text_from(vec![0x66, 0xff, 0x6f]);
        assert_eq!(
            parse(vec![OsString::from("--theme"), bad.clone()], None),
            Err(CliError::NotUnicode("--theme"))
        );
        assert_eq!(
            parse(args(&[]), Some(bad)),
            Err(CliError::NotUnicode(THEME_ENV))
        );
    }

    #[test]
    fn help_and_version_win() {
        assert_eq!(parse(args(&["--help"]), None), Ok(Invocation::Help));
        assert_eq!(
            parse(args(&["-h", "--theme=x"]), None),
            Ok(Invocation::Help)
        );
        assert_eq!(parse(args(&["--version"]), None), Ok(Invocation::Version));
        assert_eq!(
            parse(args(&["-V"]), Some("x".into())),
            Ok(Invocation::Version)
        );
        assert_eq!(
            parse(args(&["--version", "--help"]), None),
            Ok(Invocation::Help)
        );
    }

    #[test]
    fn qt_arguments_and_non_unicode_arguments_are_left_alone() {
        let mut list = args(&["-platform", "wayland", "-qwindowgeometry", "800x600"]);
        list.push(not_text_from(vec![0xff, 0xfe]));
        // Nothing was said about the theme: it is as in the settings.
        assert_eq!(parse(list, None), Ok(Invocation::Run(Options::default())));
    }

    #[test]
    fn usage_lists_every_option() {
        let text = usage();
        for needle in ["--theme", "--help", "--version", THEME_ENV] {
            assert!(text.contains(needle), "usage misses {needle}");
        }
    }

    #[test]
    fn an_empty_separate_theme_value_is_a_bad_theme() {
        assert_eq!(
            parse(args(&["--theme", ""]), None),
            Err(CliError::BadTheme {
                source: "--theme",
                error: ParseThemePreferenceError(String::new()),
            })
        );
    }

    #[test]
    fn a_theme_value_is_trimmed_and_case_blind_in_both_forms() {
        assert_eq!(
            parse(args(&["--theme", " DaRk "]), None),
            Ok(run(ThemePreference::Dark))
        );
        assert_eq!(
            parse(args(&["--theme= Light"]), None),
            Ok(run(ThemePreference::Light))
        );
    }

    #[test]
    fn a_bad_theme_in_the_environment_does_not_matter_when_the_option_is_given() {
        assert_eq!(
            parse(args(&["--theme", "dark"]), Some("sepia".into())),
            Ok(run(ThemePreference::Dark))
        );
        let bad = not_text_from(vec![0xff]);
        assert_eq!(
            parse(args(&["--theme=light"]), Some(bad)),
            Ok(run(ThemePreference::Light))
        );
    }

    #[test]
    fn a_bad_earlier_theme_is_overridden_by_a_later_good_one() {
        assert_eq!(
            parse(args(&["--theme=sepia", "--theme=dark"]), None),
            Ok(run(ThemePreference::Dark))
        );
    }

    #[test]
    fn help_and_version_win_over_a_malformed_theme() {
        let not_text = not_text_from(vec![0xff]);
        let cases: Vec<(Vec<OsString>, Invocation)> = vec![
            (args(&["--help", "--theme"]), Invocation::Help),
            (args(&["--theme", "--help"]), Invocation::Help),
            (args(&["--theme", "-h"]), Invocation::Help),
            (args(&["--version", "--theme"]), Invocation::Version),
            (args(&["--theme", "--version"]), Invocation::Version),
            (args(&["--theme", "-V"]), Invocation::Version),
            (
                vec![
                    OsString::from("--theme"),
                    not_text.clone(),
                    OsString::from("--help"),
                ],
                Invocation::Help,
            ),
            (
                vec![OsString::from("-V"), OsString::from("--theme"), not_text],
                Invocation::Version,
            ),
        ];
        for (list, expected) in cases {
            assert_eq!(parse(list.clone(), None), Ok(expected), "{list:?}");
        }
    }

    #[test]
    fn the_first_malformed_option_is_the_one_reported() {
        assert_eq!(
            parse(args(&["--theme", "--theme", "--theme"]), None),
            Err(CliError::MissingValue("--theme"))
        );
        let not_text = not_text_from(vec![0xff]);
        assert_eq!(
            parse(
                vec![
                    OsString::from("--theme"),
                    not_text,
                    OsString::from("--theme")
                ],
                None
            ),
            Err(CliError::NotUnicode("--theme"))
        );
    }

    #[test]
    fn a_value_after_a_missing_one_is_not_taken_for_an_option() {
        // `--theme --theme dark`: the first has no value; "dark" belongs to the second.
        assert_eq!(
            parse(args(&["--theme", "--theme", "dark"]), None),
            Err(CliError::MissingValue("--theme"))
        );
    }

    #[test]
    fn not_unicode_errors_name_the_option() {
        assert_eq!(
            CliError::NotUnicode("--theme").to_string(),
            "--theme: the value is not valid text"
        );
        assert_eq!(
            CliError::NotUnicode(THEME_ENV).to_string(),
            "MY_MAIL_THEME: the value is not valid text"
        );
    }

    #[test]
    fn errors_are_standard_errors() {
        let error: Box<dyn std::error::Error> = Box::new(CliError::MissingValue("--theme"));
        assert!(error.source().is_none());
    }

    #[test]
    fn usage_is_plain_text_that_fits_a_terminal() {
        let text = usage();
        assert!(text.starts_with("Usage: my-mail [OPTIONS] [MAILTO-LINK | FILE.eml]\n"));
        assert!(text.ends_with('\n'));
        for line in text.lines() {
            assert!(line.len() <= 80, "too wide: {line:?}");
            assert!(line.is_ascii(), "not ASCII: {line:?}");
            assert_eq!(line, line.trim_end(), "trailing space: {line:?}");
        }
        assert!(text.contains("-h, --help"));
        assert!(text.contains("-V, --version"));
        assert!(text.contains("--theme <system|light|dark>"));
    }

    mod properties {
        use proptest::prelude::*;

        use super::super::*;
        use super::{not_text_from, run};

        /// Arguments as they reach a program: any bytes, our options, Qt's, and near misses.
        fn argument() -> impl Strategy<Value = OsString> {
            prop_oneof![
                proptest::collection::vec(any::<u8>(), 0..12).prop_map(not_text_from),
                any::<String>().prop_map(OsString::from),
                proptest::sample::select(vec![
                    "--theme",
                    "--theme=",
                    "--theme=dark",
                    "--theme=light",
                    "--theme=system",
                    "--theme=sepia",
                    "dark",
                    "light",
                    "system",
                    "sepia",
                    "",
                    "-",
                    "--",
                    "-platform",
                    "offscreen",
                    "--themes",
                    "-theme",
                    "--Theme",
                ])
                .prop_map(OsString::from),
            ]
        }

        fn arguments() -> impl Strategy<Value = Vec<OsString>> {
            proptest::collection::vec(argument(), 0..8)
        }

        fn environment() -> impl Strategy<Value = Option<OsString>> {
            proptest::option::of(argument())
        }

        fn is(arg: &OsString, names: &[&str]) -> bool {
            arg.to_str().is_some_and(|text| names.contains(&text))
        }

        fn insert(list: &mut Vec<OsString>, at: usize, arg: &str) {
            let at = at % (list.len() + 1);
            list.insert(at, OsString::from(arg));
        }

        proptest! {
            #[test]
            fn parsing_never_panics(list in arguments(), env in environment()) {
                let _ = parse(list, env);
            }

            #[test]
            fn help_anywhere_wins(
                mut list in arguments(),
                env in environment(),
                at in any::<usize>(),
                short in any::<bool>(),
            ) {
                insert(&mut list, at, if short { "-h" } else { "--help" });
                prop_assert_eq!(parse(list, env), Ok(Invocation::Help));
            }

            #[test]
            fn version_anywhere_wins_unless_help_is_there(
                mut list in arguments(),
                env in environment(),
                at in any::<usize>(),
                short in any::<bool>(),
            ) {
                insert(&mut list, at, if short { "-V" } else { "--version" });
                let help = list.iter().any(|arg| is(arg, &["-h", "--help"]));
                let expected = if help { Invocation::Help } else { Invocation::Version };
                prop_assert_eq!(parse(list, env), Ok(expected));
            }

            #[test]
            fn arguments_that_are_not_ours_change_nothing(
                list in proptest::collection::vec(
                    "[^-][a-z0-9=]{0,10}|-platform|-qwindowgeometry|-reverse", 0..6),
                theme in proptest::sample::select(ThemePreference::ALL.to_vec()),
            ) {
                let mut with_theme: Vec<OsString> = list.iter().map(OsString::from).collect();
                with_theme.insert(0, OsString::from(format!("--theme={theme}")));
                prop_assert_eq!(parse(with_theme, None), Ok(run(theme)));
                let alone: Vec<OsString> = list.iter().map(OsString::from).collect();
                prop_assert_eq!(parse(alone, None), Ok(Invocation::Run(Options::default())));
            }

            #[test]
            fn the_last_theme_option_wins(
                themes in proptest::collection::vec(
                    (proptest::sample::select(ThemePreference::ALL.to_vec()), any::<bool>()), 1..6),
                env in proptest::option::of(proptest::sample::select(
                    vec!["dark", "light", "system", "sepia", ""])),
            ) {
                let mut list = Vec::new();
                for (theme, joined) in &themes {
                    if *joined {
                        list.push(OsString::from(format!("--theme={theme}")));
                    } else {
                        list.push(OsString::from("--theme"));
                        list.push(OsString::from(theme.as_str()));
                    }
                }
                let last = themes.last().map(|(theme, _)| *theme).unwrap_or_default();
                prop_assert_eq!(
                    parse(list, env.map(OsString::from)),
                    Ok(run(last))
                );
            }
        }
    }
}
