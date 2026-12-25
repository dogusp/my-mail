//! What Windows' uninstaller has my-mail do before it goes, when the user wants nothing to stay
//! (`packaging/windows/my-mail.iss`). Only a program can take its secrets out of the Credential Manager, and only my-mail
//! knows which files are its own: the uninstaller itself deletes nothing outside the program's folder.

use std::ffi::OsString;
use std::fs;
use std::io::{self, ErrorKind};
use std::path::Path;

use my_mail_system::ours::{Kind, Ours, Precious};

use crate::made::InData;

/// What the uninstaller starts my-mail for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Whether the user has private keys here, so that the question names them.
    HasKeys,
    /// To remove everything but private keys: the user wasn't asked about them.
    RemoveMail,
    /// To remove everything. The user was told of the keys and said yes.
    RemoveMailAndKeys,
}

/// Not in `--help`: nobody is meant to type them.
const OPTIONS: [(&str, Asked); 3] = [
    ("--has-keys", Asked::HasKeys),
    ("--remove-everything", Asked::RemoveMail),
    ("--remove-everything-and-keys", Asked::RemoveMailAndKeys),
];

/// Whether this is one of those starts: the option alone, so that no link or other option can bring it along.
pub(crate) fn asked(arguments: impl IntoIterator<Item = OsString>) -> Option<Asked> {
    let mut arguments = arguments.into_iter().skip(1);
    let only = arguments.next()?;
    if arguments.next().is_some() {
        return None;
    }
    let mut options = OPTIONS.into_iter();
    options
        .find(|(name, _)| only == *name)
        .map(|(_, asked)| asked)
}

/// Does it. The exit code is the answer.
#[cfg(windows)]
pub(crate) fn answer(asked: Asked) -> std::process::ExitCode {
    match asked {
        Asked::HasKeys => has_keys().into(),
        Asked::RemoveMail => remove_everything(false),
        Asked::RemoveMailAndKeys => remove_everything(true),
    }
}

/// 0: no private key is here. 1: there is one. 2: it could not be found out.
#[cfg(windows)]
fn has_keys() -> u8 {
    let folder = match my_mail_core::default_data_directory() {
        Ok(folder) => folder,
        Err(error) => {
            tracing::error!(%error, "it could not be found out whether there are keys");
            return code_of(Precious::Unknown);
        }
    };
    // One that runs may be making a key right now.
    let alone = my_mail_core::Alone::take(&folder);
    let precious = match alone {
        Ok(Some(_)) => precious(&folder),
        _ => Precious::Unknown,
    };
    code_of(precious)
}

/// What `my-mail.iss` understands.
const fn code_of(precious: Precious) -> u8 {
    match precious {
        Precious::None => 0,
        Precious::There => 1,
        Precious::Unknown => 2,
    }
}

/// What the exit code says besides what is left: nothing was touched, because my-mail runs.
#[cfg(windows)]
const RUNS: u8 = 4;

/// Removes the sign-ins and the mail, and private keys `with_keys` or if there are none. The exit code says what is left: 1 for sign-ins, 2 for mail or anything else in its
/// folder, 3 for both; or [`RUNS`].
#[cfg(windows)]
fn remove_everything(with_keys: bool) -> std::process::ExitCode {
    // On Windows everything is in this one.
    let folder = match my_mail_core::default_data_directory() {
        Ok(folder) => folder,
        Err(error) => {
            tracing::error!(%error, "nothing was removed");
            return 3.into();
        }
    };
    let alone = match my_mail_core::Alone::take(&folder) {
        Ok(Some(alone)) => alone,
        Ok(None) => return RUNS.into(),
        Err(error) => {
            tracing::error!(kind = %error.kind(), "it could not be found out whether my-mail runs");
            return 3.into();
        }
    };
    let mut left = 0;
    let keys_stay = !with_keys && precious(&folder) != Precious::None;
    let which = if keys_stay {
        my_mail_core::WhichSecrets::AllButKeys
    } else {
        my_mail_core::WhichSecrets::All
    };
    if let Err(error) = my_mail_core::remove_all_secrets(which) {
        tracing::error!(%error, "the secrets could not be removed");
        left += 1;
    }
    if let Err(error) = remove_mail(&folder, with_keys) {
        tracing::error!(kind = %error.kind(), "the mail could not be removed, or not all of it");
        left += 2;
    }
    // Until here nobody else could begin to run.
    drop(alone);
    left.into()
}

/// Removes my-mail's files from its folder, by the names they are made with ([`my_mail_system::ours`]), then the folder.
/// Private keys go only `with_keys`, or if it is certain that there are none. What has another name stays, and in a folder without a database of ours everything does: it is somebody else's.
/// The very last is the lock: whoever starts my-mail meanwhile finds it held, or an empty folder.
///
/// An error whenever something stays behind, whosever it is.
fn remove_mail(folder: &Path, with_keys: bool) -> io::Result<()> {
    match fs::symlink_metadata(folder) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        // A link's other end is nobody's to empty.
        Ok(found) if !found.is_dir() => return Err(ErrorKind::NotADirectory.into()),
        found => found.map(drop)?,
    }
    if !my_mail_core::has_our_database(folder)? {
        return Err(io::Error::other("no database of my-mail is in the folder"));
    }
    // Its log goes before it. The removal goes on without this: it is for the next one, should this one not come to its end.
    if let Err(error) = my_mail_core::mark_our_database(folder) {
        tracing::warn!(kind = %error.kind(), "the database's log could not be taken in");
    }
    for one in made() {
        let place = folder.join(one.name);
        match one.kind {
            Kind::Folder(ours) => remove_named(&place, ours)?,
            Kind::Precious(ours, is_there) if with_keys || is_there(&place) == Precious::None => {
                remove_named(&place, ours)?;
            }
            Kind::Everything if is_folder(&place)? => fs::remove_dir_all(&place)?,
            _ => {}
        }
    }
    for name in files() {
        remove_file(&folder.join(name))?;
    }
    fs::remove_dir(folder)
}

/// Whether something in the folder can't be brought back by anybody: private keys.
fn precious(folder: &Path) -> Precious {
    let all = made().filter_map(|one| match one.kind {
        Kind::Precious(_, is_there) => Some(is_there(&folder.join(one.name))),
        _ => None,
    });
    all.max().unwrap_or(Precious::None)
}

/// The files in the order they go in. The database is after all else that is the user's: if something goes wrong before, the
/// folder is still known the next time. The lock comes last: whoever starts my-mail meanwhile finds it held.
fn files() -> Vec<&'static str> {
    let held = my_mail_core::HELD_WHILE_IT_RUNS;
    made()
        .filter(|one| matches!(one.kind, Kind::File) && one.name != held)
        .map(|one| one.name)
        .chain([my_mail_core::DATABASE_FILE_NAME, held])
        .collect()
}

/// All that my-mail makes in its folder, but for the database.
fn made() -> impl Iterator<Item = Ours> {
    my_mail_core::made_in_the_folder().chain(InData::ALL.iter().copied())
}

/// Removes the files with a name of ours from `folder` and the folders of ours below it, then the folder if it is empty.
fn remove_named(folder: &Path, ours: fn(&str) -> bool) -> io::Result<()> {
    if !is_folder(folder)? {
        return Ok(());
    }
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if !entry.file_name().to_str().is_some_and(ours) {
            continue;
        }
        if entry.file_type()?.is_dir() {
            remove_named(&entry.path(), ours)?;
        } else {
            remove_file(&entry.path())?;
        }
    }
    remove_if_empty(folder)
}

/// Whether it is a folder, and no link to one.
fn is_folder(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(found) => Ok(found.is_dir()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

/// Removes a file that may not be there. A folder of that name is not ours.
fn remove_file(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_dir() => Ok(()),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn remove_if_empty(folder: &Path) -> io::Result<()> {
    match fs::remove_dir(folder) {
        Err(error) if error.kind() == ErrorKind::DirectoryNotEmpty => Ok(()),
        removed => removed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_option_alone_asks_for_it() {
        let asked = |arguments: &[&str]| super::asked(arguments.iter().map(OsString::from));
        for (option, what) in OPTIONS {
            assert_eq!(asked(&["my-mail.exe", option]), Some(what));
            for other in [
                &["my-mail.exe"][..],
                &[option],
                &["my-mail.exe", option, "mailto:a@example.com"],
                &["my-mail.exe", "mailto:a@example.com", option],
                &["my-mail.exe", &format!("mailto:?subject={option}")],
            ] {
                assert_eq!(asked(other), None, "{other:?}");
            }
        }
    }

    /// The uninstaller and my-mail are built together, but nothing else sees that they understand each other.
    #[test]
    fn the_uninstaller_asks_with_the_same_words() {
        let script = include_str!("../../packaging/windows/my-mail.iss");
        for (option, _) in OPTIONS {
            assert!(script.contains(&format!("'{option}'")), "{option}");
        }
        assert_eq!(
            [Precious::None, Precious::There, Precious::Unknown].map(code_of),
            [0, 1, 2]
        );
        assert!(script.contains("KeysAreNamed := Code = 1;"));
        // Word for word as the owner approved it (DESIGN 3.45).
        for words in [
            "This also deletes your keys for encrypted mail. ",
            "Without a backup of them, that mail can''t be read again.",
        ] {
            assert!(script.contains(words), "{words}");
        }
    }

    fn write(folder: &Path, name: &str, content: &[u8]) {
        let file = folder.join(name);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
    }

    /// Where the header of a database has the mark of its program.
    const MARK_AT: usize = 68;

    fn mark(folder: &Path) -> Vec<u8> {
        fs::read(folder.join(DATABASE)).unwrap()[MARK_AT..MARK_AT + 4].to_vec()
    }

    fn database(mark: i32) -> Vec<u8> {
        let mut header = b"SQLite format 3\0".to_vec();
        header.resize(MARK_AT, 0);
        header.extend(mark.to_be_bytes());
        header.resize(4096, 0);
        header
    }

    /// Every file and folder below, by its path.
    fn all(folder: &Path) -> Vec<String> {
        let mut found = Vec::new();
        for entry in fs::read_dir(folder).unwrap() {
            let entry = entry.unwrap();
            let name = entry.file_name().into_string().unwrap();
            if entry.file_type().unwrap().is_dir() {
                found.extend(all(&entry.path()).iter().map(|one| format!("{name}/{one}")));
            }
            found.push(name);
        }
        found.sort();
        found
    }

    const DATABASE: &str = my_mail_core::DATABASE_FILE_NAME;

    /// A folder with everything my-mail names as its own. A name that is new needs an example here.
    fn filled(folder: &Path) {
        write(folder, DATABASE, &database(my_mail_store::APPLICATION_ID));
        let body = format!("0a/{}", "0a".repeat(32));
        for one in made() {
            let inside: &[&str] = match (one.name, one.kind) {
                (name, Kind::File) => {
                    write(folder, name, b"x");
                    continue;
                }
                ("bodies", _) => &[&body, "incoming-7-9-0"],
                ("drafts", _) => &["file-12-7-0"],
                ("keys", _) => &["keys.lock", "keys.copy.lock"],
                ("withheld", _) => &["none", "12.attachment,15.refused"],
                ("spelling", _) => &["words.txt", ".tmpA1b2C3"],
                (_, Kind::Everything) => &["opened/1-2/plan.pdf", "qmlcache/a.qmlc"],
                (name, Kind::Folder(_) | Kind::Precious(..)) => {
                    panic!("what does my-mail write in {name}?")
                }
            };
            for name in inside {
                write(folder, &format!("{}/{name}", one.name), b"x");
            }
        }
    }

    #[test]
    fn nothing_of_ours_is_left() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("my-mail");
        remove_mail(&folder, false).unwrap();
        filled(&folder);
        // Held as by my-mail itself: also on Windows its name goes, and the folder with it.
        let lock = fs::File::options()
            .write(true)
            .open(folder.join(my_mail_core::HELD_WHILE_IT_RUNS))
            .unwrap();
        lock.try_lock().unwrap();
        remove_mail(&folder, false).unwrap();
        assert!(!folder.exists());
    }

    #[test]
    fn the_database_and_then_the_lock_are_the_last_to_go() {
        let order = files();
        assert_eq!(order[order.len() - 2..], [DATABASE, "lock"]);
        let all = made().filter(|one| matches!(one.kind, Kind::File));
        assert_eq!(order.len(), all.count() + 1);
    }

    /// A my-mail that begins to run for the first time and keeps everything in `folder`, as on Windows.
    fn begin(folder: &Path) -> my_mail_core::Core {
        use my_mail_core::{AppConfig, Core, CoreConfig, Density, SettingChange};

        let (core, _events) = Core::start(CoreConfig {
            application: AppConfig::default().with_state_directory(folder),
            settings: Some(folder.to_path_buf()),
            ..CoreConfig::default()
        })
        .unwrap();
        core.commands()
            .send(my_mail_core::Command::ChangeSetting(
                SettingChange::Density(Density::Compact),
            ))
            .unwrap();
        core
    }

    /// What a my-mail that was closed leaves.
    #[test]
    fn nothing_that_was_really_written_is_left() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("my-mail");
        begin(&folder).shutdown().unwrap();
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let store = my_mail_store::Store::open(&folder).await.unwrap();
            store.withhold(Vec::new()).await.unwrap();
            store.close().await.unwrap();
        });
        let words = InData::Spelling.below(&folder).join("words.txt");
        my_mail_spell::PersonalWords::new(Some(words))
            .add("Zürich")
            .unwrap();
        let there = all(&folder);
        for one in [
            "lock",
            "mail.db",
            "settings.json",
            "spelling/words.txt",
            "state.json",
            "withheld/none",
        ] {
            assert!(there.iter().any(|name| name == one), "{one}: {there:?}");
        }
        assert_eq!(mark(&folder), my_mail_store::APPLICATION_ID.to_be_bytes());
        remove_mail(&folder, false).unwrap();
        assert!(!folder.exists());
    }

    /// Where the child of the test below keeps its things.
    const FOLDER_OF_THE_CHILD: &str = "MY_MAIL_TEST_FOLDER_OF_THE_CHILD";
    const OPEN: &str = "the database is open";

    /// Killed right after its first start: the database's mark is still in its log alone, and nobody closed anything.
    #[test]
    fn nothing_is_left_of_one_that_was_killed_after_its_first_start() {
        use std::io::{BufRead as _, BufReader};
        use std::process::{Command, Stdio};

        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("my-mail");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "uninstall::tests::the_one_that_is_killed"])
            .args(["--ignored", "--nocapture"])
            .env(FOLDER_OF_THE_CHILD, &folder)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut said = BufReader::new(child.stdout.take().unwrap()).lines();
        let opened = said.any(|line| line.is_ok_and(|line| line.contains(OPEN)));
        child.kill().unwrap();
        child.wait().unwrap();
        assert!(opened, "the child did not begin");
        assert_eq!(mark(&folder), [0; 4], "only the log has it");
        remove_mail(&folder, false).unwrap();
        assert!(!folder.exists());
    }

    #[test]
    #[ignore = "it is started by the test above, and killed"]
    fn the_one_that_is_killed() {
        use std::io::Write as _;

        let Some(folder) = std::env::var_os(FOLDER_OF_THE_CHILD) else {
            return;
        };
        let folder = Path::new(&folder);
        let _core = begin(folder);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        // It opens when the core's own has made the database, or makes it.
        let _store = runtime
            .block_on(my_mail_store::Store::open(folder))
            .unwrap();
        writeln!(io::stdout(), "{OPEN}").unwrap();
        // Not for ever, should nobody be there to kill it.
        std::thread::sleep(std::time::Duration::from_secs(60));
    }

    /// Whoever makes a path in one of the folders does it by a name that a removal knows ([`my_mail_system::ours!`]).
    /// A file that asks where a folder is, and isn't here, has to be looked at: does it name what it makes there?
    #[test]
    fn whoever_asks_for_a_folder_names_what_is_made_there() {
        const KNOWN: [&str; 9] = [
            "app/src/bridge/spelling.rs",
            "app/src/lib.rs",
            "app/src/uninstall.rs",
            "crates/core/src/app/instance/socket.rs",
            "crates/core/src/app/mod.rs",
            "crates/core/src/app/note.rs",
            "crates/core/src/reading/files.rs",
            "crates/core/src/settings/file.rs",
            "crates/store/src/paths.rs",
        ];
        let asks = [
            "folders::data",
            "folders::state",
            "folders::settings",
            "folders::cache",
            "default_data_directory()",
            "default_state_directory()",
            "default_settings_directory()",
        ];
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let mut found = Vec::new();
        for folder in ["app/src", "crates"] {
            for name in all(&root.join(folder)) {
                let path = format!("{folder}/{}", name.replace('\\', "/"));
                let is_source = Path::new(&path)
                    .extension()
                    .is_some_and(|kind| kind == "rs")
                    && path.contains("/src/");
                if !is_source || path.starts_with("crates/system/") || path.contains("/tests/") {
                    continue;
                }
                let text = fs::read_to_string(root.join(&path)).unwrap();
                let code = text
                    .lines()
                    .filter(|line| !line.trim_start().starts_with("//"));
                if code
                    .into_iter()
                    .any(|line| asks.iter().any(|ask| line.contains(ask)))
                {
                    found.push(path);
                }
            }
        }
        // `Store::open_default`, which opens what `paths.rs` says.
        found.retain(|path| path != "crates/store/src/store.rs");
        found.sort();
        assert_eq!(found, KNOWN);
    }

    #[test]
    fn what_has_another_name_stays_and_is_told_of() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("my-mail");
        filled(&folder);
        let theirs = [
            "bodies/notes.txt",
            "drafts/notes.txt",
            "notes.txt",
            "spelling/notes.txt",
            "withheld/notes.txt",
        ];
        for name in theirs {
            write(&folder, name, b"the user's");
        }
        // A folder with a name of our file.
        fs::remove_file(folder.join("mail.db-journal")).unwrap();
        write(&folder, "mail.db-journal/notes.txt", b"the user's");
        let error = remove_mail(&folder, false).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::DirectoryNotEmpty);
        let mut left = all(&folder);
        left.retain(|name| name.contains(".txt"));
        let mut wanted = [&theirs[..], &["mail.db-journal/notes.txt"]].concat();
        wanted.sort_unstable();
        assert_eq!(left, wanted);
        assert!(!folder.join(DATABASE).exists());
    }

    /// A key in the form of a sealed one for `OpenPGP`, with nothing real in it.
    fn own_key() -> my_mail_store::NewOwnKey {
        use my_mail_store::{KeyForm, KeyName, KeyRef, NewOwnKey, NewPassphrase};

        let packet = |tag: u8, body: &[&[u8]]| {
            let body = body.concat();
            let length = u32::try_from(body.len()).unwrap().to_be_bytes();
            [&[0xc0 | tag, 0xff][..], &length, &body].concat()
        };
        let part = |algorithm| [&[4, 0, 0, 0, 1, algorithm][..], &[7; 32]].concat();
        // Argon2 and OCB, as my-mail seals it.
        let sealed = [
            &[253, 9, 2, 4][..],
            &[1; 19],
            &[2; 15],
            b"made up",
            &[3; 16],
        ]
        .concat();
        NewOwnKey {
            key: KeyRef::openpgp(KeyName::new(&[7; 32]).unwrap()),
            form: KeyForm {
                sealed: [
                    packet(5, &[&part(27), &sealed]),
                    packet(7, &[&part(25), &sealed]),
                ]
                .concat(),
                public: [packet(6, &[&part(27)]), packet(13, &[b"me@example.com"])].concat(),
                above: Vec::new(),
                parts: Vec::new(),
            },
            addresses: vec!["me@example.com".parse().unwrap()],
            passphrase: NewPassphrase::Asked,
            is_made_here: false,
            at: my_mail_core::Timestamp::from_unix_millis(0),
        }
    }

    /// The folder with one of the user's keys in it, and what `keys/` has in it then.
    fn with_a_key(folder: &Path) -> Vec<String> {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let keys = my_mail_store::KeyStore::open(folder).await.unwrap();
            keys.add_own_key(own_key()).await.unwrap();
            keys.close().await.unwrap();
        });
        let mut there = all(folder);
        there.retain(|name| name.starts_with("keys"));
        assert!(there.iter().any(|name| name == "keys/keys.db"));
        there
    }

    /// The user wasn't told of the keys (a silent removal): they stay as they are, and are told of as left behind. All else goes.
    #[test]
    fn keys_the_user_was_not_told_of_stay() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("my-mail");
        filled(&folder);
        let keys = with_a_key(&folder);
        assert_eq!(precious(&folder), Precious::There);
        let error = remove_mail(&folder, false).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::DirectoryNotEmpty);
        assert_eq!(all(&folder), keys);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let store = my_mail_store::KeyStore::open(&folder).await.unwrap();
            assert_eq!(store.own_keys().await.unwrap().len(), 1);
            store.close().await.unwrap();
        });
    }

    /// The user was told of the keys and said yes.
    #[test]
    fn keys_the_user_was_told_of_go_with_the_rest() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("my-mail");
        filled(&folder);
        with_a_key(&folder);
        for kept in [
            "keys.damaged-1.db",
            "keys.damaged-2.copy.db",
            "keys.mended-3.db",
        ] {
            write(&folder.join("keys"), kept, b"x");
        }
        remove_mail(&folder, true).unwrap();
        assert!(!folder.exists());
    }

    /// Whether there are keys can't be found out, so the user isn't told of them, and they stay.
    #[test]
    fn what_may_have_keys_stays() {
        for name in [
            "keys.db",
            "keys.copy.db",
            "keys.damaged-1.db",
            "keys.db-wal",
        ] {
            let root = tempfile::tempdir().unwrap();
            let folder = root.path().join("my-mail");
            filled(&folder);
            assert_eq!(precious(&folder), Precious::None);
            write(&folder.join("keys"), name, b"what nobody can read");
            assert_eq!(precious(&folder), Precious::Unknown, "{name}");
            remove_mail(&folder, false).unwrap_err();
            let mut wanted = [
                "keys".to_owned(),
                format!("keys/{name}"),
                "keys/keys.copy.lock".to_owned(),
                "keys/keys.lock".to_owned(),
            ];
            wanted.sort();
            assert_eq!(all(&folder), wanted);
        }
    }

    /// Before anything was released my-mail kept the keys beside the mail. Such files are nobody's any more, and are never deleted.
    #[test]
    fn keys_beside_the_mail_stay_even_if_keys_go() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("my-mail");
        filled(&folder);
        let old = ["keys.copy.db", "keys.damaged-1.db", "keys.db", "keys.lock"];
        for name in old {
            write(&folder, name, b"a key");
        }
        remove_mail(&folder, true).unwrap_err();
        assert_eq!(all(&folder), old);
    }

    /// One file anywhere is enough to say that something is left.
    #[test]
    fn a_single_file_that_stays_is_never_a_success() {
        for name in ["withheld/new", "bodies/0a/new", "new", "new/file"] {
            let root = tempfile::tempdir().unwrap();
            let folder = root.path().join("my-mail");
            filled(&folder);
            write(&folder, name, b"x");
            remove_mail(&folder, false).unwrap_err();
            assert!(folder.join(name).exists());
        }
    }

    #[test]
    fn a_folder_that_is_not_ours_is_left_alone() {
        let others: [Option<Vec<u8>>; 4] = [
            None,
            Some(database(0)),
            Some(b"short".to_vec()),
            Some(vec![b'x'; 4096]),
        ];
        for content in others {
            let root = tempfile::tempdir().unwrap();
            let folder = root.path().join("my-mail");
            filled(&folder);
            match &content {
                Some(content) => write(&folder, DATABASE, content),
                None => fs::remove_file(folder.join(DATABASE)).unwrap(),
            }
            let before = all(&folder);
            remove_mail(&folder, false).unwrap_err();
            assert_eq!(all(&folder), before);
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_are_not_followed() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let (folder, elsewhere) = (root.path().join("my-mail"), root.path().join("elsewhere"));
        filled(&elsewhere);
        let before = all(&elsewhere);
        symlink(&elsewhere, &folder).unwrap();
        remove_mail(&folder, false).unwrap_err();
        fs::remove_file(&folder).unwrap();
        fs::create_dir(&folder).unwrap();
        write(&folder, DATABASE, &database(my_mail_store::APPLICATION_ID));
        for name in ["bodies", "drafts", "cache", "withheld"] {
            symlink(elsewhere.join(name), folder.join(name)).unwrap();
        }
        symlink(elsewhere.join("lock"), folder.join("lock")).unwrap();
        remove_mail(&folder, false).unwrap_err();
        assert_eq!(all(&elsewhere), before);
        assert_eq!(all(&folder), ["bodies", "cache", "drafts", "withheld"]);
    }
}
