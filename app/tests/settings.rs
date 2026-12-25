//! Settings, automatic replies and mail links end to end, on a desk of its own ([`desk`]) with the
//! keyboard only: what is changed is there after a restart, automatic replies reach the fake
//! Microsoft Graph, rules are made and changed there ([`rules`]), and a `mailto:` link is never lost, whether my-mail runs,
//! starts, or has no account.

// The desk is a Linux desktop of its own: D-Bus, X11 or Wayland, and a Secret Service.
#![cfg(target_os = "linux")]
#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

mod desk;
#[path = "settings/rules.rs"]
mod rules;

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Value, json};
use wiremock::ResponseTemplate;
use x11rb::protocol::xproto::{KEY_PRESS_EVENT as PRESS, KEY_RELEASE_EVENT as RELEASE};

use desk::{App, Desk, first_sign_in, keysym, shown};

const LINK: &str =
    "mailto:sam@example.com?subject=Plan%20for%20Friday&body=Hello&attach=/etc/passwd";
const SETTING: &str = "/mailboxSettings/automaticRepliesSetting";

const fn key(letter: u8) -> u32 {
    letter as u32
}

/// The mailbox's automatic replies, as Graph keeps them.
fn replies(status: &str) -> Value {
    let time = |day: &str| json!({ "dateTime": format!("2030-01-{day}T09:00:00.0000000"), "timeZone": "UTC" });
    json!({
        "status": status,
        "externalAudience": "all",
        "internalReplyMessage": "<p>I am away.</p>",
        "externalReplyMessage": "<p>I am away.</p>",
        "scheduledStartDateTime": time("02"),
        "scheduledEndDateTime": time("09"),
    })
}

/// What the mailbox answers from now on, asked or told.
fn mailbox_has(desk: &Desk, status: &str) {
    let ok = |body: Value| ResponseTemplate::new(200).set_body_json(body);
    let mut mailbox = desk.graph.mailbox();
    mailbox.serve(&format!("GET {SETTING}"), ok(replies(status)));
    mailbox.serve(
        "GET /mailboxSettings/timeZone",
        ok(json!({ "value": "UTC" })),
    );
    mailbox.serve(
        "PATCH /mailboxSettings",
        ok(json!({ "automaticRepliesSetting": replies(status) })),
    );
}

/// The statuses that were asked for, in order.
fn told(desk: &Desk) -> Vec<String> {
    let requests = desk
        .runtime
        .block_on(desk.graph.server().received_requests())
        .expect("requests are kept");
    requests
        .iter()
        .filter(|request| {
            request.method == wiremock::http::Method::PATCH
                && request.url.path().ends_with("/mailboxSettings")
        })
        .map(|request| {
            let body: Value = request.body_json().expect("JSON");
            let status = body["automaticRepliesSetting"]["status"].as_str();
            status.expect("a status").to_owned()
        })
        .collect()
}

/// Opens Settings at a section, `down` below the first one, with the keyboard on the sections.
fn open_settings(app: &mut App, down: usize, section: &str) {
    app.press(&[keysym::CONTROL, key(b',')]);
    app.focus("settingsNavigation");
    app.press(&[keysym::HOME]);
    for _ in 0..down {
        app.press(&[keysym::DOWN]);
    }
    app.expect(&format!("settings section shown section=\"{section}\""));
}

/// Tab until the keyboard is on `item`.
fn tab_to(app: &mut App, item: &str) {
    for _ in 0..40 {
        app.press(&[keysym::TAB]);
        if app
            .expect("focus moved item=")
            .contains(&format!("item={item} "))
        {
            return;
        }
    }
    panic!("Tab never reaches {item}");
}

fn end(mut app: App) {
    app.assert_no_problems();
    app.assert_log_keeps_secrets();
    app.quit();
}

#[test]
fn what_is_changed_in_the_settings_is_there_after_a_restart() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    open_settings(&mut app, 1, "Appearance");
    // System, Light, Dark: this desk's own is light already.
    tab_to(&mut app, "themeCards");
    app.press(&[keysym::RIGHT]);
    app.press(&[keysym::RIGHT]);
    app.expect("theme applied dark=true");
    tab_to(&mut app, "density");
    app.press(&[keysym::RIGHT]);
    app.expect("density shown compact=true");
    app.quit();

    let app = desk.app();
    // The window is made with them, so they were told before it was there.
    for line in ["theme applied dark=true", "density shown compact=true"] {
        assert!(app.seen.iter().any(|seen| seen.contains(line)), "{line}");
    }
    end(app);
}

#[test]
fn automatic_replies_are_turned_on_and_off() {
    let Some(desk) = Desk::new() else {
        return;
    };
    mailbox_has(&desk, "disabled");
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    open_settings(&mut app, 7, "Automatic replies");
    app.expect("automatic replies shown state=\"form\" mode=0");
    tab_to(&mut app, "replyMode");
    app.press(&[keysym::DOWN]);
    app.expect("automatic replies shown state=\"form\" mode=1 can_save=true");
    assert!(told(&desk).is_empty(), "nothing goes out before Turn on");
    mailbox_has(&desk, "alwaysEnabled");
    tab_to(&mut app, "replySave");
    app.press(&[keysym::RETURN]);
    app.expect("can_save=false saving=true");
    app.expect("reminders shown main_window=true keyring=false replies=true");
    assert_eq!(told(&desk), ["alwaysEnabled"]);
    app.quit();

    // The reminder is over the list at the next start, until they are off.
    let mut app = desk.app();
    app.expect("reminders shown main_window=true keyring=false replies=true");
    open_settings(&mut app, 7, "Automatic replies");
    app.expect("automatic replies shown state=\"form\" mode=1");
    mailbox_has(&desk, "disabled");
    tab_to(&mut app, "replyMode");
    // "Off" needs no button: nobody should get one more.
    app.press(&[keysym::UP]);
    app.expect("reminders shown main_window=true keyring=false replies=false");
    assert_eq!(told(&desk), ["alwaysEnabled", "disabled"]);
    end(app);
}

/// A key of one's own, from making it to letting it go (DESIGN §3.41), with the real helper: its backup is a file that only
/// the user can read, the key is there after a restart, and removing it asks first.
#[test]
fn a_key_is_made_and_backed_up_and_is_there_after_a_restart() {
    const PASSPHRASE: &str = "marble-otter-canyon-violin";
    if desk::helper().is_none() {
        return;
    }
    let Some(desk) = Desk::new() else {
        return;
    };
    let folder = desk::new_folder();
    std::fs::create_dir_all(&folder).unwrap();
    let backup = folder.join("key.asc");
    desk.choices.lock().unwrap().push(backup.clone());
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    open_settings(&mut app, 6, "Encryption");
    tab_to(&mut app, "encryptionAct");
    app.press(&[keysym::RETURN]);
    // What encryption can't do comes once, before the first key.
    app.focus("keyContinue");
    app.press(&[keysym::RETURN]);
    app.focus("keyWays");
    app.press(&[keysym::RETURN]);
    app.focus("fieldInput");
    app.type_text(PASSPHRASE);
    app.press(&[keysym::RETURN]);
    app.focus("fieldInput");
    app.type_text(PASSPHRASE);
    app.press(&[keysym::RETURN]);
    app.focus("keyDone");
    let saved = std::fs::read_to_string(&backup).unwrap();
    assert!(saved.starts_with("-----BEGIN PGP PRIVATE KEY BLOCK-----"));
    let mode = std::fs::metadata(&backup).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600, "nobody else reads it");
    app.press(&[keysym::RETURN]);
    app.focus("encryptionAct");
    app.drain();
    assert!(!app.seen.iter().any(|line| line.contains(PASSPHRASE)));
    app.quit();

    let mut app = desk.app();
    app.expect("screen shown screen=\"accounts\"");
    app.focus("messageList");
    open_settings(&mut app, 6, "Encryption");
    tab_to(&mut app, "encryptionAct");
    app.press(&[keysym::RETURN]);
    app.focus("keyClose");
    tab_to(&mut app, "keyRemove");
    app.press(&[keysym::RETURN]);
    // Keeping it is what Enter does.
    app.focus("keyKeep");
    tab_to(&mut app, "keyRemoveNow");
    app.press(&[keysym::RETURN]);
    app.focus("encryptionAct");
    // There is none any more, so the next one is a first key again.
    app.press(&[keysym::RETURN]);
    app.focus("keyContinue");
    app.press(&[keysym::ESCAPE]);
    app.focus("encryptionAct");
    end(app);
    std::fs::remove_dir_all(folder).unwrap();
}

/// Somebody else's key (DESIGN §3.41), with the real helper: it comes from a file, is compared, is there after a restart, and
/// goes again.
#[test]
fn somebodys_key_is_brought_in_and_compared() {
    if !Path::new(env!("CARGO_BIN_EXE_my-mail"))
        .with_file_name("my-mail-seal")
        .exists()
    {
        let missing =
            "my-mail-seal isn't beside my-mail (packaging/openssl/helper.sh system build)";
        assert!(std::env::var_os("CI").is_none(), "{missing}");
        eprintln!("skipped: {missing}");
        return;
    }
    let Some(desk) = Desk::new() else {
        return;
    };
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/paul-key.asc");
    desk.choices.lock().unwrap().push(file);
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    let open_people = |app: &mut App| {
        open_settings(app, 6, "Encryption");
        tab_to(app, "peopleKeys");
        app.press(&[keysym::RETURN]);
        app.focus("settingsBack");
    };
    open_people(&mut app);
    tab_to(&mut app, "peopleAdd");
    app.press(&[keysym::RETURN]);
    tab_to(&mut app, "peopleList");
    app.press(&[keysym::RETURN]);
    app.focus("settingsBack");
    tab_to(&mut app, "personKeyAct");
    app.press(&[keysym::RETURN]);
    app.focus_and_rest("keyMatch");
    app.press(&[keysym::RETURN]);
    app.focus("personKeyAct");
    // Compared, its button shows it and asks nothing.
    app.press(&[keysym::RETURN]);
    app.focus("keyClose");
    app.press(&[keysym::ESCAPE]);
    app.focus("personKeyAct");
    app.drain();
    assert!(!app.seen.iter().any(|line| line.contains("paul@")));
    app.quit();

    let mut app = desk.app();
    app.expect("screen shown screen=\"accounts\"");
    app.focus("messageList");
    open_people(&mut app);
    tab_to(&mut app, "peopleList");
    app.press(&[keysym::RETURN]);
    app.focus("settingsBack");
    tab_to(&mut app, "personRemove");
    app.press(&[keysym::RETURN]);
    // Nobody is left, so the keyboard is on what brings somebody in.
    app.focus("peopleAdd");
    end(app);
}

#[test]
fn a_mail_link_opens_a_writing_window_from_a_start_and_from_a_second_one() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    app.quit();

    // The link starts my-mail: only the writing window comes.
    let mut app = desk.app_with(&[LINK]);
    app.expect("writing windows shown windows=1");
    app.focus("bodyArea");
    assert!(
        !app.seen
            .iter()
            .any(|line| line.contains("reminders shown main_window=true")),
        "the main window was not asked for"
    );
    // Started once more, the running one gets the link, and a start without one the main window.
    for (arguments, comes) in [
        (&[LINK][..], "writing windows shown windows=2"),
        (&[][..], "reminders shown main_window=true"),
    ] {
        let second = second_start(&desk, arguments);
        assert!(second.contains("my-mail is running already"), "{second}");
        assert!(!second.contains("example.com"), "the link is in the log");
        app.expect(comes);
    }
    end(app);
}

#[test]
fn a_message_that_is_a_file_has_a_window_from_a_start_and_from_a_second_one() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("offer 2014.eml");
    std::fs::write(
        &file,
        "From: Ada <ada@example.com>\r\nTo: alex@example.com\r\nSubject: Offer\r\n\r\nHello\r\n",
    )
    .unwrap();
    let file = file.to_str().unwrap();
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    app.quit();

    let mut app = desk.app_with(&[file]);
    app.expect("message windows windows=1");
    // The window has the keyboard, and in it the message.
    app.expect_each(&["focus moved item=readingScroller", "body=\"text\""]);
    assert!(
        !app.seen
            .iter()
            .any(|line| line.contains("reminders shown main_window=true")),
        "the main window was not asked for"
    );
    // Its answer is written in it, from the account.
    app.keys.as_ref().unwrap().take_keyboard();
    // Its commands follow a moment after the window came to the front, and nothing shows when.
    desk.wait_until("the reply command runs", |desk| {
        app.press(&[keysym::CONTROL, key(b'r')]);
        std::thread::sleep(std::time::Duration::from_millis(500));
        let log = std::fs::read_to_string(desk.folder.join("app.log")).unwrap_or_default();
        log.contains("command command=\"reply\"")
    });
    app.focus("bodyArea");
    // Started once more, the running one gets the file, and says in its main window what is no message.
    let other = folder.path().join("other.eml");
    std::fs::copy(file, &other).unwrap();
    let second = second_start(&desk, &[other.to_str().unwrap()]);
    assert!(second.contains("my-mail is running already"), "{second}");
    assert!(!second.contains("other"), "the file is in the log");
    app.expect("message windows windows=2");
    let wrong = folder.path().join("no-message.eml");
    std::fs::write(&wrong, [0_u8, 159, 146, 150]).unwrap();
    second_start(&desk, &[wrong.to_str().unwrap()]);
    app.expect("reminders shown main_window=true");
    end(app);
}

/// Starts my-mail while it runs, and gives what that one logged.
fn second_start(desk: &Desk, arguments: &[&str]) -> String {
    let mut command: Command = desk.command();
    let output = command
        .args(arguments)
        .stderr(Stdio::piped())
        .output()
        .expect("it starts");
    assert!(output.status.success(), "{}", output.status);
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn a_mail_link_without_an_account_waits_for_one() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app_with(&[LINK]);
    app.expect_each(&[
        "reminders shown main_window=true keyring=false replies=false link_waits=true",
        "focus moved item=fieldInput ",
    ]);
    desk::choose_microsoft_from_the_field(&mut app);
    app.expect_all(&[&shown("waiting"), "link_ready=false"]);
    app.expect_each(&[
        "accounts shown count=1",
        "reminders shown main_window=true keyring=false replies=false link_waits=false",
        "writing windows shown windows=1",
    ]);
    end(app);
}

#[test]
fn a_message_opens_in_its_own_window_and_is_answered_there() {
    let Some(desk) = Desk::new() else {
        return;
    };
    desk.graph.mailbox().fill("f-inbox", 3);
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    app.expect("list rows held first=0 count=");
    app.press(&[keysym::HOME]);
    app.expect("message selected row=0");
    app.press(&[keysym::CONTROL, key(b'o')]);
    app.expect("message windows windows=1");
    app.keys.as_mut().unwrap().go_to_new_window();
    // Its answer is written in it, not in the main window.
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.focus("bodyArea");
    app.type_text("thanks");
    app.press(&[keysym::CONTROL, key(b'w')]);
    app.expect("message windows windows=0");
    app.keys.as_mut().unwrap().go_back();
    // my-mail quits while one is open with an answer in it.
    app.press(&[keysym::CONTROL, key(b'o')]);
    app.expect("message windows windows=1");
    app.keys.as_mut().unwrap().go_to_new_window();
    app.press(&[keysym::CONTROL, key(b'r')]);
    app.focus("bodyArea");
    end(app);
}

/// Taskbars and window switchers know whose window it is, and have its icon where my-mail is not installed.
#[test]
fn the_window_says_whose_it_is_and_brings_its_icon() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app();
    app.expect("screen shown screen=\"first-start\"");
    app.focus("fieldInput");
    // On Wayland the desktop is told by the protocol alone, which nothing here can read back.
    let Some(desk::Keys::X11(keys)) = app.keys.as_ref() else {
        app.quit();
        return;
    };
    // The desktop file's `StartupWMClass`, for a desktop that knows no better way.
    let entry = include_str!("../../packaging/flatpak/io.github.dogusp.my-mail.desktop");
    let class = entry
        .lines()
        .find_map(|line| line.strip_prefix("StartupWMClass="))
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&keys.property("WM_CLASS")),
        format!("my-mail\0{class}\0")
    );
    // Each picture: its width, its height, its pixels (ARGB).
    let icon: Vec<u32> = keys
        .property("_NET_WM_ICON")
        .as_chunks::<4>()
        .0
        .iter()
        .map(|four| u32::from_ne_bytes(*four))
        .collect();
    let mut sizes = Vec::new();
    let mut rest = &icon[..];
    while let [width, height, pixels @ ..] = rest {
        let (picture, others) = pixels.split_at((width * height) as usize);
        let at = |x: u32, y: u32| picture[(y * width / 128 * width + x * width / 128) as usize];
        assert_eq!(width, height);
        if *width >= 48 {
            assert_eq!(at(64, 14), 0xff00_5db9, "the tile at {width}");
            assert_eq!(at(64, 60), 0xffff_ffff, "the letter at {width}");
            assert_eq!(at(64, 90), 0xff7d_b9f3, "the envelope at {width}");
        }
        sizes.push(*width);
        rest = others;
    }
    sizes.sort_unstable();
    assert_eq!(sizes, [16, 22, 24, 32, 48, 64, 128, 256]);
    app.assert_no_problems();
    app.quit();
}

/// With reduced motion the folder pane is there or not, and never on its way (DESIGN §2.8): what shows of the
/// window is looked at as fast as it can be.
#[test]
fn with_reduced_motion_the_folder_pane_does_not_slide() {
    let Some(desk) = Desk::new() else {
        return;
    };
    let mut app = desk.app();
    first_sign_in(&desk, &mut app);
    app.press(&[keysym::HOME]);
    for (steps, slides) in [(2, true), (1, false)] {
        // System, Reduced, Full.
        open_settings(&mut app, 1, "Appearance");
        tab_to(&mut app, "motion");
        app.press(&[keysym::HOME]);
        for _ in 0..steps {
            app.press(&[keysym::RIGHT]);
        }
        app.press(&[keysym::ESCAPE]);
        app.focus("messageList");
        std::thread::sleep(Duration::from_millis(600));
        let Some(desk::Keys::X11(keys)) = app.keys.as_ref() else {
            app.quit();
            return;
        };
        for _ in 0..2 {
            // An empty part of the panes, near the bottom.
            let before = keys.row(700);
            keys.fake(PRESS, keysym::CONTROL);
            keys.fake(PRESS, key(b'b'));
            keys.fake(RELEASE, key(b'b'));
            keys.fake(RELEASE, keysym::CONTROL);
            let mut seen = vec![before];
            let end = std::time::Instant::now() + Duration::from_millis(700);
            while std::time::Instant::now() < end {
                let now = keys.row(700);
                if seen.last() != Some(&now) {
                    seen.push(now);
                }
            }
            assert_ne!(seen.len(), 1, "the pane is not hidden or shown");
            assert_eq!(
                seen.len() > 3,
                slides,
                "{} different pictures",
                seen.len() - 1
            );
        }
    }
    end(app);
}
