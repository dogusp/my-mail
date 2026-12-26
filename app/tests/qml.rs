//! The QML side of the application, checked from `cargo test`:
//!
//! - the Qt Quick Test suites in `app/qml/tests/tst_*.qml`, run headless with Qt's
//!   `qmltestrunner` against the module's real QML files (and a stand-in for the Rust `Session`);
//! - `qmllint` over the module as the build exported it, with the real `Session` type;
//! - the module's file list (`qml_module.rs`) against the files on disk, and the stand-in
//!   `Session` against the real one;
//! - every token in `Theme` against the token tables of `docs/DESIGN.md` §2, the shipped icon
//!   list against `app/resources/icons`, and rules every QML file must keep.
//!
//! Any QML warning fails these tests. Qt is found through `qmake6` (or `QMAKE`).

// A test that cannot go on fails; helpers outside `#[test]` functions panic for the same reason.
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
// The runners' output is printed so that `cargo test -- --nocapture` (and a failure) shows it.
#![allow(clippy::print_stdout)]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

include!("../qml_module.rs");

/// The crate's directory, `app/`.
fn app_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Qt's binaries directory, from `qmake -query QT_INSTALL_BINS`.
fn qt_bins() -> PathBuf {
    let candidates: Vec<String> = match std::env::var("QMAKE") {
        Ok(qmake) => vec![qmake],
        Err(_) => vec!["qmake6".to_owned(), "qmake".to_owned()],
    };
    for qmake in &candidates {
        if let Ok(output) = Command::new(qmake)
            .args(["-query", "QT_INSTALL_BINS"])
            .output()
            && output.status.success()
        {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_owned();
            if !path.is_empty() {
                return PathBuf::from(path);
            }
        }
    }
    panic!("Qt not found: none of {candidates:?} answered `-query QT_INSTALL_BINS`; set QMAKE");
}

/// The directory `cxx-qt-build` exported the built QML module to (`<target>/cxxqt/qml_modules`).
fn exported_modules() -> PathBuf {
    if let Ok(dir) = std::env::var("CXX_QT_EXPORT_DIR") {
        return PathBuf::from(dir).join("qml_modules");
    }
    let target = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .expect("the target tmp dir has a parent")
        .to_path_buf();
    let dir = target.join("cxxqt").join("qml_modules");
    assert!(
        dir.join(QML_URI).join("qmldir").is_file(),
        "the built QML module is not at {}; build the app first",
        dir.display()
    );
    dir
}

/// Qt's environment for headless runs: no display, messages on stderr (not the journal), our
/// controls' base style and no user configuration.
fn headless(command: &mut Command) -> &mut Command {
    command
        .env("QT_QPA_PLATFORM", "offscreen")
        .env("QT_FORCE_STDERR_LOGGING", "1")
        .env("QT_QUICK_CONTROLS_STYLE", "Basic")
        // As in the application.
        .env(my_mail::GC_STEP_VAR, my_mail::GC_STEP)
        .env_remove("QT_LOGGING_RULES")
        .env_remove("QML_IMPORT_PATH")
        .env_remove("QML2_IMPORT_PATH")
}

/// The import tree of [`build_test_import_tree`], built once for all the tests of this binary
/// (they run in parallel).
fn test_import_tree() -> PathBuf {
    static TREE: OnceLock<PathBuf> = OnceLock::new();
    TREE.get_or_init(|| build_test_import_tree().expect("the test import tree can be built"))
        .clone()
}

/// The core's objects besides `Session` that Main.qml takes as `MyMail` singletons; the tests
/// register their stand-ins (`qml/tests/mock/singletons/`) under the same names.
const STAND_IN_SINGLETONS: [&str; 72] = [
    "SharedCalendar",
    "KeyPage",
    "KeySearch",
    "PeopleKeys",
    "Contacts",
    "ContactsPane",
    "ContactDetails",
    "ContactForm",
    "ContactGroups",
    "GroupPeople",
    "ContactTwins",
    "PersonCard",
    "BesideCard",
    "MailFiles",
    "MailSaving",
    "AddAccount",
    "AccountPage",
    "FolderRoles",
    "Rules",
    "RuleEditor",
    "MessageSource",
    "Preferences",
    "PictureSenders",
    "About",
    "Licences",
    "Replies",
    "Notices",
    "OpenMessages",
    "Compose",
    "Outbox",
    "Writing",
    "Spelling",
    "Search",
    "SearchDates",
    "Actions",
    "FolderPicker",
    "CategoryPicker",
    "TimeChoices",
    "MeetingProposal",
    "CommandPalette",
    "Shortcuts",
    "Editor",
    "BodyText",
    "SignIn",
    "Accounts",
    "Toasts",
    "Settings",
    "Folders",
    "Messages",
    "Reading",
    "MailStatus",
    "Commands",
    "MainView",
    "Agenda",
    "AgendaDetails",
    "CalendarView",
    "CalendarSearch",
    "CalendarDay",
    "CalendarDate",
    "CalendarQuestion",
    "EventForms",
    "EventWindows",
    "QuickEvent",
    "CalendarTarget",
    "NextMeeting",
    "SmallMonth",
    "Calendars",
    "CalendarSettings",
    "CalendarZones",
    "MeetingReminder",
    "Reminders",
    "Notifications",
];

/// The module has one type for each name: a view named like one of the core's objects would keep the
/// whole module from loading.
#[test]
fn no_view_has_the_name_of_an_object() {
    let objects: BTreeSet<&str> = STAND_IN_SINGLETONS.into_iter().collect();
    let views = QML_FILES
        .iter()
        .filter_map(|(path, _)| Path::new(path).file_stem()?.to_str());
    let both: Vec<&str> = views.filter(|view| objects.contains(view)).collect();
    assert!(both.is_empty(), "views and objects: {both:?}");
}

/// On Windows only an administrator or a developer may.
fn link_folder(target: &Path, link: &Path) -> io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    std::os::windows::fs::symlink_dir(target, link)
}

/// Builds the import tree the QML tests load `MyMail` from: the module's own files (linked,
/// at the same relative paths as in the application's resources) and a qmldir generated from
/// `qml_module.rs`, with the stand-in `Session` in place of the Rust one.
fn build_test_import_tree() -> io::Result<PathBuf> {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("qml-test-imports");
    let module = root.join(QML_URI);
    if module.exists() {
        fs::remove_dir_all(&module)?;
    }
    fs::create_dir_all(&module)?;
    for folder in ["qml", "resources"] {
        link_folder(&app_dir().join(folder), &module.join(folder))?;
    }

    let mut qmldir = format!("module {QML_URI}\n");
    qmldir.push_str("singleton Session 1.0 qml/tests/mock/Session.qml\n");
    for name in STAND_IN_SINGLETONS {
        writeln!(
            qmldir,
            "singleton {name} 1.0 qml/tests/mock/singletons/{name}.qml"
        )
        .expect("writing to a String cannot fail");
    }
    // The page's part of `MailBodyView`, which the application's window makes.
    qmldir.push_str("MailBody 1.0 qml/tests/mock/MailBody.qml\n");
    // The system's part of a window, which each has its own of.
    qmldir.push_str("WindowChrome 1.0 qml/tests/mock/WindowChrome.qml\n");
    // The objects of a mail that is written, and of an event, which `Main` makes for each.
    for name in [
        "MailFilesList",
        "Draft",
        "Recipients",
        "Suggestions",
        "ChipPeople",
        "DraftFiles",
        "DraftNotes",
        "DraftProtection",
        "EventDetails",
        "EventDraft",
        "EventDraftFiles",
        "EventRepeat",
        "EventDay",
        "EventZones",
        "EventGuests",
        "EventWords",
        "EventSuggestions",
        "FreeTimes",
    ] {
        writeln!(qmldir, "{name} 1.0 qml/tests/mock/{name}.qml")
            .expect("writing to a String cannot fail");
    }
    for &(path, singleton) in QML_FILES {
        let name = Path::new(path)
            .file_stem()
            .and_then(OsStr::to_str)
            .expect("QML file names are text");
        let prefix = if singleton { "singleton " } else { "" };
        writeln!(qmldir, "{prefix}{name} 1.0 {path}").expect("writing to a String cannot fail");
    }
    fs::write(module.join("qmldir"), qmldir)?;
    Ok(root)
}

fn text(output: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// Lines of Qt Test output that report a warning or an error, wherever they come from.
fn warnings(log: &str) -> Vec<&str> {
    log.lines()
        .filter(|line| {
            let line = line.trim_start();
            line.starts_with("QWARN")
                || line.starts_with("QCRITICAL")
                || line.starts_with("QFATAL")
                || line.starts_with("QSYSTEM")
                || line.starts_with("Warning:")
                || line.contains(": QML ")
                || line.contains("qrc:/")
                || (line.starts_with("file://") && line.contains(".qml:"))
        })
        .collect()
}

/// Runs `qmltestrunner` on `input` (a test file or the tests directory) and returns its output.
fn run_qml_tests(input: &Path) -> (Output, String) {
    let imports = test_import_tree();
    let runner = qt_bins().join("qmltestrunner");
    let output = headless(&mut Command::new(&runner))
        .arg("-import")
        .arg(&imports)
        .arg("-input")
        .arg(input)
        .output()
        .unwrap_or_else(|error| panic!("{} could not run: {error}", runner.display()));
    let log = text(&output);
    (output, log)
}

/// The files with tests, the largest first: those take longest.
fn qml_test_files() -> Vec<PathBuf> {
    let folder = app_dir().join("qml").join("tests");
    let mut files: Vec<(u64, PathBuf)> = fs::read_dir(&folder)
        .expect("the QML tests are there")
        .map(|entry| entry.expect("the folder can be read"))
        .filter(|entry| {
            let path = entry.path();
            let is_test = entry.file_name().to_string_lossy().starts_with("tst_");
            is_test && path.extension().is_some_and(|extension| extension == "qml")
        })
        .map(|entry| (entry.metadata().expect("its size").len(), entry.path()))
        .collect();
    assert!(!files.is_empty(), "no tests in {}", folder.display());
    files.sort();
    files.into_iter().rev().map(|(_, path)| path).collect()
}

/// What is wrong with the run of one file, if anything.
fn failure(output: &Output, log: &str) -> Option<String> {
    let Some(totals) = log.lines().rev().find(|line| line.starts_with("Totals:")) else {
        return Some("qmltestrunner printed no totals".to_owned());
    };
    if !output.status.success() || !totals.contains(" 0 failed") {
        return Some(format!("{totals}, exit status {}", output.status));
    }
    let found = warnings(log);
    (!found.is_empty()).then(|| format!("QML warnings are failures:\n{}", found.join("\n")))
}

/// Each file in a process of its own, several at the same time: one after the other they take twenty minutes.
#[test]
fn qml_tests_pass_without_warnings() {
    let files = qml_test_files();
    test_import_tree();
    let cores = std::thread::available_parallelism().map_or(2, usize::from);
    let next = AtomicUsize::new(0);
    let failures = Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..(cores / 2).clamp(1, 8) {
            scope.spawn(|| {
                while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let (output, log) = run_qml_tests(file);
                    println!("{log}");
                    if let Some(why) = failure(&output, &log) {
                        let failure = format!("{}: {why}", file.display());
                        failures.lock().unwrap().push(failure);
                    }
                }
            });
        }
    });
    let failures = failures.into_inner().unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// Whether `line` goes on with the statement of `before` though it was meant to begin one of its own: without semicolons a line that begins
/// with a parenthesis calls what stands before it, and after `?.` even that isn't said.
fn calls_the_line_before(before: &str, line: &str) -> bool {
    let before = before.split(" //").next().unwrap_or_default().trim();
    if !line.trim_start().starts_with(['(', '[', '`']) || before.is_empty() {
        return false;
    }
    let is_head = ["if ", "for ", "while ", "} else if "]
        .iter()
        .any(|word| before.starts_with(word));
    let ends_open = before.ends_with(|end: char| "{;,([:?=&|+-*/<>!}".contains(end))
        || before.ends_with("return")
        || before.ends_with("else");
    !(ends_open || is_head && before.ends_with(')'))
}

#[test]
fn no_line_is_called_by_the_next_one() {
    assert!(calls_the_line_before(
        "  hold?.rest() // first",
        "  (a ? b : c).go()"
    ));
    assert!(!calls_the_line_before("if (a)", "    (a ? b : c).go()"));
    assert!(!calls_the_line_before("go(a ||", "   (b && c))"));
    let mut found = Vec::new();
    let mut folders = vec![app_dir().join("qml")];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).expect("the folder is there") {
            let path = entry.expect("the folder can be read").path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            if path.extension() != Some(OsStr::new("qml")) {
                continue;
            }
            let text = fs::read_to_string(&path).expect("QML is text");
            let mut before = "";
            // Where a condition goes over several lines, its last line ends the head.
            let mut head = false;
            for (at, line) in text.lines().enumerate() {
                let bare = line.trim();
                if bare.is_empty() || bare.starts_with("//") {
                    continue;
                }
                if calls_the_line_before(before, line) && !head {
                    found.push(format!("{}:{}: {bare}", path.display(), at + 1));
                }
                let begins = ["if (", "while (", "for ("]
                    .iter()
                    .any(|word| bare.contains(word));
                head = (begins || head) && !bare.ends_with('{');
                if head && !begins && !bare.ends_with(')') && !bare.ends_with(['|', '&']) {
                    head = false;
                }
                before = line;
            }
        }
    }
    assert!(
        found.is_empty(),
        "give what comes first a name:\n{}",
        found.join("\n")
    );
}

/// `qmllint` reports one false positive with `cxx-qt`'s module layout: the module's qmldir
/// sits one directory above its QML files, and qmllint looks for a singleton's qmldir entry
/// in the file's own directory.
fn is_layout_false_positive(line: &str) -> bool {
    QML_FILES.iter().any(|&(path, singleton)| {
        let name = Path::new(path).file_stem().and_then(OsStr::to_str);
        singleton
            && name.is_some_and(|name| {
                line == format!(
                    "Warning: {path}:: Type {name} not declared as singleton in qmldir but using pragma Singleton [import]"
                )
            })
    })
}

#[test]
fn qmllint_finds_nothing() {
    let modules = exported_modules();
    let module = modules.join(QML_URI);
    let lint = qt_bins().join("qmllint");
    let files: Vec<&str> = QML_FILES.iter().map(|&(path, _)| path).collect();
    let output = Command::new(&lint)
        .current_dir(&module)
        .arg("-I")
        .arg(&modules)
        .args(&files)
        .output()
        .unwrap_or_else(|error| panic!("{} could not run: {error}", lint.display()));
    let log = text(&output);
    println!("{log}");
    assert!(output.status.success(), "qmllint failed:\n{log}");

    let problems: Vec<&str> = log
        .lines()
        .filter(|line| line.starts_with("Warning:") || line.starts_with("Error:"))
        .filter(|line| !is_layout_false_positive(line))
        .collect();
    assert!(problems.is_empty(), "qmllint:\n{}", problems.join("\n"));
}

fn files_under(dir: &Path, extension: &str, skip: Option<&Path>) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(current) = pending.pop() {
        for entry in fs::read_dir(&current).expect("the directory is readable") {
            let path = entry.expect("the entry is readable").path();
            if skip.is_some_and(|skip| path == skip) {
                continue;
            }
            if path.is_dir() {
                pending.push(path);
            } else if path.extension() == Some(OsStr::new(extension)) {
                let relative = path.strip_prefix(app_dir()).expect("under app/");
                found.insert(relative.to_string_lossy().into_owned());
            }
        }
    }
    found
}

#[test]
fn the_module_lists_every_qml_file() {
    let qml = app_dir().join("qml");
    let on_disk = files_under(&qml, "qml", Some(&qml.join("tests")));
    let listed: BTreeSet<String> = QML_FILES.iter().map(|&(p, _)| p.to_owned()).collect();
    assert_eq!(on_disk, listed, "qml_module.rs and app/qml/ disagree");
}

#[test]
fn the_module_lists_every_resource() {
    let resources = app_dir().join("resources");
    let mut on_disk = files_under(&resources, "svg", None);
    on_disk.extend(files_under(&resources, "ttf", None));
    let listed: BTreeSet<String> = RESOURCES.iter().map(|&p| p.to_owned()).collect();
    assert_eq!(on_disk, listed, "qml_module.rs and app/resources/ disagree");
}

#[test]
fn the_bridge_files_exist() {
    for file in BRIDGE_FILES {
        assert!(
            app_dir().join(file).is_file(),
            "{file} is listed but missing"
        );
    }
}

/// A member of a QML type: its kind (`Property`, `Signal`, `Method`), its type (a property's,
/// a method's return; empty when none) and its parameters' types, in QML's names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Member {
    kind: &'static str,
    name: String,
    type_name: String,
    parameters: Vec<String>,
}

/// The text from `open` (a `{`) to its matching `}`.
fn braced(text: &str, open: usize) -> &str {
    let mut depth = 0_usize;
    for (offset, c) in text[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &text[open..=open + offset];
                }
            }
            _ => {}
        }
    }
    panic!("an unclosed block");
}

fn quoted(text: &str, key: &str) -> Option<String> {
    text.split(&format!("{key}: \""))
        .nth(1)
        .and_then(|tail| tail.split('"').next())
        .map(str::to_owned)
}

/// The members a `Component { name: "<component>" ... }` block of a qmltypes file declares,
/// without Qt's generated change signals and, for list models, without the model interface
/// (`data`, `roleNames`, `rowCount`).
fn qmltypes_members(qmltypes: &str, component: &str) -> BTreeSet<Member> {
    let start = qmltypes
        .find(&format!("name: \"{component}\""))
        .unwrap_or_else(|| panic!("{component} is not in plugin.qmltypes"));
    let block = &qmltypes[start..];
    let block = block.find("Component {").map_or(block, |end| &block[..end]);
    let mut members = BTreeSet::new();
    for kind in ["Property", "Signal", "Method"] {
        for (index, _) in block.match_indices(&format!("{kind} {{")) {
            let member = braced(block, index + kind.len() + 1);
            let name = quoted(member, "name").expect("every member has a name");
            // A property's own signal, which the stand-in has by itself, tells nothing else.
            let notifies = name.ends_with("Changed") && !member.contains("Parameter {");
            if (kind == "Signal" && notifies)
                || (kind == "Method" && ["data", "roleNames", "rowCount"].contains(&name.as_str()))
            {
                continue;
            }
            // The member's own type comes before its parameters.
            let head = member.split("Parameter {").next().unwrap_or_default();
            let type_name =
                quoted(head, "type").map_or_else(String::new, |t| qml_type(&t).to_owned());
            let parameters = member
                .split("Parameter {")
                .skip(1)
                .map(|parameter| {
                    qml_type(&quoted(parameter, "type").expect("a typed parameter")).to_owned()
                })
                .collect();
            members.insert(Member {
                kind,
                name,
                type_name,
                parameters,
            });
        }
    }
    members
}

/// The QML type a C++ type is declared with in QML.
fn qml_type(cpp: &str) -> &'static str {
    match cpp {
        "QString" | "string" => "string",
        "bool" => "bool",
        "int" => "int",
        "double" | "real" => "real",
        "QStringList" | "list<string>" => "list<string>",
        "QList_i32" | "list<int>" => "list<int>",
        "QList_f64" | "list<real>" => "list<real>",
        "QList_bool" | "list<bool>" => "list<bool>",
        "QColor" | "color" => "color",
        "QList_QColor" | "list<color>" => "list<color>",
        "QUrl" | "url" => "url",
        "QPointF" | "point" => "point",
        "QRectF" | "rect" => "rect",
        "QSizeF" | "size" => "size",
        "QQuickTextDocument" | "TextDocument" => "TextDocument",
        // JavaScript's ArrayBuffer; an array or an object; a model inside an object, and an item or a
        // profile handed on.
        "QByteArray"
        | "QVariant"
        | "QMap_QString_QVariant"
        | "QAbstractListModel"
        | "QObject"
        | "QtObject"
        | "var" => "var",
        other => panic!("no QML type known for {other}; add it here"),
    }
}

/// A stand-in that is made of the agenda's has its members too.
fn with_agenda(mut source: String) -> String {
    if source.lines().any(|line| line == "Agenda {") {
        let agenda = fs::read_to_string(app_dir().join("qml/tests/mock/Agenda.qml"));
        source.push_str(&agenda.expect("the stand-in Agenda exists"));
    }
    source
}

/// The members a stand-in QML file declares at its top level: properties, signals and
/// functions, with their types. The stand-in's own helpers for tests (`helpers`) are left out.
fn stand_in_members(source: &str, helpers: &[&str]) -> BTreeSet<Member> {
    let mut members = BTreeSet::new();
    let list = |text: &str, typed_first: bool| -> Vec<String> {
        text.split(',')
            .map(str::trim)
            .filter(|parameter| !parameter.is_empty())
            .map(|parameter| {
                let type_name = if typed_first {
                    parameter.split_whitespace().next().unwrap_or_default()
                } else {
                    parameter.split(':').nth(1).map_or("var", str::trim)
                };
                qml_type(type_name).to_owned()
            })
            .collect()
    };
    for line in source.lines() {
        // Top-level members only: four spaces in.
        let Some(line) = line.strip_prefix("    ").filter(|l| !l.starts_with(' ')) else {
            continue;
        };
        let line = line.strip_prefix("readonly ").unwrap_or(line);
        if let Some(rest) = line.strip_prefix("property ") {
            let mut words = rest.split_whitespace();
            let type_name = words.next().expect("a type");
            let name = words.next().expect("a name").trim_end_matches(':');
            if helpers.contains(&name) {
                continue;
            }
            members.insert(Member {
                kind: "Property",
                name: name.to_owned(),
                type_name: qml_type(type_name).to_owned(),
                parameters: Vec::new(),
            });
        } else if let Some(rest) = line.strip_prefix("signal ") {
            let (name, parameters) = rest.split_once('(').unwrap_or((rest, ")"));
            if helpers.contains(&name.trim()) {
                continue;
            }
            members.insert(Member {
                kind: "Signal",
                name: name.trim().to_owned(),
                type_name: String::new(),
                parameters: list(parameters.trim_end_matches(')'), true),
            });
        } else if let Some(rest) = line.strip_prefix("function ") {
            let (name, rest) = rest.split_once('(').expect("a parameter list");
            if helpers.contains(&name) {
                continue;
            }
            let (parameters, rest) = rest.split_once(')').expect("a closed parameter list");
            let type_name = rest
                .trim()
                .trim_end_matches('{')
                .trim()
                .strip_prefix(':')
                .map_or_else(String::new, |t| qml_type(t.trim()).to_owned());
            members.insert(Member {
                kind: "Method",
                name: name.trim().to_owned(),
                type_name,
                parameters: list(parameters, false),
            });
        }
    }
    members
}

/// An object of the main window: its name, what its stand-in adds for the tests, and for a model
/// the view that takes its roles and the bridge file that names them.
type MainWindowObject = (
    &'static str,
    &'static [&'static str],
    Option<(&'static str, &'static str)>,
);

/// The main window's objects (ARCHITECTURE §9.3).
const MAIN_WINDOW: [MainWindowObject; 5] = [
    (
        "Folders",
        &[
            "calls",
            "tree",
            "favourites",
            "openKey",
            "record",
            "goTo",
            "entry",
            "visibleRows",
            "rebuild",
            "findCurrent",
            "fill",
        ],
        Some(("qml/Views/FolderRow.qml", "src/bridge/folders.rs")),
    ),
    (
        "Messages",
        &[
            "calls",
            "margin",
            "held",
            "asked",
            "record",
            "message",
            "fill",
            "grow",
            "answer",
            "arrive",
            "showEmpty",
        ],
        Some(("qml/Views/MessageRow.qml", "src/bridge/messages.rs")),
    ),
    ("MailStatus", &["show"], None),
    (
        "Commands",
        &["calls", "windowCommands", "fill"],
        Some(("qml/Views/CommandShortcuts.qml", "src/bridge/commands.rs")),
    ),
    ("MainView", &["calls", "record"], None),
];

/// What the stand-in `Reading` adds for the tests.
const READING_HELPERS: [&str; 18] = [
    "aloudText",
    "aloudPlace",
    "answersMore",
    "calls",
    "notes",
    "record",
    "message",
    "show",
    "meeting",
    "invited",
    "file",
    "fill",
    "guarded",
    "mark",
    "line",
    "act",
    "said",
    "closed",
];

/// Every stand-in in `qml/tests/mock/` has exactly the real object's properties (with their
/// types), signals and invokables (with their parameters' types): the views' tests run against
/// what the application runs.
#[test]
#[allow(clippy::too_many_lines)] // Mostly the table of what the stand-ins add.
fn the_stand_ins_match_the_real_objects() {
    let qmltypes = fs::read_to_string(exported_modules().join(QML_URI).join("plugin.qmltypes"))
        .expect("the built module has plugin.qmltypes");
    // What each stand-in adds for the tests, and what its base type brings (a ListModel has
    // `count`).
    let cases: [(&str, &[&str], &[Member]); 14] = [
        (
            "AddAccount",
            &[
                "calls",
                "emptyFields",
                "emptyForm",
                "sentence",
                "parts",
                "blank",
                "withPassword",
                "record",
                "show",
                "put",
                "cards",
                "step",
                "servers",
            ],
            &[],
        ),
        (
            "AccountPage",
            &[
                "appPassword",
                "calls",
                "record",
                "row",
                "guess",
                "gmail",
                "allLabels",
                "labelQuery",
                "undecided",
            ],
            &[],
        ),
        (
            "BesideCard",
            &["calls", "record", "show", "blank", "sentence"],
            &[],
        ),
        ("FolderRoles", &["calls", "record"], &[]),
        (
            "Editor",
            &[
                "calls",
                "texts",
                "on",
                "ink",
                "target",
                "targetRange",
                "pictureOn",
                "pictureCalled",
                "pictureWords",
                "pictureSizes",
                "held",
                "address",
                "emptyLine",
                "changes",
                "record",
            ],
            &[],
        ),
        ("BodyText", &["calls", "titles"], &[]),
        (
            "Session",
            &[
                "reset",
                "focusReports",
                "room",
                "placeTable",
                "keyNumbers",
                "heldNumbers",
                "keysAt",
            ],
            &[],
        ),
        (
            "SignIn",
            &[
                "copied",
                "calls",
                "shownAccountId",
                "record",
                "idProblem",
                "guid",
                "domain",
            ],
            &[],
        ),
        (
            "Accounts",
            &[
                "toasts",
                "calls",
                "removed",
                "record",
                "undoRemove",
                "fill",
                "lost",
                "slow",
                "removing",
                "questioned",
                "reply",
                "vanish",
                "rowOf",
                "take",
            ],
            &[Member {
                kind: "Property",
                name: "count".into(),
                type_name: "int".into(),
                parameters: Vec::new(),
            }],
        ),
        (
            "Toasts",
            &["calls", "countsOn", "onAct", "record", "show"],
            &[],
        ),
        ("Settings", &["calls"], &[]),
        ("Reading", &READING_HELPERS, &[]),
        ("MailBody", &[], &[]),
        (
            "WindowChrome",
            &["dresses", "places", "menus", "doubleClicks"],
            &[],
        ),
    ];
    let mut problems = Vec::new();
    let main_window = MAIN_WINDOW.map(|(name, helpers, _)| (name, helpers, &[] as &[Member]));
    let daily = DAILY
        .iter()
        .map(|&(name, helpers, ..)| (name, helpers, &[] as &[Member]));
    for (name, helpers, inherited) in cases
        .into_iter()
        .chain(main_window)
        .chain(daily)
        .chain(WRITING.map(|(name, helpers, ..)| (name, helpers, &[] as &[Member])))
        .chain(ACTING.map(|(name, helpers)| (name, helpers, &[] as &[Member])))
        .chain(CONTACTS.map(|(name, helpers)| (name, helpers, &[] as &[Member])))
        .chain(SETTINGS.map(|(name, helpers, ..)| (name, helpers, &[] as &[Member])))
        .chain(
            // The others of the calendar do more than the real ones.
            CALENDAR
                .iter()
                .filter(|(name, ..)| matches!(*name, "CalendarSearch" | "SharedCalendar"))
                .map(|&(name, helpers, ..)| (name, helpers, &[] as &[Member])),
        )
        .chain(EVENT_FORM.map(|(name, helpers, ..)| (name, helpers, &[] as &[Member])))
        .chain(KEYS.map(|(name, helpers, ..)| (name, helpers, &[] as &[Member])))
        .chain(FILES.map(|(name, helpers, ..)| (name, helpers, &[] as &[Member])))
    {
        let real = qmltypes_members(&qmltypes, name);
        assert!(!real.is_empty(), "no members found for {name}");
        let source = fs::read_to_string(app_dir().join(match name {
            // They hold nothing, so they are no more than the singleton.
            "BodyText" | "Editor" => format!("qml/tests/mock/singletons/{name}.qml"),
            _ => format!("qml/tests/mock/{name}.qml"),
        }))
        .unwrap_or_else(|_| panic!("the stand-in {name} exists"));
        // A view that reads the `count` of a stand-in must find it in the application too.
        if COUNTED.contains(&name) && !real.iter().any(|member| member.name == "count") {
            problems.push(format!("{name}: the real one has no `count`"));
        }
        let mut stand_in = stand_in_members(&with_agenda(source.clone()), helpers);
        stand_in.extend(inherited.iter().cloned());
        if source.lines().any(|line| line == "ListModel {") {
            // It has these itself; a real object that lacks them says nothing about the stand-in.
            let own = [("Method", "clear", ""), ("Property", "count", "int")];
            let own = own.map(|(kind, name, type_name)| Member {
                kind,
                name: name.into(),
                type_name: type_name.into(),
                parameters: Vec::new(),
            });
            stand_in.extend(own.into_iter().filter(|member| real.contains(member)));
        }
        let missing: Vec<_> = real.difference(&stand_in).collect();
        let extra: Vec<_> = stand_in.difference(&real).collect();
        if !(missing.is_empty() && extra.is_empty()) {
            problems.push(format!(
                "{name}: the stand-in lacks {missing:?}\nand has what the real one does not: {extra:?}"
            ));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n\n"));
}

/// The objects of §9.15, and what their stand-ins have for the tests.
const CONTACTS: [(&str, &[&str]); 8] = [
    (
        "Contacts",
        &[
            "calls",
            "record",
            "row",
            "letter",
            "person",
            "fill",
            "page",
            "stops",
            "countMarked",
        ],
    ),
    ("ContactsPane", &["calls", "record", "place", "fill"]),
    (
        "ContactDetails",
        &[
            "calls",
            "record",
            "field",
            "tool",
            "empty",
            "showPerson",
            "showGroup",
            "showReadOnly",
        ],
    ),
    (
        "ContactForm",
        &[
            "calls",
            "lastId",
            "record",
            "kinds",
            "entry",
            "mailKinds",
            "phoneKinds",
            "fillNew",
            "fillEdit",
            "listOf",
        ],
    ),
    ("ContactGroups", &["calls", "record", "fill"]),
    ("GroupPeople", &["calls", "record", "fill"]),
    ("ContactTwins", &["calls", "record"]),
    ("PersonCard", &["calls", "record", "part"]),
];

/// The objects of §9.6, and what their stand-ins have for the tests.
const ACTING: [(&str, &[&str]); 8] = [
    ("MessageSource", &["calls"]),
    (
        "Actions",
        &[
            "calls",
            "total",
            "place",
            "withReply",
            "takers",
            "record",
            "entry",
            "forGood",
            "select",
            "ask",
        ],
    ),
    (
        "FolderPicker",
        &[
            "calls", "purpose", "query", "tree", "labels", "recent", "record", "row", "fill",
            "mark", "many",
        ],
    ),
    (
        "CategoryPicker",
        &[
            "calls",
            "query",
            "all",
            "selected",
            "hiddenLabels",
            "record",
            "fill",
            "mark",
            "several",
            "gmail",
        ],
    ),
    (
        "CommandPalette",
        &[
            "calls", "selected", "record", "line", "later", "headed", "show", "mark", "answer",
            "fill",
        ],
    ),
    ("Shortcuts", &["calls", "all", "group"]),
    (
        "TimeChoices",
        &[
            "calls",
            "today",
            "month",
            "monthNames",
            "dayNames",
            "record",
            "iso",
            "parse",
            "plus",
            "spokenDay",
            "build",
            "pick",
            "sum",
        ],
    ),
    (
        "MeetingProposal",
        &[
            "calls",
            "today",
            "month",
            "monthNames",
            "dayNames",
            "record",
            "iso",
            "parse",
            "plus",
            "spokenDay",
            "build",
            "pick",
            "sum",
            "start",
            "startAt",
        ],
    ),
];

/// The members and roles one object's tables of ARCHITECTURE §9.3 name: `(members, roles)`. A
/// member is written `name` for a property and `name(parameter, …)` for a signal or an invokable.
fn contract_of(section: &str, object: &str) -> (BTreeSet<String>, BTreeSet<String>) {
    let start = section
        .find(&format!("\n**`{object}`** ("))
        .unwrap_or_else(|| panic!("§9.3 describes {object}"));
    let text = &section[start + 1..];
    // To the next object, or to what is told of the core behind this one.
    let end = ["\n**`", "\n**Behind "]
        .iter()
        .filter_map(|next| text.find(next))
        .min();
    let text = &text[..end.unwrap_or(text.len())];
    let (mut members, mut roles) = (BTreeSet::new(), BTreeSet::new());
    let mut in_roles = false;
    for line in text.lines().filter(|line| line.starts_with("| ")) {
        let cell = line.split('|').nth(1).unwrap_or_default().trim();
        match cell {
            "Role" => in_roles = true,
            "Member" => in_roles = false,
            "---" => {}
            _ => {
                let into = if in_roles { &mut roles } else { &mut members };
                into.extend(cell.split('`').skip(1).step_by(2).map(str::to_owned));
            }
        }
    }
    (members, roles)
}

/// The names of a view's `required property` declarations at its top level.
fn required_properties(source: &str) -> BTreeSet<String> {
    source
        .lines()
        .filter_map(|line| line.strip_prefix("    required property "))
        .filter_map(|rest| rest.split_whitespace().nth(1))
        .map(str::to_owned)
        .collect()
}

/// The roles a bridge model names (`const ROLES`): Qt's exported types do not list them.
fn bridge_roles(file: &str) -> BTreeSet<String> {
    let source = fs::read_to_string(app_dir().join(file)).expect("the bridge file is readable");
    let list = source
        .split("const ROLES: ")
        .nth(1)
        .and_then(|rest| rest.split(" = [").nth(1))
        .and_then(|rest| rest.split("];").next())
        .expect("the model has a list of roles");
    list.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_owned)
        .collect()
}

/// The main window's objects, written down in ARCHITECTURE §9.3: the contract's tables name what
/// the stand-ins have (and so what the real objects have,
/// [`the_stand_ins_match_the_real_objects`]), and the roles are those the bridge gives and the
/// views' rows take.
#[test]
fn the_main_window_s_contract_is_kept() {
    let architecture = fs::read_to_string(app_dir().join("../docs/ARCHITECTURE.md"))
        .expect("docs/ARCHITECTURE.md is readable");
    let section = architecture
        .split("\n### 9.3 ")
        .nth(1)
        // Up to the next heading, a chapter or a section.
        .and_then(|tail| tail.split("\n##").next())
        .expect("ARCHITECTURE has §9.3");
    for (name, helpers, model) in MAIN_WINDOW {
        let (members, roles) = contract_of(section, name);
        let source = fs::read_to_string(app_dir().join(format!("qml/tests/mock/{name}.qml")))
            .unwrap_or_else(|_| panic!("the stand-in {name} exists"));
        let written = written_members(&members);
        let stand_in: BTreeSet<(String, usize)> = stand_in_members(&source, helpers)
            .into_iter()
            .map(|member| match member.kind {
                "Property" => (member.name, 0),
                _ => (member.name, 1 + member.parameters.len()),
            })
            .collect();
        assert!(!written.is_empty(), "§9.3 names no member of {name}");
        assert_eq!(
            written, stand_in,
            "{name}: §9.3 (left), the stand-in (right)"
        );
        if let Some((view, bridge)) = model {
            assert_eq!(
                roles,
                bridge_roles(bridge),
                "{name}: §9.3's roles, {bridge}"
            );
            let source = fs::read_to_string(app_dir().join(view)).expect("the view exists");
            let source = if name == "Commands" {
                // Its row is the Shortcut inside the file.
                source
                    .split("delegate: Shortcut {")
                    .nth(1)
                    .map(|s| s.replace("        required", "    required"))
                    .expect("CommandShortcuts makes a Shortcut for each row")
            } else {
                source
            };
            let mut taken = required_properties(&source);
            taken.remove("index");
            assert_eq!(roles, taken, "{name}: §9.3's roles (left), {view} (right)");
        }
    }
}

/// Property and signal names of a contract's `Member` cells, with how many parameters each takes
/// (one more than that for what is called, 0 for a property).
fn written_members(members: &BTreeSet<String>) -> BTreeSet<(String, usize)> {
    members
        .iter()
        .map(|member| match member.split_once('(') {
            Some((name, rest)) => (
                name.to_owned(),
                1 + rest
                    .split(',')
                    .filter(|p| !p.trim_matches(')').is_empty())
                    .count(),
            ),
            None => (member.clone(), 0),
        })
        .collect()
}

#[test]
fn the_reading_pane_s_contract_is_kept() {
    let architecture = fs::read_to_string(app_dir().join("../docs/ARCHITECTURE.md"))
        .expect("docs/ARCHITECTURE.md is readable");
    let section = architecture
        .split("\n### 9.5 ")
        .nth(1)
        .and_then(|tail| tail.split("\n##").next())
        .expect("ARCHITECTURE has §9.5");
    let read = |path: &str| fs::read_to_string(app_dir().join(path)).expect("the file exists");

    let (members, roles) = contract_of(section, "Reading");
    let stand_in: BTreeSet<(String, usize)> =
        stand_in_members(&read("qml/tests/mock/Reading.qml"), &READING_HELPERS)
            .into_iter()
            .map(|member| match member.kind {
                "Property" => (member.name, 0),
                _ => (member.name, 1 + member.parameters.len()),
            })
            .collect();
    assert!(!members.is_empty(), "§9.5 names no member of Reading");
    assert_eq!(
        written_members(&members),
        stand_in,
        "Reading: §9.5 (left), the stand-in (right)"
    );
    let mut taken = required_properties(&read("qml/Views/ReadingMessage.qml"));
    taken.remove("index");
    assert_eq!(roles, taken, "§9.5's roles (left), ReadingMessage (right)");
    assert_eq!(
        roles,
        bridge_roles("src/bridge/reading.rs"),
        "§9.5's roles (left), the bridge (right)"
    );
    let parts = read("src/bridge/reading_view.rs");

    // The lists inside a message, and the part of a view each row of theirs is.
    for (list, view, part) in [
        ("people", "ReadingDetails", "model: details.people"),
        ("attachments", "ReadingAttachment", ""),
        ("invitation", "ReadingInvitation", ""),
        ("quotes", "ReadingText", "component QuoteBar:"),
        ("links", "ReadingText", "component TextLink:"),
    ] {
        let (_, roles) = contract_of(section, list);
        let given: BTreeSet<String> = parts
            .split(&format!("const {}: &[&str] = &[", list.to_uppercase()))
            .nth(1)
            .and_then(|rest| rest.split("];").next())
            .unwrap_or_else(|| panic!("the bridge names the roles of {list}"))
            .split('"')
            .skip(1)
            .step_by(2)
            .map(str::to_owned)
            .collect();
        assert_eq!(roles, given, "{list}: §9.5 (left), the bridge (right)");
        let source = read(&format!("qml/Views/{view}.qml"));
        let from = source
            .find(part)
            .unwrap_or_else(|| panic!("{view} has {part}"));
        // The first properties required after that, up to the first line that is neither one nor a comment.
        let mut taken: BTreeSet<String> = source[from..]
            .lines()
            .map(str::trim)
            .skip_while(|line| !line.starts_with("required property "))
            .take_while(|line| line.starts_with("required property ") || line.starts_with("//"))
            .filter_map(|line| line.strip_prefix("required property "))
            .filter_map(|rest| rest.split_whitespace().nth(1))
            .map(str::to_owned)
            .collect();
        taken.remove("index");
        assert_eq!(roles, taken, "{list}: §9.5's roles (left), {view} (right)");
    }
}

/// Writing and sending, ARCHITECTURE §9.7: each object's stand-in, the test's own members in it, and
/// the file and the part of it that takes its rows.
const WRITING: [(&str, &[&str], &str, &str); 9] = [
    (
        "Compose",
        &["calls", "empty"],
        "Views/ComposeWindows.qml",
        "delegate: ComposeWindow {",
    ),
    (
        "Draft",
        &[
            "calls",
            "record",
            "closable",
            "askAboutHidden",
            "askAboutAddress",
        ],
        "",
        "",
    ),
    (
        "Recipients",
        &["calls", "record", "put", "putGroup", "fill"],
        "Controls/RecipientChip.qml",
        "T.Control {",
    ),
    (
        "ChipPeople",
        &["calls", "record", "fill"],
        "Views/ContactPeoplePanel.qml",
        "id: person\n",
    ),
    (
        "Suggestions",
        &[
            "calls", "record", "into", "people", "answer", "line", "show", "marks",
        ],
        "Controls/Completion.qml",
        "id: person\n",
    ),
    (
        "DraftFiles",
        &["calls", "record", "file", "fill"],
        "Controls/AttachmentCard.qml",
        "Item {",
    ),
    (
        "Outbox",
        &["calls", "record", "item", "fill"],
        "Views/OutboxRow.qml",
        "Item {",
    ),
    ("Writing", &["calls", "record"], "", ""),
    (
        "Spelling",
        &[
            "calls", "record", "bad", "meant", "own", "asked", "last", "find", "wordsOf", "ask",
        ],
        "",
        "",
    ),
];

#[test]
fn the_writing_contract_is_kept() {
    check_contract("9.7", &WRITING);
}

/// The parts of §9.10, as in [`WRITING`].
const DAILY: [(&str, &[&str], &str, &str); 8] = [
    (
        "Agenda",
        &["calls", "record", "item", "fill", "fillNothing", "page"],
        "Views/AgendaRow.qml",
        "Item {",
    ),
    (
        "AgendaDetails",
        &["calls", "record", "person", "fill"],
        "",
        "",
    ),
    (
        "NextMeeting",
        &["calls", "record", "examples", "show", "rung"],
        "",
        "",
    ),
    ("MeetingReminder", &["calls", "next"], "", ""),
    (
        "Reminders",
        &["calls", "record", "fill", "fillMore"],
        "",
        "",
    ),
    ("Notifications", &["calls", "record"], "", ""),
    (
        "Search",
        &[
            "calls",
            "record",
            "fetching",
            "names",
            "choices",
            "put",
            "item",
            "fill",
            "fillPeople",
            "fillServer",
            "finish",
            "fillNothing",
        ],
        "Views/SearchRow.qml",
        "Item {",
    ),
    (
        "SearchDates",
        &[
            "calls",
            "record",
            "first",
            "last",
            "today",
            "until",
            "amongEvents",
            "begin",
            "month",
            "monthNames",
            "dayNames",
            "iso",
            "parse",
            "plus",
            "spokenDay",
            "build",
            "pick",
            "short",
        ],
        "",
        "",
    ),
];

/// The parts of §9.14, as in [`WRITING`]. The stand-ins do what the core will answer for as well: the views are tested with it, and the
/// application's have no way to it.
const CALENDAR: [(&str, &[&str], &str, &str); 14] = [
    (
        "CalendarSearch",
        &[
            "calls",
            "record",
            "names",
            "choices",
            "find",
            "findNothing",
            // The agenda's, which the stand-in is made of.
            "dateText",
            "item",
            "fill",
            "fillNothing",
            "page",
        ],
        "",
        "",
    ),
    (
        "CalendarView",
        &[
            // The tests' own.
            "calls",
            "record",
            "signInBar",
            "seriesBars",
            "choose",
            "chooseFree",
            "clock",
            "item",
            "block",
            "bar",
            "makeDays",
            "makeHours",
            "say",
            "page",
            "place",
            "lift",
            "putDown",
            "heldRow",
            "heldEnd",
            "grabbedAt",
            "fillWorkWeek",
            "fillDay",
            "fillMonth",
            "fillNothing",
            "fillLoading",
            "fillCrowd",
            "fillClocksForward",
        ],
        "",
        "",
    ),
    (
        "CalendarDay",
        &["calls", "record", "choose", "fill"],
        "",
        "",
    ),
    ("CalendarDate", &["calls", "record"], "", ""),
    ("SmallMonth", &["calls", "record"], "", ""),
    (
        "Calendars",
        &[
            "calls", "record", "menuRow", "account", "calendar", "fill", "ask",
        ],
        "Views/CalendarRow.qml",
        "",
    ),
    (
        "SharedCalendar",
        &[
            "calls", "record", "people", "line", "show", "form", "waiting", "busy", "refused",
        ],
        "",
        "",
    ),
    (
        "CalendarQuestion",
        &[
            "calls",
            "record",
            "answer",
            "clean",
            "show",
            "line",
            "which",
            "moved",
            "cancel",
            "readable",
            "again",
            "losses",
            "cancelAgain",
            "who",
            "since",
            "goesWith",
        ],
        "",
        "",
    ),
    (
        "EventDetails",
        &[
            // The tests' own.
            "calls",
            "record",
            "clean",
            "show",
            "person",
            "standUp",
            "invitation",
            "invitationInFull",
            "own",
            "busy",
            "cancelled",
            "review",
            "proposed",
            "untold",
            "letGo",
            "gone",
            "mailAll",
            "moreIcon",
            "windowIcon",
            "file",
            "holiday",
            "beingMoved",
            "movedLate",
            "notMoved",
        ],
        "",
        "",
    ),
    (
        "EventWindows",
        &["calls"],
        "Views/EventDetailWindows.qml",
        "delegate: EventWindow {",
    ),
    ("QuickEvent", &["calls", "record"], "", ""),
    (
        "CalendarTarget",
        &["calls", "record"],
        "Views/CalendarPicker.qml",
        "delegate: Column {",
    ),
    ("CalendarSettings", &["calls", "record"], "", ""),
    (
        "CalendarZones",
        &["calls", "record", "cities", "fill"],
        "Views/RepliesZonePicker.qml",
        "delegate: Column {",
    ),
];

#[test]
fn the_calendar_s_contract_is_kept() {
    let read = |path: &str| fs::read_to_string(app_dir().join(path)).expect("the file exists");
    let architecture = read("../docs/ARCHITECTURE.md");
    let section = architecture
        .split("\n### 9.14 ")
        .nth(1)
        .and_then(|tail| tail.split("\n##").next());
    let section = section.expect("ARCHITECTURE has §9.14");
    let mut piece = required_properties(&read("qml/Views/CalendarPiece.qml"));
    piece.remove("index");
    let place = &required_properties(&read("qml/Views/CalendarPlace.qml")) | &piece;
    let (_, day) = contract_of(section, "CalendarDay");
    assert_eq!(
        day, piece,
        "the list of a day: §9.14 (left), the view (right)"
    );
    let (_, view) = contract_of(section, "CalendarView");
    // Nothing draws the key: it tells the pieces of an event from those of others.
    let drawn: BTreeSet<String> = place
        .iter()
        .cloned()
        .chain(["eventKey".to_owned()])
        .collect();
    assert_eq!(view, drawn, "the pieces: §9.14 (left), the views (right)");
    assert_eq!(view, bridge_roles("src/bridge/calendar.rs"));
    // What was found stands in the agenda's rows, which read with a default what only a search has.
    let source = read("qml/Views/AgendaRow.qml");
    let mut drawn = required_properties(&source);
    assert!(drawn.remove("index") && drawn.remove("model"));
    drawn.extend(
        source
            .split(" model.")
            .skip(1)
            .filter_map(|rest| rest.split_once(" ?? "))
            .map(|(name, _)| name.to_owned()),
    );
    let (_, found) = contract_of(section, "CalendarSearch");
    assert_eq!(
        found, drawn,
        "what was found: §9.14 (left), the view (right)"
    );
    assert_eq!(found, bridge_roles("src/bridge/calendar_search.rs"));
    // Whose calendar it could be stands in the rows of the suggestions, which read with a default what only some lists say.
    let source = read("qml/Controls/Completion.qml");
    let (_, person) = contract_of(section, "SharedCalendar");
    for role in &person {
        assert!(
            source.contains(&format!("required property string {role}\n"))
                || source.contains(&format!(" model.{role} ?? ")),
            "Completion reads `{role}`"
        );
    }
    assert_eq!(person, bridge_roles("src/bridge/shared_calendar.rs"));
    check_contract("9.14", &CALENDAR);
}

/// The parts of §9.14 in which an event is written, as in [`WRITING`].
const EVENT_FORM: [(&str, &[&str], &str, &str); 10] = [
    (
        "EventForms",
        &[],
        "Views/EventFormWindows.qml",
        "delegate: EventFormWindow {",
    ),
    (
        "EventDraft",
        &["calls", "saved", "record", "problem", "meeting", "warn"],
        "",
        "",
    ),
    (
        "EventDraftFiles",
        &["calls", "record", "file", "fill"],
        "Controls/AttachmentCard.qml",
        "Item {",
    ),
    ("EventRepeat", &["calls", "record", "every", "unit"], "", ""),
    (
        "EventDay",
        &[
            "calls",
            "record",
            "chosen",
            "today",
            "month",
            "monthNames",
            "dayNames",
            "iso",
            "parse",
            "plus",
            "spokenDay",
            "build",
            "pick",
        ],
        "",
        "",
    ),
    (
        "EventZones",
        &["calls", "record", "cities", "fill"],
        "Views/RepliesZonePicker.qml",
        "delegate: Column {",
    ),
    (
        "EventGuests",
        &["calls", "record", "put", "putGroup", "fill"],
        "Controls/RecipientChip.qml",
        "T.Control {",
    ),
    ("EventWords", &["calls", "record"], "", ""),
    (
        "EventSuggestions",
        &[
            "calls", "record", "into", "people", "answer", "line", "show", "marks",
        ],
        "Controls/Completion.qml",
        "id: person\n",
    ),
    (
        "FreeTimes",
        &[
            "calls",
            "record",
            "anchor",
            "before",
            "clock",
            "say",
            "person",
            "own",
            "everybody",
        ],
        "",
        "",
    ),
];

#[test]
fn the_contract_of_a_written_event_is_kept() {
    check_contract("9.14", &EVENT_FORM);
}

#[test]
fn the_daily_contract_is_kept() {
    check_contract("9.10", &DAILY);
}

/// The parts of §9.13, as in [`WRITING`].
const SETTINGS: [(&str, &[&str], &str, &str); 15] = [
    (
        "Rules",
        &["calls", "record", "rule", "fill", "showNone"],
        "Views/RulesRow.qml",
        "Item {",
    ),
    (
        "RuleEditor",
        &[
            "calls", "looks", "deeds", "record", "line", "deed", "put", "show",
        ],
        "",
        "",
    ),
    ("Preferences", &["calls", "record", "seen"], "", ""),
    (
        "PictureSenders",
        &["calls", "record", "all", "query", "fill", "many"],
        "Views/SettingsSenders.qml",
        "delegate: Item {",
    ),
    ("Shortcuts", &["calls", "all", "group"], "", ""),
    ("About", &["calls", "show"], "", ""),
    (
        "Licences",
        &["calls"],
        "Views/SettingsLicences.qml",
        "delegate: Rectangle {",
    ),
    (
        "Replies",
        &["calls", "record", "notes", "texts", "show", "hear"],
        "",
        "",
    ),
    (
        "RepliesDay",
        &[
            "calls",
            "record",
            "end",
            "chosen",
            "today",
            "month",
            "monthNames",
            "dayNames",
            "iso",
            "parse",
            "plus",
            "spokenDay",
            "build",
            "pick",
        ],
        "",
        "",
    ),
    (
        "RepliesTimes",
        &["calls", "record", "mark"],
        "Views/RepliesDates.qml",
        "delegate: PickerRow {",
    ),
    (
        "RepliesZones",
        &["calls", "record", "cities", "fill"],
        "Views/RepliesZonePicker.qml",
        "delegate: Column {",
    ),
    ("Notices", &["calls", "record"], "", ""),
    ("DraftNotes", &["calls"], "", ""),
    ("DraftProtection", &["calls", "record", "say"], "", ""),
    (
        "OpenMessages",
        &["calls", "record"],
        "Views/MessageWindows.qml",
        "delegate: MessageWindow {",
    ),
];

/// The parts of §9.16, as in [`WRITING`].
const FILES: [(&str, &[&str], &str, &str); 3] = [
    (
        "MailFiles",
        &[
            "calls",
            "lists",
            "meanings",
            "note",
            "faces",
            "button",
            "record",
            "put",
            "folderRows",
            "labelRows",
            "show",
        ],
        "",
        "",
    ),
    ("MailFilesList", &["source", "kept", "fill"], "", ""),
    (
        "MailSaving",
        &["calls", "record", "rows", "show", "noRoom", "hasMail"],
        "",
        "",
    ),
];

#[test]
fn the_contract_of_import_and_export_is_kept() {
    check_contract("9.16", &FILES);
    // One model has the rows of all lists: each view takes its part of them, and all of them are taken.
    let views = ["FilesRow", "FilesFolders", "FilesLabels", "FilesLosses"];
    let taken: BTreeSet<String> = views
        .iter()
        .flat_map(|view| {
            let source = fs::read_to_string(app_dir().join(format!("qml/Views/{view}.qml")))
                .expect("the view exists");
            let rows: Vec<String> = source
                .lines()
                .map(str::trim)
                .filter_map(|line| line.strip_prefix("required property "))
                .filter_map(|rest| rest.split_whitespace().nth(1))
                .map(str::to_owned)
                .collect();
            rows
        })
        .filter(|name| name != "index" && name != "files")
        .collect();
    assert_eq!(taken, bridge_roles("src/bridge/mail_files.rs"));
}

/// The models of a draft whose `count` the views read. Every `ListModel` has one, a real model only what
/// it was given.
const COUNTED: [&str; 5] = [
    "Recipients",
    "EventGuests",
    "EventDraftFiles",
    "DraftFiles",
    "MailFilesList",
];

/// The objects of §9.18.
const KEYS: [(&str, &[&str], &str, &str); 3] = [
    (
        "KeyPage",
        &[
            "calls", "record", "groups", "line", "show", "found", "outside", "counted",
        ],
        "",
        "",
    ),
    ("KeySearch", &["calls", "record"], "", ""),
    (
        "PeopleKeys",
        &["calls", "record", "fill", "showStep"],
        "Views/SettingsPeople.qml",
        "delegate: Item {",
    ),
];

#[test]
fn the_contract_of_keys_is_kept() {
    check_contract("9.18", &KEYS);
}

#[test]
fn the_m7_contract_is_kept() {
    check_contract("9.13", &SETTINGS);
}

/// What the views are handed under a name, and may be any of these objects. A `property var` has no type that `qmllint` could look into, so
/// a call to something that only a stand-in has would pass every other test and do nothing in the application.
const HANDED_ON: [(&str, &[&str]); 52] = [
    ("about", &["About"]),
    ("account", &["AccountPage"]),
    ("actions", &["Actions"]),
    ("adding", &["AddAccount"]),
    ("agenda", &["Agenda"]),
    ("beside", &["BesideCard"]),
    ("calendar", &["CalendarView"]),
    ("calendars", &["Calendars"]),
    ("card", &["PersonCard"]),
    ("commandPalette", &["CommandPalette"]),
    ("commands", &["Commands"]),
    ("compose", &["Compose"]),
    ("contacts", &["Contacts"]),
    ("date", &["CalendarDate"]),
    ("dates", &["SearchDates"]),
    (
        "details",
        &[
            "ContactDetails",
            "EventDetails",
            "AgendaDetails",
            "PersonCard",
        ],
    ),
    ("draft", &["Draft"]),
    ("editor", &["RuleEditor"]),
    (
        "files",
        &[
            "MailFiles",
            "MailFilesList",
            "DraftFiles",
            "EventDraftFiles",
        ],
    ),
    ("folders", &["Folders"]),
    ("form", &["EventDraft", "ContactForm"]),
    ("freeTimes", &["FreeTimes"]),
    ("keys", &["KeyPage"]),
    ("licences", &["Licences"]),
    ("mainView", &["MainView"]),
    ("messageWindows", &["OpenMessages"]),
    ("month", &["SmallMonth"]),
    ("nextMeeting", &["NextMeeting"]),
    ("notices", &["Notices"]),
    ("notifications", &["Notifications"]),
    ("outbox", &["Outbox"]),
    (
        "people",
        &[
            "PeopleKeys",
            "ChipPeople",
            "EventGuests",
            "Suggestions",
            "EventSuggestions",
        ],
    ),
    (
        "picker",
        &[
            "CategoryPicker",
            "FolderPicker",
            "TimeChoices",
            "ContactGroups",
            "GroupPeople",
            "MeetingProposal",
            "CalendarTarget",
            "ChipPeople",
            "RepliesTimes",
            "RepliesZones",
            "CalendarZones",
        ],
    ),
    ("places", &["ContactsPane"]),
    ("preferences", &["Preferences"]),
    ("question", &["CalendarQuestion"]),
    ("quick", &["QuickEvent"]),
    ("reading", &["Reading"]),
    ("recipients", &["Recipients", "EventGuests"]),
    ("reminders", &["Reminders"]),
    ("repeat", &["EventRepeat"]),
    ("replies", &["Replies"]),
    ("roles", &["FolderRoles"]),
    ("rules", &["Rules"]),
    ("saving", &["MailSaving"]),
    ("settings", &["CalendarSettings", "Settings"]),
    ("signIn", &["SignIn"]),
    ("status", &["MailStatus"]),
    ("suggestions", &["Suggestions", "EventSuggestions"]),
    ("toasts", &["Toasts"]),
    ("twins", &["ContactTwins"]),
    ("writing", &["Writing"]),
];

/// Every `<name>.member` and `<name>?.member` in a view.
fn members_used(source: &str, name: &str) -> BTreeSet<String> {
    let is_word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut used = BTreeSet::new();
    for line in source.lines() {
        // A comment may name anything.
        let line = line.split("//").next().unwrap_or_default();
        for (at, _) in line.match_indices(name) {
            if line[..at].ends_with(is_word) {
                continue;
            }
            let rest = &line[at + name.len()..];
            let Some(rest) = rest.strip_prefix("?.").or_else(|| rest.strip_prefix('.')) else {
                continue;
            };
            let end = rest.find(|c| !is_word(c)).unwrap_or(rest.len());
            // Nothing follows the point at the end of a sentence.
            if end > 0 {
                used.insert(rest[..end].to_owned());
            }
        }
    }
    used
}

#[test]
fn the_views_call_nothing_that_the_objects_lack() {
    // What a list has by itself.
    const LISTS: [&str; 7] = [
        "length",
        "map",
        "some",
        "find",
        "findIndex",
        "filter",
        "includes",
    ];

    let line =
        "a.recipients?.openMenu(row) || recipients.menu + ' of the recipients. ' // recipients.no";
    let found: Vec<String> = members_used(line, "recipients").into_iter().collect();
    assert_eq!(found, ["menu", "openMenu"]);
    assert!(members_used("myRecipients.no", "Recipients").is_empty());

    let qmltypes = fs::read_to_string(exported_modules().join(QML_URI).join("plugin.qmltypes"))
        .expect("the built module has plugin.qmltypes");
    let mut seen = BTreeSet::new();
    let mut problems = Vec::new();
    for (path, source) in qml_sources() {
        if path.contains("/tests/") {
            continue;
        }
        for (name, objects) in HANDED_ON {
            // Only where it has no type of its own.
            let end = [
                format!("property var {name}\n"),
                format!("property var {name}:"),
            ];
            if !end.iter().any(|declared| source.contains(declared)) {
                continue;
            }
            seen.insert(name);
            let real: BTreeSet<String> = objects
                .iter()
                .flat_map(|object| qmltypes_members(&qmltypes, object))
                .map(|member| member.name)
                .collect();
            for member in members_used(&source, name) {
                if !real.contains(&member) && !LISTS.contains(&member.as_str()) {
                    problems.push(format!("{path}: {name}.{member} is in none of {objects:?}"));
                }
            }
        }
    }
    let unused: Vec<&str> = HANDED_ON
        .iter()
        .map(|(name, _)| *name)
        .filter(|name| !seen.contains(name))
        .collect();
    assert!(unused.is_empty(), "no view is handed {unused:?} any more");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

/// Compares the tables of a section with the stand-ins and with the views that draw the rows.
fn check_contract(number: &str, parts: &[(&str, &[&str], &str, &str)]) {
    let architecture = fs::read_to_string(app_dir().join("../docs/ARCHITECTURE.md"))
        .expect("docs/ARCHITECTURE.md is readable");
    let section = architecture
        .split(&format!("\n### {number} "))
        .nth(1)
        .and_then(|tail| tail.split("\n##").next())
        .unwrap_or_else(|| panic!("ARCHITECTURE has §{number}"));
    let read = |path: String| fs::read_to_string(app_dir().join(path)).expect("the file exists");
    for (name, helpers, view, part) in parts {
        let (members, roles) = contract_of(section, name);
        let mut stand_in: BTreeSet<(String, usize)> = stand_in_members(
            &with_agenda(read(format!("qml/tests/mock/{name}.qml"))),
            helpers,
        )
        .into_iter()
        .map(|member| match member.kind {
            "Property" => (member.name, 0),
            _ => (member.name, 1 + member.parameters.len()),
        })
        .collect();
        if matches!(*name, "Suggestions" | "EventSuggestions" | "SharedCalendar") {
            // The stand-in is a ListModel, which has it already.
            stand_in.insert(("clear".to_owned(), 1));
        }
        if COUNTED.contains(name) {
            stand_in.insert(("count".to_owned(), 0));
        }
        assert!(!members.is_empty(), "§{number} names no member of {name}");
        assert_eq!(
            written_members(&members),
            stand_in,
            "{name}: §{number} (left), the stand-in (right)"
        );
        if view.is_empty() {
            // The pieces of the calendar are drawn by two views, what was found by the agenda's, and the people under the field by a list
            // that others fill too: tests of their own look at them.
            let is_checked = matches!(
                *name,
                "CalendarView" | "CalendarDay" | "CalendarSearch" | "SharedCalendar"
            );
            assert!(roles.is_empty() || is_checked, "{name} has no rows");
            continue;
        }
        let source = read(format!("qml/{view}"));
        let from = source
            .find(part)
            .unwrap_or_else(|| panic!("{view} has {part}"));
        // The first properties required after that, up to the first line that is something else.
        let mut taken: BTreeSet<String> = source[from..]
            .lines()
            .map(str::trim)
            .skip_while(|line| !line.starts_with("required property "))
            .take_while(|line| line.starts_with("required ") || line.starts_with("//"))
            // `required name` is a property that the view's own type has.
            .filter_map(|line| {
                let rest = line.strip_prefix("required ")?;
                match rest.strip_prefix("property ") {
                    Some(new) => new.split_whitespace().nth(1),
                    None => Some(rest),
                }
            })
            .map(str::to_owned)
            .collect();
        taken.remove("index");
        // Roles still to come are read with a default (`model.shape ?? ""`). Once the contract has one, the view
        // requires it, like every other.
        if taken.remove("model") {
            let coming: BTreeSet<&str> = source
                .split(" model.")
                .skip(1)
                .filter_map(|rest| rest.split_once(" ?? "))
                .map(|(name, _)| name)
                .collect();
            assert!(!coming.is_empty(), "{view} requires `model` for nothing");
            for role in coming {
                assert!(
                    !roles.contains(role),
                    "{name}: §{number} has `{role}`, so {view} requires it"
                );
            }
        }
        assert_eq!(
            roles, taken,
            "{name}: §{number}'s roles (left), {view} (right)"
        );
    }
}

#[test]
fn the_warning_filter_catches_qt_warnings() {
    let log = "\
QWARN  : Main::test_x() qrc:/qt/qml/MyMail/qml/Main.qml:3: ReferenceError: x is not defined
QINFO  : Theme::test_contrast(dark) contrast dark: text on window = 14.84
file:///tmp/MyMail/qml/Main.qml:12:5: QML Rectangle: Binding loop detected
PASS   : Theme::initTestCase()
Totals: 3 passed, 0 failed, 0 skipped, 0 blacklisted, 5ms";
    let found = warnings(log);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found[0].starts_with("QWARN"));
    assert!(found[1].contains("Binding loop"));
}

// --- Rules every QML file keeps -----------------------------------------------------------------

/// Every `.qml` file under `app/qml`, tests included, with its text.
fn qml_sources() -> Vec<(String, String)> {
    files_under(&app_dir().join("qml"), "qml", None)
        .into_iter()
        .map(|path| {
            let source = fs::read_to_string(app_dir().join(&path)).expect("readable");
            (path, source)
        })
        .collect()
}

/// Words stand on `accentFill`, never on `accent`, which is made to be read, not written on (DESIGN
/// §2.2): only things without words are filled with `accent`. A new one is added with its reason.
const ACCENT_FILLED: &[(&str, &str)] = &[
    ("qml/Controls/ProgressBar.qml", "how far it is"),
    (
        "qml/Controls/SelectionFill.qml",
        "the bar; `selectionShape` covers the rest",
    ),
    ("qml/Controls/TabGroup.qml", "the line under a tab"),
    (
        "qml/Views/AgendaRow.qml",
        "the line of the present time, and its time as a word",
    ),
    (
        "qml/Views/CalendarHours.qml",
        "today's line and number, and the line of the present time with its time as a word",
    ),
    ("qml/Views/CalendarMonth.qml", "today's line and number"),
    ("qml/Views/CalendarMore.qml", "words"),
    (
        "qml/Views/CalendarSmallMonth.qml",
        "today's number and its line",
    ),
    ("qml/Views/FolderRow.qml", "the unread count, a word"),
    ("qml/Views/MessageRow.qml", "the unread dot"),
    ("qml/Views/SearchRow.qml", "the unread dot"),
    ("qml/Views/ConversationListMore.qml", "words"),
    ("qml/Views/NewVersion.qml", "the sign of a newer version"),
    ("qml/Controls/DatePicker.qml", "today's number, a word"),
    (
        "qml/Views/AccountsPage.qml",
        "the line where a dragged account lands",
    ),
    (
        "qml/Views/SettingsDialog.qml",
        "the bar of the section one is in",
    ),
    (
        "qml/Views/SettingsRules.qml",
        "the line where a dragged rule lands",
    ),
    (
        "qml/Views/SettingsLicences.qml",
        "the bar of the chosen component",
    ),
    (
        "qml/Views/SettingsReplies.qml",
        "the bar of the chosen time zone",
    ),
];

/// The lines of QML, with those that begin with `?` or `:` put at the end of the one before.
fn joined(source: &str) -> String {
    let mut out = String::new();
    for line in source.lines() {
        let line = line.trim_start();
        out.push(if line.starts_with(['?', ':']) {
            ' '
        } else {
            '\n'
        });
        out.push_str(line);
    }
    out
}

#[test]
fn no_words_stand_on_the_accent() {
    let filled: BTreeSet<String> = qml_sources()
        .into_iter()
        .filter(|(path, source)| {
            !path.contains("/tests/")
                // A choice between colours may go on in the next lines.
                && joined(source).lines().any(|line| {
                    line.trim_start().starts_with("color:")
                        && line.split("Theme.accent").skip(1).any(|rest| {
                            !rest.starts_with(|next: char| next.is_ascii_alphanumeric())
                        })
                })
        })
        .map(|(path, _)| path)
        .collect();
    let known: BTreeSet<String> = ACCENT_FILLED
        .iter()
        .map(|(path, _)| (*path).to_owned())
        .collect();
    assert_eq!(filled, known);
}

/// Links leave the application only through Rust, which can check them first: QML never opens
/// a URL itself.
#[test]
fn no_qml_opens_urls_itself() {
    for (path, source) in qml_sources() {
        assert!(
            !source.contains("openUrlExternally"),
            "{path} calls Qt.openUrlExternally; open links through a Session invokable"
        );
    }
}

/// The elements that show text and guess its format unless told: Qt's default `AutoText` treats
/// anything that looks like HTML as rich text, which can load images and change the layout.
const TEXT_ELEMENTS: &[&str] = &[
    "Text",
    "T.Label",
    "Label",
    "TextEdit",
    "T.TextArea",
    "TextArea",
];

/// The text of a QML block that starts at the `{` at `open`, without its nested blocks: the
/// properties of that element only.
fn own_properties(source: &str, open: usize) -> String {
    let mut depth = 0_usize;
    let mut own = String::new();
    for c in source[open..].chars() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return own;
                }
            }
            _ if depth == 1 => own.push(c),
            _ => {}
        }
    }
    panic!("an unclosed block")
}

/// Where each element named `name` is declared in `source` (`Text {`, `contentItem: Text {`),
/// with the index of its `{`.
fn declarations(source: &str, name: &str) -> Vec<usize> {
    let mut found = Vec::new();
    for (index, _) in source.match_indices(name) {
        let before = source[..index].chars().next_back();
        if before.is_some_and(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_') {
            continue;
        }
        let rest = &source[index + name.len()..];
        let trimmed = rest.trim_start_matches([' ', '\t']);
        if trimmed.starts_with('{') {
            found.push(index + name.len() + (rest.len() - trimmed.len()));
        }
    }
    found
}

/// The file of the mail editor and the line that makes its text formatted.
const EDITOR_FILE: &str = "qml/Controls/RichTextArea.qml";
const EDITOR_FORMAT: &str = "textFormat: TextEdit.RichText";

/// The problems of one QML file under the plain-text rule.
fn plain_text_problems(path: &str, source: &str) -> Vec<String> {
    let mut problems = Vec::new();
    // The one place where text is not plain (ARCHITECTURE §9.7): what is written in a mail. What it
    // shows comes from `Editor`, which gives it only HTML that Rust made, never from a binding; in
    // that file this one line is taken out and everything else is held to the rule.
    let edited;
    let source = if path == EDITOR_FILE {
        if source
            .lines()
            .any(|line| line.trim_start().starts_with("text:"))
        {
            problems.push(format!("{path} binds the text of the editor"));
        }
        edited = source.replacen(EDITOR_FORMAT, "textFormat: Text.PlainText", 1);
        edited.as_str()
    } else {
        source
    };
    for format in [
        "TextEdit.RichText",
        "TextEdit.AutoText",
        "TextEdit.MarkdownText",
        "TextArea.RichText",
        "TextArea.AutoText",
        "TextArea.MarkdownText",
        "Text.RichText",
        "Text.AutoText",
        "Text.MarkdownText",
        "Text.StyledText",
    ] {
        if source.contains(format) {
            problems.push(format!("{path} uses {format}"));
        }
    }
    // Label.qml sets the plain format for every Label; other elements state it themselves.
    let labels_inherit = !path.ends_with("Controls/Label.qml");
    for element in TEXT_ELEMENTS {
        if *element == "Label" && labels_inherit {
            continue;
        }
        for open in declarations(source, element) {
            let own = own_properties(source, open);
            if !own.contains("textFormat: Text.PlainText") {
                let line = source[..open].lines().count();
                problems.push(format!(
                    "{path}:{line}: {element} without `textFormat: Text.PlainText`"
                ));
            }
        }
    }
    problems
}

/// Text is shown as it is, never interpreted: every element that shows text states the plain
/// format (a Label gets it from Label.qml); no markup is ever interpreted.
#[test]
fn every_text_is_plain() {
    let mut problems = Vec::new();
    for (path, source) in qml_sources() {
        problems.extend(plain_text_problems(&path, &source));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn the_plain_text_rule_finds_what_it_should() {
    let clean = "Item {\n    Text {\n        textFormat: Text.PlainText\n    }\n}\n";
    assert_eq!(plain_text_problems("x.qml", clean), Vec::<String>::new());
    let guessing = "Item {\n    contentItem: Text {\n        text: \"a\"\n    }\n}\n";
    assert_eq!(plain_text_problems("x.qml", guessing).len(), 1);
    // A format set in a child does not count for its parent.
    let nested = "Text {\n    Text {\n        textFormat: Text.PlainText\n    }\n}\n";
    assert_eq!(plain_text_problems("x.qml", nested).len(), 1);
    let rich = "Label {\n    textFormat: Text.RichText\n}\n";
    assert_eq!(plain_text_problems("x.qml", rich).len(), 1);
    let styled = "Text {\n    textFormat: Text.StyledText\n}\n";
    assert_eq!(
        plain_text_problems("x.qml", styled).len(),
        2,
        "styled and not plain"
    );
    let commented =
        "Text {\n    // core-built: Rust escapes the subject\n    textFormat: Text.StyledText\n}\n";
    assert_eq!(plain_text_problems("x.qml", commented).len(), 2);
    assert_eq!(
        plain_text_problems("Controls/Label.qml", "T.Label {\n    id: control\n}\n").len(),
        1
    );
    // The mail editor may, once, in its own file, and its text is never bound.
    let editor = "T.TextArea {\n    textFormat: TextEdit.RichText\n}\n";
    assert_eq!(
        plain_text_problems(EDITOR_FILE, editor),
        Vec::<String>::new()
    );
    assert_eq!(plain_text_problems("qml/Views/X.qml", editor).len(), 2);
    let twice = format!("{editor}{editor}");
    assert_eq!(plain_text_problems(EDITOR_FILE, &twice).len(), 2);
    let bound = "T.TextArea {\n    textFormat: TextEdit.RichText\n    text: draft.html\n}\n";
    assert_eq!(plain_text_problems(EDITOR_FILE, bound).len(), 1);
    // Names that only contain an element's name are not that element.
    assert_eq!(
        plain_text_problems("x.qml", "MyText {\n}\nT.TextAreaX {\n}\n"),
        Vec::<String>::new()
    );
}

/// The icons `Icon` agrees to draw are exactly the files in `app/resources/icons`, and the
/// module ships all of them.
#[test]
fn the_icon_list_matches_the_shipped_icons() {
    let icon = fs::read_to_string(app_dir().join("qml/Controls/Icon.qml")).expect("readable");
    let list = icon
        .split("readonly property var shipped: [")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .expect("Icon.qml has its `shipped` list");
    let listed: BTreeSet<String> = list
        .split(',')
        .map(|name| name.trim().trim_matches('"').to_owned())
        .filter(|name| !name.is_empty())
        .collect();

    let on_disk: BTreeSet<String> = files_under(&app_dir().join("resources/icons"), "svg", None)
        .iter()
        .map(|path| {
            Path::new(path)
                .file_stem()
                .and_then(OsStr::to_str)
                .expect("icon names are text")
                .to_owned()
        })
        .collect();
    let in_module: BTreeSet<String> = RESOURCES
        .iter()
        .filter_map(|path| path.strip_prefix("resources/icons/"))
        .filter_map(|file| file.strip_suffix(".svg"))
        .map(str::to_owned)
        .collect();

    assert_eq!(
        listed, on_disk,
        "Icon.qml's list and app/resources/icons disagree"
    );
    assert_eq!(
        in_module, on_disk,
        "qml_module.rs and app/resources/icons disagree"
    );
}

/// The app mark is the drawing of the package's icon, piece by piece: neither changes without the other.
#[test]
fn the_app_mark_is_the_package_s_icon() {
    let icon =
        fs::read_to_string(app_dir().join("../packaging/flatpak/io.github.dogusp.my-mail.svg"))
            .expect("the package's icon");
    for (part, shape) in [("letter", "rect"), ("lines", "path"), ("envelope", "path")] {
        let file = app_dir().join(format!("resources/icons/app-mark-{part}.svg"));
        let drawing = fs::read_to_string(file).expect("a part of the mark");
        let start = drawing.find(&format!("<{shape} ")).expect("its shape");
        let end = start + drawing[start..].find(" fill=").expect("its fill");
        assert!(icon.contains(&drawing[start..end]), "{part} differs");
        // The tile alone, without the empty edge of the icon.
        assert!(drawing.contains("viewBox=\"8 8 112 112\""), "{part}");
    }
    assert!(icon.contains("<rect x=\"8\" y=\"8\" width=\"112\" height=\"112\" rx=\"28\""));
}

// --- Theme against DESIGN.md ---------------------------------------------------------------------

/// A token's value as DESIGN.md writes it.
#[derive(Debug, Clone, PartialEq)]
enum Designed {
    Number(f64),
    /// Red, green, blue and alpha, 0 to 1.
    Colour([f64; 4]),
    /// The value of another token (`= accent`, `Easing.OutCubic`).
    Same(String),
    /// Another colour token at an alpha (`` `window` at 0.45 ``).
    Faded(String, f64),
}

/// Which of Theme's dumps a designed value applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Every,
    Dark,
    Light,
    Comfortable,
    Compact,
}

impl Mode {
    fn covers(self, dump: &str) -> bool {
        match self {
            Self::Every => true,
            Self::Dark => dump.starts_with("dark-"),
            Self::Light => dump.starts_with("light-"),
            Self::Comfortable => dump.ends_with("-comfortable"),
            Self::Compact => dump.ends_with("-compact"),
        }
    }
}

/// `#rrggbb` or `#aarrggbb` (Qt's order).
fn hex_colour(text: &str) -> Option<[f64; 4]> {
    let hex = text.strip_prefix('#')?;
    let byte = |i: usize| -> Option<f64> {
        Some(f64::from(u8::from_str_radix(hex.get(i..i + 2)?, 16).ok()?) / 255.0)
    };
    match hex.len() {
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 1.0]),
        8 => Some([byte(2)?, byte(4)?, byte(6)?, byte(0)?]),
        _ => None,
    }
}

/// `rgba(230,233,239,0.07)`.
fn rgba_colour(text: &str) -> Option<[f64; 4]> {
    let inner = text.strip_prefix("rgba(")?.strip_suffix(')')?;
    let parts: Vec<f64> = inner
        .split(',')
        .map(|part| part.trim().parse::<f64>().ok())
        .collect::<Option<_>>()?;
    match parts[..] {
        [r, g, b, a] => Some([r / 255.0, g / 255.0, b / 255.0, a]),
        _ => None,
    }
}

/// One value cell (or one part of a `a / b` cell): a colour, a reference to another token, or a
/// number with an optional unit (`ms`, or `s` converted to ms) and a comment after it.
fn designed_value(cell: &str) -> Option<Designed> {
    let cell = cell.trim();
    if let Some(name) = cell.strip_prefix("= `") {
        return Some(Designed::Same(name.trim_end_matches('`').to_owned()));
    }
    if let Some(code) = cell.strip_prefix('`') {
        let code = code.split('`').next()?;
        if let Some(colour) = hex_colour(code).or_else(|| rgba_colour(code)) {
            return Some(Designed::Colour(colour));
        }
        return Some(Designed::Same(code.to_owned()));
    }
    let end = cell
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
        .unwrap_or(cell.len());
    let number: f64 = cell[..end].parse().ok()?;
    let unit = cell[end..].trim_start();
    if unit == "s" || unit.starts_with("s ") {
        Some(Designed::Number(number * 1000.0))
    } else {
        Some(Designed::Number(number))
    }
}

/// The names in backticks in a table's first cell.
fn token_names(cell: &str) -> Vec<String> {
    cell.split('`')
        .skip(1)
        .step_by(2)
        .filter(|name| name.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(str::to_owned)
        .collect()
}

/// One value cell for one token, as the tokens Theme holds for it. Most cells are one value; a
/// few describe several, which Theme holds as separate tokens named after the designed one:
/// - a shadow, ``offset 0 8, blur 24, `rgba(…)` ``: `<name>OffsetX`, `OffsetY`, `Blur`, `Color`;
/// - a button, `30 tall, padding 0 12, 13/500`: `<name>Height`, `Padding` (horizontal; the
///   vertical padding must be 0), `Font`, `Weight`;
/// - an inset in CSS order, `10 10 10 16` or `22 28` (only for `…Padding` tokens):
///   `<name>Top`, `Right`, `Bottom`, `Left`;
/// - another colour at an alpha, `` `window` at 0.45 ``: one token.
fn token_values(name: &str, cell: &str, line: &str) -> Vec<(String, Designed)> {
    let cell = cell.trim();
    let number = |text: &str| -> f64 {
        text.trim()
            .parse()
            .unwrap_or_else(|_| panic!("a number expected, not {text:?}: {line}"))
    };
    if let Some(rest) = cell.strip_prefix("offset ") {
        let parts: Vec<&str> = rest.split(", ").collect();
        let [offset, blur, colour] = parts[..] else {
            panic!("a shadow is `offset x y, blur b, colour`: {line}")
        };
        let [x, y] = offset.split_whitespace().collect::<Vec<_>>()[..] else {
            panic!("an offset is two numbers: {line}")
        };
        let blur = blur
            .strip_prefix("blur ")
            .unwrap_or_else(|| panic!("a blur expected: {line}"));
        let Some(Designed::Colour(colour)) = designed_value(colour) else {
            panic!("a shadow colour expected: {line}")
        };
        return vec![
            (format!("{name}OffsetX"), Designed::Number(number(x))),
            (format!("{name}OffsetY"), Designed::Number(number(y))),
            (format!("{name}Blur"), Designed::Number(number(blur))),
            (format!("{name}Color"), Designed::Colour(colour)),
        ];
    }
    if let Some((height, rest)) = cell.split_once(" tall, padding ") {
        let (padding, font) = rest
            .split_once(", ")
            .unwrap_or_else(|| panic!("a button is `h tall, padding v h, size/weight`: {line}"));
        let [vertical, horizontal] = padding.split_whitespace().collect::<Vec<_>>()[..] else {
            panic!("a button's padding is two numbers: {line}")
        };
        assert!(
            number(vertical) == 0.0,
            "a button has no vertical padding: {line}"
        );
        let (size, weight) = font
            .split_once('/')
            .unwrap_or_else(|| panic!("a button's type is size/weight: {line}"));
        return vec![
            (format!("{name}Height"), Designed::Number(number(height))),
            (
                format!("{name}Padding"),
                Designed::Number(number(horizontal)),
            ),
            (format!("{name}Font"), Designed::Number(number(size))),
            (format!("{name}Weight"), Designed::Number(number(weight))),
        ];
    }
    if let Some((token, alpha)) = cell.split_once(" at ") {
        let [token] = &token_names(token)[..] else {
            panic!("one token before \"at\": {line}")
        };
        return vec![(
            name.to_owned(),
            Designed::Faded(token.clone(), number(alpha)),
        )];
    }
    let words: Vec<&str> = cell
        .split(" (")
        .next()
        .unwrap_or(cell)
        .split_whitespace()
        .collect();
    if words.len() > 1 && words.iter().all(|word| word.parse::<u32>().is_ok()) {
        assert!(
            name.ends_with("Padding"),
            "several numbers for a token that is not a padding: {line}"
        );
        let values: Vec<f64> = words.iter().map(|word| number(word)).collect();
        let (top, right, bottom, left) = match values[..] {
            [vertical, horizontal] => (vertical, horizontal, vertical, horizontal),
            [top, horizontal, bottom] => (top, horizontal, bottom, horizontal),
            [top, right, bottom, left] => (top, right, bottom, left),
            _ => panic!("an inset has two to four numbers: {line}"),
        };
        return [
            ("Top", top),
            ("Right", right),
            ("Bottom", bottom),
            ("Left", left),
        ]
        .into_iter()
        .map(|(side, value)| (format!("{name}{side}"), Designed::Number(value)))
        .collect();
    }
    let value = designed_value(cell).unwrap_or_else(|| panic!("{line}"));
    vec![(name.to_owned(), value)]
}

/// A value a §2 table defines: the token, the dumps it applies to, the value, and the
/// subsection (`2.1` ...) it is in.
type DesignToken = (String, Mode, Designed, String);

/// The columns of a token table that describe rather than define. Any other column must be a
/// mode the parser knows; a new kind of column fails the test instead of being skipped.
const DESCRIPTION_COLUMNS: &[&str] = &["Used for", "Typical use", "Weights", ""];

/// Rows of token tables that describe a shape rather than define a token, by their first cell.
const NOT_TOKENS: &[&str] = &["round"];

/// The mode a value column of a token table applies to.
fn column_mode(column: &str) -> Option<Mode> {
    match column {
        "Dark" => Some(Mode::Dark),
        "Light" => Some(Mode::Light),
        "Compact" => Some(Mode::Compact),
        "px" | "Value" | "Size / line" => Some(Mode::Every),
        c if c.starts_with("Comfortable") => Some(Mode::Comfortable),
        c if DESCRIPTION_COLUMNS.contains(&c) => None,
        c => panic!("DESIGN.md §2 has a token column this test does not know: {c:?}"),
    }
}

/// Every token DESIGN.md's §2 tables define, with the modes it applies to.
fn design_tokens(design: &str) -> Vec<DesignToken> {
    let section_text = design
        .split("\n## 2.")
        .nth(1)
        .and_then(|rest| rest.split("\n## 3.").next())
        .expect("DESIGN.md has a §2");
    let mut tokens = Vec::new();
    let mut section = String::new();
    let mut header: Option<Vec<String>> = None;
    for line in section_text.lines() {
        let line = line.trim();
        if let Some(heading) = line.strip_prefix("### ") {
            heading
                .split_whitespace()
                .next()
                .expect("a numbered heading")
                .clone_into(&mut section);
        }
        if !line.starts_with('|') {
            header = None;
            continue;
        }
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        if cells.first().is_some_and(|cell| cell.starts_with("---")) {
            continue;
        }
        let Some(columns) = &header else {
            if cells.first() == Some(&"Token") {
                header = Some(cells.iter().map(|cell| (*cell).to_owned()).collect());
            } else {
                // Not a token table (contrast, accents, disabled controls): no columns to read.
                header = Some(Vec::new());
            }
            continue;
        };
        if columns.is_empty() {
            continue;
        }
        assert_eq!(
            cells.len(),
            columns.len(),
            "a row with the wrong cell count: {line}"
        );
        let names = token_names(cells[0]);
        if NOT_TOKENS.contains(&cells[0]) {
            assert!(names.is_empty(), "{line}");
            continue;
        }
        assert!(
            !names.is_empty(),
            "a token row without a token name: {line}"
        );
        for (column, cell) in columns.iter().zip(&cells).skip(1) {
            let Some(mode) = column_mode(column) else {
                continue;
            };
            let parts: Vec<&str> = cell.split(" / ").collect();
            let mut push = |name: String, value: Designed| {
                tokens.push((name, mode, value, section.clone()));
            };
            if column == "Size / line" {
                let [name] = &names[..] else {
                    panic!("one token per type row: {line}")
                };
                let [size, height] = parts[..] else {
                    panic!("`size / line` expected: {line}")
                };
                for (token, value) in [(name.clone(), size), (format!("{name}Line"), height)] {
                    push(
                        token,
                        designed_value(value).unwrap_or_else(|| panic!("{line}")),
                    );
                }
            } else if names.len() == 1
                && parts.len() == 2
                && parts[0].ends_with(" dark")
                && parts[1].ends_with(" light")
            {
                // `0.07 dark / 0.06 light`
                for (part, part_mode) in [(parts[0], Mode::Dark), (parts[1], Mode::Light)] {
                    let value = designed_value(part.rsplit_once(' ').map_or(part, |(v, _)| v))
                        .unwrap_or_else(|| panic!("{line}"));
                    tokens.push((names[0].clone(), part_mode, value, section.clone()));
                }
            } else if parts.len() == names.len() {
                for (name, part) in names.iter().zip(parts) {
                    for (token, value) in token_values(name, part, line) {
                        push(token, value);
                    }
                }
            } else {
                assert_eq!(names.len(), 1, "one value for several tokens: {line}");
                for (token, value) in token_values(&names[0], cell, line) {
                    push(token, value);
                }
            }
        }
    }
    tokens
}

/// What Theme printed for one mode: token name to a number or a colour string.
#[derive(Debug, Clone, PartialEq)]
enum Dumped {
    Number(f64),
    Text(String),
}

/// The flat JSON object `tst_ThemeTokens.qml` prints: string keys, number or string values.
fn parse_dump(json: &str) -> BTreeMap<String, Dumped> {
    let value: serde_json::Value = serde_json::from_str(json).expect("the dump is JSON");
    let object = value.as_object().expect("the dump is a JSON object");
    object
        .iter()
        .map(|(key, value)| {
            let value = match value {
                serde_json::Value::Number(number) => {
                    Dumped::Number(number.as_f64().expect("a finite number"))
                }
                serde_json::Value::String(text) => Dumped::Text(text.clone()),
                other => panic!("{key}: a number or a string expected, got {other}"),
            };
            (key.clone(), value)
        })
        .collect()
}

/// Theme's tokens in each of the four modes (`dark-comfortable` ...), printed once by
/// `tst_ThemeTokens.qml` and shared by the tests that need them.
fn theme_dumps() -> &'static BTreeMap<String, BTreeMap<String, Dumped>> {
    static DUMPS: OnceLock<BTreeMap<String, BTreeMap<String, Dumped>>> = OnceLock::new();
    DUMPS.get_or_init(|| {
        let (output, log) = run_qml_tests(&app_dir().join("qml/tests/tst_ThemeTokens.qml"));
        assert!(output.status.success(), "tst_ThemeTokens failed:\n{log}");
        let dumps: BTreeMap<String, BTreeMap<String, Dumped>> = log
            .lines()
            .filter_map(|line| line.split_once("THEME-TOKENS ").map(|(_, rest)| rest))
            .map(|rest| {
                let (mode, json) = rest.split_once(' ').expect("mode and tokens");
                (mode.to_owned(), parse_dump(json))
            })
            .collect();
        assert_eq!(dumps.len(), 4, "four modes dumped:\n{log}");
        dumps
    })
}

fn matches(designed: &Designed, actual: &Dumped, dump: &BTreeMap<String, Dumped>) -> bool {
    match (designed, actual) {
        (Designed::Number(expected), Dumped::Number(actual)) => (expected - actual).abs() < 1e-9,
        (Designed::Colour(expected), Dumped::Text(actual)) => {
            hex_colour(actual).is_some_and(|actual| {
                // Qt prints 8 bits a channel; DESIGN's alphas have two decimals.
                expected
                    .iter()
                    .zip(actual)
                    .all(|(e, a)| (e - a).abs() <= 0.5 / 255.0 + 1e-9)
            })
        }
        (Designed::Same(other), actual) => dump.get(other) == Some(actual),
        (Designed::Faded(other, alpha), Dumped::Text(actual)) => {
            let Some(Dumped::Text(base)) = dump.get(other) else {
                return false;
            };
            match (hex_colour(base), hex_colour(actual)) {
                (Some(base), Some(actual)) => {
                    let expected = [base[0], base[1], base[2], *alpha];
                    expected
                        .iter()
                        .zip(actual)
                        .all(|(e, a)| (e - a).abs() <= 0.5 / 255.0 + 1e-9)
                }
                _ => false,
            }
        }
        _ => false,
    }
}

/// Theme's values that DESIGN.md describes in words rather than in a token table, each with
/// where. A new value in Theme must either appear in a table or be added here with its reason.
const THEME_EXTRAS: &[(&str, &str)] = &[
    ("freeBusy", "§2.16: `muted` over `pane` by `freeBusyMix`"),
    (
        "freeSecond",
        "§2.16: `muted` over `pane` by `freeSecondMix`",
    ),
    (
        "none",
        "§2.1: no fill; the one name for transparent, so no colour is written inline",
    ),
    (
        "shadowBlurMax",
        "§2.9: MultiEffect's blurMax 64, shadowBlur = blur / 64",
    ),
    (
        "roomyBoxPaddingVertical",
        "§2.12 copyBoxPadding: 12 14 when holding an account; §3.3 consent message, padding 12 14",
    ),
    (
        "roomyBoxPaddingHorizontal",
        "§2.12 copyBoxPadding: 12 14 when holding an account; §3.3 consent message, padding 12 14",
    ),
    (
        "kbdPaddingVertical",
        "the §3.10 drawing: `kbd` padding 1 5 (no DESIGN table has it yet)",
    ),
    (
        "kbdPaddingHorizontal",
        "the §3.10 drawing: `kbd` padding 1 5 (no DESIGN table has it yet)",
    ),
    ("borderWidth", "§2.1: borders and outlines are 1 px"),
    (
        "focusRingOffset",
        "§2.7 focusRingWidth: drawn 1 px outside the control",
    ),
    ("weightRegular", "§2.4 Weights column: 400"),
    ("weightMedium", "§2.4 Weights column: 500"),
    ("weightSemiBold", "§2.4 Weights column: 600"),
    (
        "fadeNormal",
        "§2.8: fades stay at durationFast with reduced motion",
    ),
    (
        "moveNormal",
        "§2.8: movement is instant with reduced motion",
    ),
    ("moveSlow", "§2.8: movement is instant with reduced motion"),
    (
        "spinnerTurn",
        "§2.8: the spinner turns once a second, linear",
    ),
    ("menuGap", "§3.10 the row's menu: gap 1"),
    (
        "appMarkEnvelope",
        "§2.11: halfway between accentFill and accentOn",
    ),
    (
        "textMarked",
        "§3.45: text that is chosen, in a contrast theme",
    ),
    (
        "textMarkedOn",
        "§3.45: text that is chosen, in a contrast theme",
    ),
    ("floatingFrame", "§3.45: contrastFrame, or borderWidth"),
    ("titleArea", "§3.45: headerHeightWindows, or headerHeight"),
    (
        "macButtonsWidth",
        "§3.46: what the Mac's own three buttons need, until it says where they end",
    ),
    (
        "monoWrapLine",
        "§3.3 state 8: the Details lines in `mono` 13, line height 1.5",
    ),
];

/// How many values each §2 subsection's tables define. The parser fails on anything it does not
/// understand; this catches a table it never reached. A table that grows changes its count here.
const DESIGN_TOKEN_COUNTS: &[(&str, usize)] = &[
    ("2.1", 72),
    ("2.4", 28),
    ("2.5", 17),
    ("2.6", 10),
    ("2.7", 113),
    ("2.8", 5),
    ("2.9", 16),
    ("2.12", 131),
    ("2.13", 83),
    ("2.14", 14),
    ("2.15", 56),
    ("2.15a", 8),
    ("2.16", 94),
];

#[test]
fn theme_matches_design() {
    let design = fs::read_to_string(app_dir().join("../docs/DESIGN.md")).expect("DESIGN.md");
    let designed = design_tokens(&design);
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (.., section) in &designed {
        *counts.entry(section.as_str()).or_default() += 1;
    }
    let expected: BTreeMap<&str, usize> = DESIGN_TOKEN_COUNTS.iter().copied().collect();
    assert_eq!(counts, expected, "values read from each §2 subsection");
    let dumps = theme_dumps();

    let mut problems = Vec::new();
    for (name, mode, value, _) in &designed {
        for (dump_name, dump) in dumps.iter().filter(|(dump, _)| mode.covers(dump)) {
            match dump.get(name) {
                None => problems.push(format!("{name} is in DESIGN.md but not in Theme")),
                Some(actual) if !matches(value, actual, dump) => problems.push(format!(
                    "{name} ({dump_name}): Theme has {actual:?}, DESIGN.md says {value:?}"
                )),
                Some(_) => {}
            }
        }
    }

    let designed_names: BTreeSet<&str> = designed.iter().map(|(name, ..)| name.as_str()).collect();
    let extras: BTreeSet<&str> = THEME_EXTRAS.iter().map(|&(name, _)| name).collect();
    for name in dumps["light-comfortable"].keys() {
        if name.starts_with("Easing.") {
            continue;
        }
        if !designed_names.contains(name.as_str()) && !extras.contains(name.as_str()) {
            problems.push(format!(
                "{name} is in Theme but in no DESIGN.md table and not in THEME_EXTRAS"
            ));
        }
    }
    for name in extras {
        if designed_names.contains(name) {
            problems.push(format!(
                "{name} is in a DESIGN.md table; drop it from THEME_EXTRAS"
            ));
        }
    }
    problems.sort();
    problems.dedup();
    assert!(
        problems.is_empty(),
        "Theme and DESIGN.md disagree:\n{}",
        problems.join("\n")
    );
}

#[test]
fn design_values_are_read_as_written() {
    assert_eq!(designed_value("100 ms"), Some(Designed::Number(100.0)));
    assert_eq!(
        designed_value("10 s (choices 0, 5, 10, 20, 30)"),
        Some(Designed::Number(10_000.0))
    );
    assert_eq!(
        designed_value("32 (`avatarSm`)"),
        Some(Designed::Number(32.0))
    );
    assert_eq!(
        designed_value("= `accent`"),
        Some(Designed::Same("accent".to_owned()))
    );
    assert_eq!(
        designed_value("`Easing.OutCubic`"),
        Some(Designed::Same("Easing.OutCubic".to_owned()))
    );
    assert_eq!(
        designed_value("`#ff0080`"),
        Some(Designed::Colour([1.0, 0.0, 128.0 / 255.0, 1.0]))
    );
    assert_eq!(
        designed_value("`rgba(0,0,0,0.40)`"),
        Some(Designed::Colour([0.0, 0.0, 0.0, 0.4]))
    );
    assert_eq!(
        hex_colour("#80ffffff"),
        Some([1.0, 1.0, 1.0, 128.0 / 255.0])
    );
    assert_eq!(
        token_names("`iconSm` / `icon` / `iconLg`"),
        ["iconSm", "icon", "iconLg"]
    );
    assert_eq!(
        token_names("`messageRowPadding` (vertical; horizontal is always 12)"),
        ["messageRowPadding"]
    );
}

// --- Contrast against DESIGN.md §2.2 ------------------------------------------------------------

/// WCAG 2.x relative luminance of an opaque colour.
fn luminance(colour: [f64; 4]) -> f64 {
    let channel = |value: f64| {
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(colour[0]) + 0.7152 * channel(colour[1]) + 0.0722 * channel(colour[2])
}

/// `top` drawn over the opaque `base`, as Qt Quick blends it.
fn over(top: [f64; 4], base: [f64; 4]) -> [f64; 4] {
    let a = top[3];
    [
        top[0] * a + base[0] * (1.0 - a),
        top[1] * a + base[1] * (1.0 - a),
        top[2] * a + base[2] * (1.0 - a),
        1.0,
    ]
}

/// WCAG 2.x contrast ratio.
fn contrast(foreground: [f64; 4], background: [f64; 4]) -> f64 {
    let (a, b) = (luminance(foreground), luminance(background));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// What a foreground is drawn on: a surface token, or an overlay token drawn over one.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Ground {
    overlay: Option<String>,
    base: String,
}

impl Ground {
    fn plain(base: &str) -> Self {
        Self {
            overlay: None,
            base: base.to_owned(),
        }
    }

    fn colour(&self, dump: &BTreeMap<String, Dumped>) -> [f64; 4] {
        let base = dumped_colour(dump, &self.base);
        self.overlay
            .as_ref()
            .map_or(base, |overlay| over(dumped_colour(dump, overlay), base))
    }
}

impl std::fmt::Display for Ground {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.overlay {
            Some(overlay) => write!(f, "{overlay} over {}", self.base),
            None => write!(f, "{}", self.base),
        }
    }
}

fn dumped_colour(dump: &BTreeMap<String, Dumped>, name: &str) -> [f64; 4] {
    match dump.get(name) {
        Some(Dumped::Text(text)) => {
            hex_colour(text).unwrap_or_else(|| panic!("{name} is not a colour: {text}"))
        }
        other => panic!("{name} is not a colour token: {other:?}"),
    }
}

/// One ratio DESIGN.md §2.2 states.
#[derive(Debug, Clone, PartialEq)]
struct StatedRatio {
    theme: String,
    foreground: String,
    ground: Ground,
    ratio: f64,
    /// Decimals the ratio is written with.
    decimals: usize,
    /// The minimum the pair must meet; `None` for disabled things, which WCAG exempts.
    minimum: Option<f64>,
    /// Marked ✗: the pair fails 4.5:1 and `replacement` is drawn instead.
    replacement: Option<String>,
}

/// The grounds of a contrast column: "on `pane` / `raised`", "on `hover` over `window` / `pane`".
fn contrast_column(header: &str) -> Vec<Ground> {
    let rest = header
        .strip_prefix("on ")
        .unwrap_or_else(|| panic!("a contrast column starts with \"on\": {header}"));
    let (overlay, bases) = match rest.split_once(" over ") {
        Some((overlay, bases)) => {
            let [overlay] = &token_names(overlay)[..] else {
                panic!("one overlay: {header}")
            };
            (Some(overlay.clone()), bases)
        }
        None => (None, rest),
    };
    let bases = token_names(bases);
    assert!(!bases.is_empty(), "no ground: {header}");
    assert_eq!(
        rest.matches('`').count(),
        2 * (bases.len() + usize::from(overlay.is_some())),
        "unread words in {header}"
    );
    bases
        .into_iter()
        .map(|base| Ground {
            overlay: overlay.clone(),
            base,
        })
        .collect()
}

/// A ratio as written ("5.05") with its number of decimals.
fn written_ratio(text: &str) -> (f64, usize) {
    let text = text.trim();
    let ratio = text
        .parse()
        .unwrap_or_else(|_| panic!("a ratio expected: {text:?}"));
    (ratio, text.split_once('.').map_or(0, |(_, d)| d.len()))
}

/// Reads one contrast cell for the given grounds. Forms: `–` or empty (not stated), `7.2`,
/// `4.7 / 5.0` (one per ground), a failing pair `**4.3 ✗** → ` followed by its replacement in
/// backticks, and a parenthesis with `measured`, `6.1 over ` and a ground (the column's overlay
/// on another ground), or `hover on ` and `press on ` a fill (a primary button's states on `accentFill`).
fn contrast_cell(cell: &str, grounds: &[Ground]) -> Vec<(Ground, f64, usize, Option<String>)> {
    let cell = cell.trim();
    if cell.is_empty() || cell == "–" {
        return Vec::new();
    }
    // `4.54 (measured) / 4.9`: the marker on one of a pair's values says only where it came from.
    let cell = cell.replace(" (measured) / ", " / ");
    let cell = cell.as_str();
    let (main, note) = match cell.split_once(" (") {
        Some((main, note)) => (
            main,
            Some(
                note.strip_suffix(')')
                    .unwrap_or_else(|| panic!("unclosed parenthesis: {cell}")),
            ),
        ),
        None => (cell, None),
    };
    let mut stated = Vec::new();
    if let Some(failing) = main.strip_prefix("**") {
        let (value, replacement) = failing
            .split_once(" ✗** → ")
            .unwrap_or_else(|| panic!("a failing pair names its replacement: {cell}"));
        let [replacement] = &token_names(replacement)[..] else {
            panic!("one replacement: {cell}")
        };
        let (ratio, decimals) = written_ratio(value);
        for ground in grounds {
            stated.push((ground.clone(), ratio, decimals, Some(replacement.clone())));
        }
    } else {
        let values: Vec<&str> = main.split(" / ").collect();
        if values.len() == grounds.len() {
            for (ground, value) in grounds.iter().zip(values) {
                let (ratio, decimals) = written_ratio(value);
                stated.push((ground.clone(), ratio, decimals, None));
            }
        } else if let [value] = values[..] {
            let (ratio, decimals) = written_ratio(value);
            for ground in grounds {
                stated.push((ground.clone(), ratio, decimals, None));
            }
        } else {
            panic!(
                "{} values for {} grounds: {cell}",
                values.len(),
                grounds.len()
            );
        }
    }
    if let Some(note) = note {
        stated.extend(contrast_notes(note, grounds, cell));
    }
    stated
}

/// The parenthesis of a contrast cell: `measured`, a ground the column's overlay is also stated
/// over (``6.1 over `pane` ``), and a primary button's states (`hover on <fill> 5.5`, `press on <fill> 7.5`).
fn contrast_notes(
    note: &str,
    grounds: &[Ground],
    cell: &str,
) -> Vec<(Ground, f64, usize, Option<String>)> {
    let mut stated = Vec::new();
    for part in note.split(", ") {
        let part = part.trim();
        if part == "measured" {
            continue;
        }
        // A primary button's states (§2.1), each a fill of its own: `hover on \`accentFillHover\` 5.5`,
        // `press on \`accentFillPress\` 7.5`.
        if let Some(rest) = ["hover on ", "press on "]
            .iter()
            .find_map(|state| part.strip_prefix(state))
        {
            let [ground] = grounds else {
                panic!("states on one ground: {cell}")
            };
            assert_eq!(
                ground,
                &Ground::plain("accentFill"),
                "states are stated on accentFill: {cell}"
            );
            let (fill, value) = rest
                .rsplit_once(' ')
                .unwrap_or_else(|| panic!("`<state> on <fill> <ratio>`: {cell}"));
            let [fill] = &token_names(fill)[..] else {
                panic!("one fill: {cell}")
            };
            let (ratio, decimals) = written_ratio(value);
            stated.push((Ground::plain(fill), ratio, decimals, None));
            continue;
        }
        if let Some((value, base)) = part.split_once(" over ") {
            let [ground] = grounds else {
                panic!("another ground for one column ground: {cell}")
            };
            let [base] = &token_names(base)[..] else {
                panic!("one ground: {cell}")
            };
            assert!(
                ground.overlay.is_some(),
                "\"over\" needs an overlay column: {cell}"
            );
            let (ratio, decimals) = written_ratio(value);
            let ground = Ground {
                overlay: ground.overlay.clone(),
                base: base.clone(),
            };
            stated.push((ground, ratio, decimals, None));
            continue;
        }
        panic!("a contrast note this test does not know: {part:?} in {cell}");
    }
    stated
}

/// The minimum a foreground row needs, from how §2.2 labels it: icons and the focus ring are UI
/// parts (3:1), disabled things are exempt, the rest is body text (4.5:1).
fn contrast_minimum(first_cell: &str, foreground: &str) -> Option<f64> {
    let label = first_cell.split('`').next_back().unwrap_or_default().trim();
    match (foreground, label) {
        (_, "(disabled)") => None,
        ("focusRing", "") | (_, "(icons)") => Some(3.0),
        (_, "" | "on") => Some(4.5),
        _ => panic!("a contrast row label this test does not know: {first_cell}"),
    }
}

/// Every ratio of DESIGN.md §2.2's Dark and Light tables.
fn stated_ratios(design: &str) -> Vec<StatedRatio> {
    let section = design
        .split("\n### 2.2 ")
        .nth(1)
        .and_then(|rest| rest.split("\n### 2.3 ").next())
        .expect("DESIGN.md has a §2.2");
    let mut stated = Vec::new();
    let mut theme: Option<&str> = None;
    let mut columns: Option<Vec<Vec<Ground>>> = None;
    for line in section.lines() {
        let line = line.trim();
        match line {
            "**Dark**" => theme = Some("dark"),
            "**Light**" => theme = Some("light"),
            _ if line.starts_with("**") => theme = None,
            _ => {}
        }
        if !line.starts_with('|') {
            columns = None;
            continue;
        }
        let Some(theme) = theme else { continue };
        let cells: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        if cells[0].starts_with("---") {
            continue;
        }
        let Some(grounds) = &columns else {
            assert_eq!(cells[0], "Foreground", "a contrast table's header: {line}");
            columns = Some(
                cells[1..]
                    .iter()
                    .map(|cell| contrast_column(cell))
                    .collect(),
            );
            continue;
        };
        assert_eq!(cells.len(), grounds.len() + 1, "cell count: {line}");
        let names = token_names(cells[0]);
        let (foreground, row_ground) = match &names[..] {
            [foreground] => (foreground.clone(), None),
            // "`accentOn` on `accent`": one value, on that ground.
            [foreground, ground] => (foreground.clone(), Some(Ground::plain(ground))),
            _ => panic!("a contrast row names its foreground: {line}"),
        };
        let minimum = contrast_minimum(cells[0], &foreground);
        let mut found = 0;
        for (index, (cell, column)) in cells[1..].iter().zip(grounds).enumerate() {
            let column = match &row_ground {
                Some(ground) => {
                    if index > 0 {
                        assert!(cell.is_empty(), "one value on its own ground: {line}");
                        continue;
                    }
                    vec![ground.clone()]
                }
                None => column.clone(),
            };
            for (ground, ratio, decimals, replacement) in contrast_cell(cell, &column) {
                found += 1;
                stated.push(StatedRatio {
                    theme: theme.to_owned(),
                    foreground: foreground.clone(),
                    ground,
                    ratio,
                    decimals,
                    minimum,
                    replacement,
                });
            }
        }
        assert!(found > 0, "a contrast row without a ratio: {line}");
    }
    stated
}

/// How many ratios DESIGN.md §2.2 states for each theme: the parser must have reached every
/// table. A row or column that is added changes its count here.
const STATED_RATIO_COUNTS: &[(&str, usize)] = &[("dark", 77), ("light", 75)];

/// Every text and background pair DESIGN.md §2.2 lists, in both themes, measured on Theme's own
/// colours (blue, the default accent): each pair meets its minimum, a pair marked ✗ still fails
/// 4.5:1 and its replacement passes, and every stated ratio is the measured one rounded to the
/// decimals it is written with. A difference means DESIGN.md is wrong and is corrected there.
#[test]
fn theme_contrast() {
    let design = fs::read_to_string(app_dir().join("../docs/DESIGN.md")).expect("DESIGN.md");
    let stated = stated_ratios(&design);
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for ratio in &stated {
        *counts.entry(ratio.theme.as_str()).or_default() += 1;
    }
    let expected: BTreeMap<&str, usize> = STATED_RATIO_COUNTS.iter().copied().collect();
    assert_eq!(counts, expected, "ratios read from §2.2");

    let dumps = theme_dumps();
    let mut problems = Vec::new();
    let mut report = String::new();
    for row in &stated {
        let dump = &dumps[&format!("{}-comfortable", row.theme)];
        let ground = row.ground.colour(dump);
        let measured = contrast(dumped_colour(dump, &row.foreground), ground);
        let pair = format!("{}: {} on {}", row.theme, row.foreground, row.ground);
        let decimals = row.decimals;
        let _ = writeln!(
            report,
            "{pair} = {measured:.2} (DESIGN.md {:.decimals$})",
            row.ratio
        );
        // Half a unit of the last written decimal is rounding.
        let tolerance = 0.5 / 10_f64.powi(i32::try_from(decimals).expect("few decimals")) + 1e-9;
        if (measured - row.ratio).abs() > tolerance {
            problems.push(format!(
                "{pair} measures {measured:.3}:1, DESIGN.md says {:.decimals$}:1",
                row.ratio
            ));
        }
        if let Some(replacement) = &row.replacement {
            if measured >= 4.5 {
                problems.push(format!(
                    "{pair} is {measured:.2}:1: DESIGN.md records it as failing, which is no \
                     longer true"
                ));
            }
            let replaced = contrast(dumped_colour(dump, replacement), ground);
            let minimum = row.minimum.expect("a replaced pair has a minimum");
            let _ = writeln!(report, "{pair} → {replacement} = {replaced:.2}");
            if replaced < minimum {
                problems.push(format!(
                    "{pair}: the replacement {replacement} is {replaced:.2}:1, below {minimum}:1"
                ));
            }
        } else if let Some(minimum) = row.minimum
            && measured < minimum
        {
            problems.push(format!("{pair} is {measured:.2}:1, below {minimum}:1"));
        }
    }
    println!("{report}");
    assert!(
        problems.is_empty(),
        "DESIGN.md §2.2 and Theme disagree:\n{}",
        problems.join("\n")
    );
}

/// What §2.2 says in words under its tables: the signs of the window buttons on their circles, in every
/// state, and the mark on a switch or box that is on. All of them are UI parts (3:1).
#[test]
fn the_marks_of_controls_stand_out() {
    // Dark and light, as §2.2 writes them.
    let stated = [
        ("text", "titleButton", 7.6, 11.1),
        ("text", "titleButtonHover", 6.3, 9.7),
        ("text", "titleButtonPress", 5.7, 8.9),
        ("muted", "titleButton", 4.9, 4.3),
    ];
    let dumps = theme_dumps();
    for (theme, light) in [("dark", false), ("light", true)] {
        let dump = &dumps[&format!("{theme}-comfortable")];
        for (sign, circle, in_dark, in_light) in stated {
            let ground = Ground {
                overlay: Some(circle.to_owned()),
                base: "window".to_owned(),
            };
            let measured = contrast(dumped_colour(dump, sign), ground.colour(dump));
            let ratio = if light { in_light } else { in_dark };
            assert!(
                (measured - ratio).abs() < 0.05 + 1e-9,
                "{theme}: {sign} on {ground} measures {measured:.3}:1, §2.2 says {ratio}:1"
            );
            assert!(measured >= 3.0);
        }
        let on = dumped_colour(dump, "controlOn");
        for beside in ["accentOn", "window"] {
            let measured = contrast(on, dumped_colour(dump, beside));
            assert!(
                measured >= 3.0,
                "{theme}: controlOn beside {beside}: {measured:.2}"
            );
        }
    }
}

#[test]
fn contrast_is_wcag() {
    let black = [0.0, 0.0, 0.0, 1.0];
    let white = [1.0, 1.0, 1.0, 1.0];
    assert!((contrast(black, white) - 21.0).abs() < 1e-9);
    assert!((contrast(white, white) - 1.0).abs() < 1e-9);
    // #767676 on white is the classic 4.54:1.
    let grey = hex_colour("#767676").unwrap();
    assert!((contrast(grey, white) - 4.54).abs() < 0.005);
    let half = over([1.0, 1.0, 1.0, 0.5], black);
    assert!((half[0] - 0.5).abs() < 1e-9);
    assert!((half[3] - 1.0).abs() < f64::EPSILON);
}

#[test]
fn contrast_cells_are_read_as_written() {
    let window = Ground::plain("window");
    let pane = Ground::plain("pane");
    let hover = |base: &str| Ground {
        overlay: Some("hover".to_owned()),
        base: base.to_owned(),
    };
    assert_eq!(
        contrast_column("on `window`"),
        std::slice::from_ref(&window)
    );
    assert_eq!(
        contrast_column("on `pane` / `raised`"),
        [pane.clone(), Ground::plain("raised")]
    );
    assert_eq!(
        contrast_column("on `hover` over `window` / `pane`"),
        [hover("window"), hover("pane")]
    );
    assert_eq!(
        contrast_cell("–", std::slice::from_ref(&window)),
        Vec::new()
    );
    assert_eq!(contrast_cell("", std::slice::from_ref(&window)), Vec::new());
    assert_eq!(
        contrast_cell("5.05 (measured)", std::slice::from_ref(&window)),
        [(window.clone(), 5.05, 2, None)]
    );
    assert_eq!(
        contrast_cell("4.7 / 5.0", &[hover("window"), hover("pane")]),
        [
            (hover("window"), 4.7, 1, None),
            (hover("pane"), 5.0, 1, None)
        ]
    );
    assert_eq!(
        contrast_cell("4.54 (measured) / 4.9", &[hover("window"), hover("pane")]),
        [
            (hover("window"), 4.54, 2, None),
            (hover("pane"), 4.9, 1, None)
        ]
    );
    assert_eq!(
        contrast_cell("11.3", &[window.clone(), pane.clone()]),
        [
            (window.clone(), 11.3, 1, None),
            (pane.clone(), 11.3, 1, None)
        ]
    );
    assert_eq!(
        contrast_cell("**4.3 ✗** → `textSoft`", std::slice::from_ref(&window)),
        [(window.clone(), 4.3, 1, Some("textSoft".to_owned()))]
    );
    assert_eq!(
        contrast_cell("5.6 (6.1 over `window`)", &[hover("pane")]),
        [
            (hover("pane"), 5.6, 1, None),
            (hover("window"), 6.1, 1, None)
        ]
    );
    let fill = Ground::plain("accentFill");
    assert_eq!(
        contrast_cell(
            "6.3 (hover on `accentFillHover` 5.5, press on `accentFillPress` 7.5, measured)",
            std::slice::from_ref(&fill)
        ),
        [
            (fill, 6.3, 1, None),
            (Ground::plain("accentFillHover"), 5.5, 1, None),
            (Ground::plain("accentFillPress"), 7.5, 1, None),
        ]
    );
    assert_eq!(contrast_minimum("`text`", "text"), Some(4.5));
    assert_eq!(contrast_minimum("`warning` (icons)", "warning"), Some(3.0));
    assert_eq!(contrast_minimum("`focusRing`", "focusRing"), Some(3.0));
    assert_eq!(contrast_minimum("`faint` (disabled)", "faint"), None);
    assert_eq!(
        contrast_minimum("`accentOn` on `accentFill`", "accentOn"),
        Some(4.5)
    );
}

#[test]
#[should_panic(expected = "a contrast note this test does not know")]
fn an_unknown_contrast_note_fails() {
    let _ = contrast_cell("5.0 (roughly)", &[Ground::plain("window")]);
}

#[test]
#[should_panic(expected = "a token column this test does not know")]
fn an_unknown_token_column_fails() {
    let _ = column_mode("Sepia");
}
