# Development

## Tools

| Tool | Version | Where from |
| --- | --- | --- |
| Rust | latest stable, edition 2024 (pinned by `rust-toolchain.toml`); at least 1.95 (`rust-version`) | `rustup` (https://rustup.rs) |
| Qt | 6.12 or newer: Qt Quick, Qt Quick Controls, Qt Quick Test, Qt SVG, Qt Network, Qt WebEngine | the distribution's packages (below) |
| D-Bus daemon | any | the distribution's packages; the tests start a private bus with `dbus-daemon` |
| GNOME Keyring | any | the distribution's packages; the keyring tests start `gnome-keyring-daemon` on that private bus (the app itself works with any Secret Service) |
| An X server for tests | `Xvfb`, or `kwin_wayland` and `Xwayland` | the distribution's packages; the app's end-to-end tests (`app/tests/desk`) start their own, never the desktop's display; without either they are skipped (and fail in CI) |
| C++ compiler | GCC or Clang | the distribution's packages |
| Flatpak tooling | `flatpak-builder` | for packaging |

Development happens on Linux. For Windows and macOS my-mail is built and tried on GitHub's machines ("Windows and macOS", below).

Qt 6.12 is the version the project is built and tested with; older versions are not tested.
Rust 1.95 is the minimum because `oo7` 0.7, the Secret Service client of `crates/auth`, needs it
(every `oo7` release on zbus 6 does); from 1.90 on the toolchain also links x86_64 Linux binaries
with its bundled `rust-lld` (below).

Fedora packages:

```bash
sudo dnf install qt6-qtbase-devel qt6-qtdeclarative-devel qt6-qtsvg qt6-qtwebengine-devel gcc-c++ openssl-devel pkgconf-pkg-config clang-libs dbus-daemon gnome-keyring at-spi2-core
```

`qt6-qtdeclarative-devel` also gives `qmltestrunner` and `qmllint`, which the tests run;
`qt6-qtsvg` draws the icons (without it they are blank and the QML tests fail).

`cxx-qt` finds Qt through `qmake6` (set `QMAKE` to its full path when several Qt versions are
installed). The whole app builds with `cargo build`; no CMake is needed.

On x86_64 the build prints `Neither mold, lld, nor gold linkers were found. Linking with GNU ld.bfd
will likely fail.` on every run. It is harmless there: since Rust 1.90 the toolchain links
`x86_64-unknown-linux-gnu` binaries with its bundled `rust-lld`, and nothing is linked with
`ld.bfd`. On other architectures (aarch64) Rust uses the system linker; install `lld` or `mold` if
the warning comes true.

## Everyday commands

Run from the repository root (`source ~/.cargo/env` first if `cargo` is not on the path).

```bash
cargo run -p my-mail                        # run the app; the theme follows the system
cargo run -p my-mail -- --theme=dark        # or --theme light, --theme system
MY_MAIL_THEME=light cargo run -p my-mail    # the same through the environment
cargo run -p my-mail -- --help              # every option
```

The command line wins over `MY_MAIL_THEME`; an unknown theme exits with status 64 and a message.

Both window systems, on any desktop:

```bash
QT_QPA_PLATFORM=wayland cargo run -p my-mail
QT_QPA_PLATFORM=xcb     cargo run -p my-mail    # X11, or XWayland in a Wayland session
```

Logging goes to standard error. `MY_MAIL_DEBUG=1` adds debug lines (every status the window
shows, the shutdown steps). When standard error is not a terminal, Qt sends its own warnings to
the journal instead; `QT_FORCE_STDERR_LOGGING=1` keeps them on standard error:

```bash
MY_MAIL_DEBUG=1 QT_FORCE_STDERR_LOGGING=1 cargo run -p my-mail 2> my-mail.log
```

## Platform theme and appearance

The application always runs Qt with its own `generic` platform theme: it sets
`QT_QPA_PLATFORMTHEME=generic` for itself first thing in `main`, whatever the environment says.
A desktop's platform theme plugin (KDE's `KDEPlasmaPlatformTheme`, GTK's, `qt6ct`) would load that
desktop's libraries into the process and change fonts, palette, icons and dialogs with the
desktop; my-mail looks the same everywhere and draws everything itself. A test
(`the_environment_cannot_choose_a_desktop_platform_theme`) checks the running process's mappings.

What a platform theme would have told us comes from the freedesktop **Settings portal** instead
(`org.freedesktop.portal.Settings`, namespace `org.freedesktop.appearance`: `color-scheme`,
`contrast`, `reduced-motion`), read by the core with `zbus` (pure Rust on the core's Tokio runtime;
no libdbus) and followed live through `SettingChanged`. The core resolves it against `--theme` into
three booleans (`dark`, `highContrast`, `reduceMotion`) that `Session` hands to `Theme`. Without a
session bus or a portal the app is light, normal contrast, with motion, and says why in a debug
line; it never shows an error for it. Start waits at most `CoreConfig::appearance_wait` (300 ms in
the app) for the first reading, so the first frame has the right theme; a portal that answers later
still applies its answer, as a change.

`Session.compositing` says whether see-through rounded corners can be drawn: always on Wayland; on
X11 only while a compositing manager owns `_NET_WM_CM_S<screen>` (followed live with XFixes over
our own `x11rb` connection, on a thread of its own: no X round trip runs on the GUI thread). The
window always has an alpha channel, because a window cannot gain one after it was created and a
compositor may start later; without a compositor its frame is square and covers every pixel, so
nothing see-through can show black (DESIGN.md §3.1).

The X11 checks in `app/src/compositing.rs` need a display. Without `DISPLAY` they are skipped on a
developer's machine and fail on CI (when `CI` is set), which runs them under `xvfb-run`.

Qt prints `qt.qpa.services: Failed to register with host portal ... App info not found` when the
app runs outside Flatpak without its desktop file installed. That is Qt registering the app id with
the portal (a freedesktop standard), not a desktop plugin, and it does no harm.

The app closes cleanly on `SIGTERM` and `SIGINT` (Ctrl+C in the terminal): the core asks the
window to close, then shuts down and the process exits with status 0.

## Checks (before every commit)

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Locally, run the tests of what you changed (`cargo test -p <crate>`), once; CI runs everything on every
push. `cargo test --workspace` runs everything, headless (no display is needed):

| Test | What it runs |
| --- | --- |
| `crates/core` unit and `tests/lifecycle.rs`, `tests/signals.rs` | the core's start, commands, events, shutdown (pending work, timeouts, a failing driver) and signals |
| `crates/core` unit tests under `src/accounts/tests/` | the account manager: every sign-in state and failure, adding, signing in again, moving, removing with Undo, finishing removals at start and quit (and quitting within 3 s when the keyring never answers), the token services, overlapping work (a refresh racing a new sign-in, a removal during its own sign-in, an account added back while its removal fails), state 6's retry when the network comes back (`offline.rs`, the network monitor as a channel the test sets); a fake identity platform (`wiremock`, which a test can take offline and bring back), a keyring in memory and the real store in a temporary folder, each failing where a test says; property tests of any sequence of moves, removals and Undos, and of sign-ins mixed with them (new, back in the Undo window, replaced, already here, cancelled while saved), against a model |
| `crates/core` unit tests in `src/accounts/network.rs` | the `NetworkMonitor` portal: a fake portal on a private `dbus-daemon` read, followed, old (availability only), absent, and gone with its bus |
| `crates/core/tests/accounts.rs` | accounts through a whole core: `gnome-keyring-daemon` and fake `OpenURI` and `NetworkMonitor` portals on a private `dbus-daemon`, a fake identity platform, the store in the test's folder; mail read from a fake Microsoft Graph for a new account, after a refused sign-in, offline, and with the account removed and brought back; a crash in the Undo window (a child process that aborts) finished at the next start; a sign-in offline started again when the network monitor says the network is back. Needs the `dbus-daemon` and `gnome-keyring` packages |
| `crates/core` unit tests in `src/settings/`, `tests/settings.rs` | the settings file: every value read as written, nonsense and unknown values, a file that is not one, links, permissions, places that cannot be written, writing once for many changes and before stopping; and the settings through a running core |
| `crates/core/tests/guard.rs` | that no test can reach a real server (below) |
| `crates/core/tests/start_failures.rs` | starting the core with no file descriptors or no threads left (child processes limited with `prlimit`): a `CoreError::Runtime`, never a panic |
| `crates/mail-model` unit tests | the model's types: ids and delta links (limits, visible ASCII, `Debug` showing a link's length only), the text cleaners (one line, invisible characters, limits), subjects' `Re:`/`Fw:` markers in 17 languages, the folder tree (roles first, names, cycles and unknown parents, a 50 000-deep chain), list views; property tests of every parser and cleaner |
| `crates/store` unit tests | migrations (every table `STRICT`, migration 2 keeping the accounts and filing their addresses), the sync state and its passes, folders and messages read back (values my-mail never writes are `InvalidRow`, stored text cleaned again), the account purge in chunks; the list's query plans (`EXPLAIN QUERY PLAN` of every view and start: no temporary B-tree, seeks for keys, one index for whole-list counts); a property test of random mailboxes (three accounts, one pending removal, aliases, ties) where every count, window, key walk in both directions and conversation summary must match a model written in Rust |
| `crates/store/tests/sync.rs`, `list.rs` | the store's API: folder pages (added, renamed, moved under another parent, removed, roles taken over), message pages (changed, moved between folders keeping their id, removed only from their folder, 1000 recipients of each kind, every field), full passes deleting what they did not see after a restart, an account's removal taking every row with it (more than one purge chunk); counts from the server until a folder is synced, favourites without a pending account, Focused and Other, "To me" with aliases, reading on from a deleted row, the errors of windows and unknown folders |
| `crates/store/tests/crash.rs` | a child process syncs mail, marks a removal pending, starts a full pass and aborts; the parent finds the account hidden, resumes the pass where it stopped and finishes the removal |
| `crates/graph` unit tests | Microsoft Graph's answers read field by field: folders and messages (every field, `null`, left out, wrong forms, text cleaned and cut, `Debug` without names, subjects or addresses), delta frames and links, error bodies and the code table, `Retry-After`, back-off and jitter, the mailbox limiter (paused time), the endpoint and link checks, Graph's dates; property tests of the date parser and the one-line cleaner |
| `crates/graph/tests/folders.rs`, `messages.rs`, `requests.rs` | the client against a fake Microsoft Graph (`wiremock`) answering with Graph's response shapes (synthetic fixtures in `tests/fixtures/`, `example.com` only): whole folder rounds over several pages (an empty one among them), the next round's changes and removals from a stored link, well-known folders, the list's `$select`, order, window and `Prefer` headers, expired delta links (`410`, `syncStateNotFound`, `ErrorInvalidSyncStateData`), links outside Graph never followed, answers too large or not a page; the `401` contract, throttling (`Retry-After` obeyed, too long a wait reported, the whole mailbox paused), back-off and its end, refusals not retried, never more than four requests at once, offline and timeouts |
| `crates/sync` unit tests | the mapping of Graph's records, with every missing and unknown value; the agenda with a clock moved by hand: the order of a first sync, every interval, an opened folder, moved counts, a refresh, throttling, back-off, failing folders and a failing server, offline with and without the portal, starting over, the first load's progress; the intervals against Outlook's limit |
| `crates/sync/tests/engine.rs`, `trouble.rs` | whole engines against a fake mailbox (`tests/common/fake.rs`: a `wiremock` server that keeps folders and messages and answers delta rounds by Microsoft's rules) and a store in the test's folder, in real time with short waits: first sync, later rounds, moves in both orders, half messages and folders, expired and endless rounds, the order, stopping and going on; throttling, 5xx, offline, refused sign-ins, a locked keyring, one of two accounts failing |
| `crates/sync/tests/history.rs` | a property test: a random history of a mailbox (mail, moves, folders, expired links) with refreshes and restarts anywhere in it; the store must end up holding what the mailbox holds |
| `crates/core` unit tests in `src/mail/` | the mail hub over the same fake mailbox: the folder tree, favourites, lists and what changed in them, windows, expanded conversations, favourite folders, collapsed rows, a database that fails, removal and Undo in the middle of a sync, signing in again, no flood of events during a long first sync, stopping during a request |
| `crates/sanitize` unit tests | the sanitiser's parts: the tree, the attribute bound and the token filter, CSS values, selectors, media queries and sheets, addresses (links, remote pictures, `cid:`, `data:`), what a link's text claims, the page and its policy |
| `crates/sanitize/tests/hostile.rs`, `mail.rs`, `limits.rs`, `properties.rs` | whole messages: the hostile corpus (`tests/corpus/hostile`, every line alone and inside eleven other contexts), mail as Outlook, Gmail and a newsletter write it, every limit and the shapes built to be expensive, random markup. An independent checker (`tests/common`), which shares nothing with the sanitiser but the parsers, reads every result, and sanitising it again must change nothing |
| `crates/sanitize/tests/rendering.rs` | the page in a real browser: the message's rules win, nothing around it is reached, nothing unseen lies over a link. It needs Chrome or Chromium in `PATH`; without one it prints `SKIPPED` and checks nothing (CI's container has none) |
| `crates/pictures` unit tests, `tests/fetch.rs` | the pictures of a message that its reader allowed: the formats and their sizes read from the bytes, everything else refused; the fetcher against a fake web server with TLS: what it says about the reader, redirects checked each time, private addresses, sizes, time-outs, and a fetch given up |
| `app` unit tests in `src/bridge/mail_page.rs`, `mail_body.rs` | the message view's rules without an engine: one address for each load, answered once; parts and pictures only for the page that may have them; when a page counts as shown, crashes, trying again, which links are reported |
| `app/tests/mail_view.rs` | the message view in the real Qt WebEngine, in its sandbox, without a display on Linux: the hostile messages of `crates/sanitize` and `mail_view_hostile.txt`, sanitised and as they are, against a server that must see no connection and a file nobody may open; allowed pictures; links, keys, the wheel, find, copy, PDF; the page's process killed. Needs unprivileged user namespaces: in a container, one whose seccomp and AppArmor rules allow them |
| `app/tests/small_screen.rs` | the first window on a screen of 1280 × 800 pixels at 100, 150 and 200 %: no larger than the screen, even where that is less than its smallest size. On X11; skipped on Wayland, which tells nobody how large another program's window is |
| `app/tests/many_views.rs` | twelve message views that end and begin while others are drawn, on KWin's virtual display with the computer's graphics card: the interface must not freeze (ARCHITECTURE §7.2). `MY_MAIL_MANY_VIEWS_GPU=1` shows the freeze with NVIDIA's driver. Skipped without `kwin_wayland` |
| `app/tests/read_aloud.rs` | what a screen reader gets of HTML messages (AT-SPI): their words in order, every view of a conversation, the links by name with the keyboard, nothing that was taken out. `MY_MAIL_DESK=wayland` for Wayland. Skipped without `at-spi2-core` or a display |
| `crates/search` | the search box's language (any text reads, and reads the same when written again), dates, folding of letters in many scripts, highlighting; `tests/searching.rs`: the index on a real SQLite with the store's safety settings, every filter, and that what is found is what is marked; `tests/kql.rs`: the server's query, and that nothing typed becomes syntax |
| `app` unit tests | the command line, the event dispatcher, the bridge's view of the core's status |
| `app/tests/qml.rs` | `qmltestrunner` on `app/qml/tests/` with `QT_QPA_PLATFORM=offscreen`, and `qmllint` on the module. **Any QML warning fails it.** The main window's views run against stand-ins of objects the bridge does not have yet; `the_main_window_s_contract_is_kept` keeps those the same as ARCHITECTURE §9.3. `tst_MessageList` scrolls and jumps in 100 000 rows, with a bound on the time and on the rows alive |
| `app/tests/accounts.rs`, `app/tests/mail.rs` | the built binary (with the `test-endpoints` feature) end to end, typed on with the keyboard only (XTEST) on an X server of its own (`Xvfb`, or a rootful `Xwayland` inside `kwin_wayland --virtual`): `gnome-keyring-daemon` and fake `OpenURI` (it plays the browser) and `NetworkMonitor` portals on a private `dbus-daemon`, a fake identity platform and Microsoft Graph with a mailbox, `XDG_DATA_HOME` and `HOME` in the test's folder. **Accounts:** a full sign-in from first start (the portal gets `x11:<window>`), adding the same account again, Cancel (the loopback listener closes), a locked keyring then Continue, Delete then Undo, Delete then the toast's time running out (the row and the keyring item are deleted), and a restart keeping the list and its order. **Mail:** the first load, a conversation opened and closed, the end of the list, a change on the server, the filter, Focused and Other, another folder; offline and back, a refused sign-in signed in again from the list, removal and Undo, a restart without a network that shows the stored mail at once; an account added from the folder pane. Both follow the app's debug log (`sign-in shown`, `accounts shown`, `list shown`, `focus moved`, …) and read the keyring and the database directly |
| `app/tests/settings.rs` | the settings on the same desk with the keyboard only: what is changed is there after a restart, automatic replies, `mailto:` links. **Rules** against a fake Microsoft that keeps them: made, changed, switched off, deleted and brought back, one made elsewhere shown, a change that Microsoft refuses; the same page in the smallest window, and while the window changes (X11). Set `MY_MAIL_DESK=wayland` for Wayland. |
| `app/tests/mail_server.rs` | an account at a mail server (IMAP and SMTP behind TLS on this computer) added by hand with the keyboard only, its folders named; old mail from an `.mbox` and from a folder of `.eml` brought in, paused, gone on with after a restart, and taken out again; an invitation by mail from somebody marked "Always encrypt", whose answer goes only after "Send anyway". |
| `app/tests/labels.rs` | labels in place of categories (DESIGN §3.35, §3.36) with the keyboard only: their rows in the folder list, a label's own list, moving to one and taking it off with Undo, a new one inside another, which of them the folder list shows, and the smallest window. The mailbox is written into the store first and nobody is signed in, so no server is part of it. Set `MY_MAIL_DESK=wayland` for Wayland. |
| `app/tests/narrow.rs` | the smallest window (500×560, DESIGN §3.44) with the keyboard only, on a screen of that size: list, folders, message, reply, menus, pickers, search and its results, agenda and every page of the settings, each with its way back; the same with the largest text, and the panes side by side again in a wider window (X11). `MY_MAIL_PICTURES=<folder>` leaves a picture of each step to look at. Set `MY_MAIL_DESK=wayland` for Wayland. |
| `app/tests/writing.rs` | writing and sending on the same desk, with files on the fake Graph (single requests, upload sessions) and the fake `FileChooser`. **A mail:** saved, closed, opened again from Drafts, sent once, undone, my-mail quitting meanwhile. **Whom it goes to:** suggestions, chips that are walked, changed and taken out, a blind copy, Send without anybody and without a subject. **In the pane:** a reply taken back or thrown away comes back there, a reply to all. **After a crash** a mail and a reply are open again and are finished. **Files:** the question about a file that is spoken of, a large upload, changed and deleted on the disk after they were chosen, taken out, refused, too large, a picture in the text, a forward with its files. **The Outbox:** offline and back, refused and tried again, a lost answer, deleted and brought back. **Windows:** two at once, a reply moved to its own, half-typed recipients. **Waiting:** Send, Close, quitting and a crash while a file is being copied (a file lease holds it up). **Another device** changes the draft. **Signatures** by account and kind. **The pointer:** controls are found by their accessible names (AT-SPI, `at-spi2-core`). **Aloud:** what a screen reader hears of files, links, signatures, what is on in the formatting bar, and a draft that cannot be kept. `MY_MAIL_DESK=wayland` runs the keyboard tests on native Wayland (`KWin` takes the keys through its fake input; and the clicks; every window stands in the corner there, for a client does not know its place), `MY_MAIL_THEME=dark` in dark. One test takes minutes and is `#[ignore]`d: `-- --ignored nobody_knows` |
| `app/tests/sealed.rs` | signed and encrypted mail with the real helper (`my-mail-seal`) and the keyboard only: a key is made, an encrypted message opens, and nothing of either is readable on the disk or in the log. **Writing:** nobody's key and "Send without encryption", the offer, "Always encrypt to these people", a crash, and a mail that nobody knew how to send when my-mail ended (the keyring is stopped meanwhile). |
| `app/tests/daily.rs` | the same way, with a calendar on the fake Graph and a fake `org.freedesktop.Notifications` on the private bus: the next-meeting card, the agenda with the keyboard, "Join" through the portal and when it fails, a notification clicked (the window is raised, the message opened), its "Archive" and "Mark as read", none for a list that is looked at, and both switches of Settings → Notifications |
| `app/tests/app.rs` | the built binary, offscreen: it opens without a single Qt or QML warning, shows the core's status, and exits 0 on `SIGTERM` and `SIGINT` (also during start-up and twice); `--help`, `--version`, bad `--theme`, Qt's own options, output to a full device, a core that cannot start |

Property tests (`proptest`) run inside these with 256 cases each (32 whole mailboxes in
`crates/sync/tests/history.rs`); `PROPTEST_CASES=10000 cargo test
--workspace` runs more. A failing case is saved under `proptest-regressions/` next to the crate and
replayed first on every later run; those files are committed. The tests also use `kill` and
`prlimit` (util-linux), which every Linux system has.

**No test reaches a real server.** The `test-endpoints` feature, which every crate that makes
requests turns on for its tests, builds a guard into my-mail's clients (`my_mail_auth::guard`): a
request to anything but this computer (or a name under `.invalid`, which no server can have) ends the
process with status 101 and says which host was asked, unless `MY_MAIL_LIVE=1`. The tests' own HTTP clients call it too. `crates/core/tests/guard.rs` fails
when a crate's tests are built without it or a file sends requests around it. A `target/debug/my-mail`
left by `cargo test` therefore refuses to sign in to Microsoft; `cargo run -p my-mail` builds the one
that does.

The end-to-end tests of the app (`app/tests/desk/mod.rs`) make a new folder for every test
(`mm-<process>-<number>` in Cargo's `tmp`), so runs side by side never meet. Whatever they start (the
bus, the keyring, the compositor, the app) ends with the test process, also when that is killed
(`setpriv --pdeathsig`), and writes no core dump. The folder of a failed test is kept until the next run.

Fuzz targets are not part of `cargo test`: they need the nightly toolchain and live in their own
crates outside the workspace. `crates/graph/fuzz` has `delta_page`, `delta_item`,
`service_error`, `retry_after` and `timestamp` (Graph's answers as any bytes never panic and keep
every promise of the records; `delta_item` also reads an item as the profile's addresses) and `reading` (any JSON as a message's body, an attachment, an attached item, a meeting message or an event) and `written` (the answers to what the app changed: a batch, a draft, a category, automatic replies, an upload); `crates/mail-model/fuzz` has `guid`, `email_address`, `display_name`,
`server_id` (ids and delta links), `message_text` (subjects, previews, folder names, claimed
addresses and their sort keys) and `folder_tree` (any parent graph, cycles included);
`crates/sanitize/fuzz` has `html` (any message is safe and stable), `style` (any style sheet and
`style` attribute) and `limits` (small limits hold); `fuzz/seed.sh` there fills the corpus;
`crates/search/fuzz` has `query` (any text in the search box) and `search` (any query against any
message, on SQLite);
`crates/mime/fuzz` has `read` (any bytes as a message), `write` (what is written reads back) and `mbox` (any bytes as a mailbox file);
`crates/compose/fuzz` has `address_list` (any text in a recipient field), `editor` (any HTML from the
editor, the clipboard or a draft) and `quote` (any original, quoted and saved), with a `seed.sh` too;
`crates/confine/fuzz` has `from_helper` and `from_host` (any bytes between the app and a locked-in helper);
`crates/cms-envelope/fuzz` has `envelope` (any bytes as an encrypted S/MIME message) and `key_store` (as a `.p12` file, taken apart), `crates/openssl-cms/fuzz` has
`check` (any bytes as a signed one) and `key_file` (a `.p12` file, opened); `crates/seal/fuzz` has `pgp_outside` (any bytes as an OpenPGP message, signature or
key, read by the app itself) and `crates/seal-helper/fuzz` has `pgp_inside` (the same inside the helper, with Sequoia)
and `own_key` (a private key brought in; both need libclang, and OpenSSL's headers like `check`); `crates/key-lookup/fuzz` has `answer` (what a
server gives as somebody's key) and `autocrypt` (a key in a mail header). Run one
from its crate with `cargo +nightly fuzz run <target> -- -max_total_time=120`.

The fixtures of `crates/compose/tests/corpus` come from a real `QTextDocument`:
`crates/compose/tests/corpus/qtextdocument.py` (needs PySide6, `python3-pyside6` on Fedora) writes them
and says how to renew them when Qt changes. The tests only read them.

The message list's benchmark is not part of `cargo test` either: `cargo bench -p my-mail-store
--bench list` writes 170 050 synthetic messages (an Inbox of 100 000) and prints the median, 95th
percentile and slowest time of counts, windows, scrolling the whole Inbox, jumps, the folder
pane's counts and removing the account (ARCHITECTURE §6 has the numbers).

The QML tests run against the real `MyMail` module with a stand-in for the Rust `Session`
(`app/qml/tests/mock/Session.qml`); a test checks that the stand-in has exactly the real one's
properties and signals. `qmltestrunner` and `qmllint` are found through
`qmake6 -query QT_INSTALL_BINS`.

To see the QML test log (including every measured text contrast ratio):

```bash
cargo test -p my-mail --test qml -- --nocapture
```

To run one QML test file by hand, after a `cargo test -p my-mail --test qml` has built the import
tree:

```bash
QT_QPA_PLATFORM=offscreen QT_FORCE_STDERR_LOGGING=1 \
  "$(qmake6 -query QT_INSTALL_BINS)/qmltestrunner" \
  -import target/tmp/qml-test-imports -input app/qml/tests/tst_Button.qml
```

## Live tests

Live tests talk to the real Microsoft identity platform and Microsoft Graph. They are
`#[ignore]`d, run only with `MY_MAIL_LIVE=1`, and never run in public CI (the `testing` skill).
They use the **test accounts only**: a Microsoft 365 work mailbox and an Outlook.com personal one,
created for testing. A provider feature is done only after its live test passed here.

**1. Sign the test accounts in, once.** Each run signs one account in with my-mail's own
registration and keeps its refresh token in your keyring as a *live-test credential*:

```bash
cargo run -p my-mail-auth --example live-sign-in -- work
cargo run -p my-mail-auth --example live-sign-in -- personal
```

It opens Microsoft's sign-in page through the OpenURI portal (or prints the address to open
yourself), waits until the browser comes back (Ctrl+C stops it), refuses a personal account for
`work` and a work account for `personal`, and stores the token as "my-mail live test: work" (or
`personal`). A slot holds one credential: signing it in again replaces what it held. Those items carry their own attributes (`xdg:schema` =
`io.github.dogusp.my-mail.LiveTestCredential`, `purpose` = `live-test`, `slot` = `work` or
`personal`), which never match a real account's, so the app never picks up a test account and the
tests never pick up a real one. The credentials stay valid as long as the tests run now and then:
each run saves the refresh token Microsoft rotates. After about 90 days unused, or when Microsoft
asks for it, run `live-sign-in` again. To remove one, delete its item in your password manager
(Seahorse, KeePassXC or KWallet).

**2. Run them.**

```bash
MY_MAIL_LIVE=1 cargo test --workspace -- --ignored
MY_MAIL_LIVE=1 cargo test -p my-mail-auth --test live -- --ignored    # sign-in only
MY_MAIL_LIVE=1 cargo test -p my-mail-core --lib live -- --ignored      # the core's accounts only
MY_MAIL_LIVE=1 cargo test -p my-mail-graph --test live -- --ignored    # Microsoft Graph: folders and lists
MY_MAIL_LIVE=1 cargo test -p my-mail-graph --test live_reading -- --ignored    # bodies, attachments, meetings
MY_MAIL_LIVE=1 cargo test -p my-mail-graph --test live_search -- --ignored     # the server's search
MY_MAIL_LIVE=1 cargo test -p my-mail-sync --test live -- --ignored     # the sync engine only
```

| Test | Needs | Checks |
| --- | --- | --- |
| `live_our_registration_is_known_for_work_and_personal_accounts` | the internet | Microsoft knows `OUR_CLIENT_ID` for work and personal accounts (the device-code endpoint; a made-up id is the control) |
| `live_a_refused_refresh_has_microsofts_error_shape` | the internet | a refused refresh comes back as `invalid_grant` with codes, trace and correlation ids, read as "sign in again" |
| `live_refresh_work`, `live_refresh_personal` | `live-sign-in work` / `personal` | the refresh, the access token on Graph (`/me`), the cached token reused, the rotated refresh token saved back, and the *old* refresh token still accepted after the rotation (what keeps an account signed in when a save fails) |
| `live_core_refresh_work`, `live_core_refresh_personal` | `live-sign-in work` / `personal` | the core's account manager over a temporary database holding the slot's account: its token service refreshes once for four callers, the token works on Graph (`/me`), and the rotated refresh token is saved back to the slot |
| `live_core_a_refused_refresh_token_needs_a_new_sign_in` | the internet | Microsoft's real refusal of an unknown refresh token marks the account "needs sign-in again" and the list says so |
| `live_folders_work`, `live_folders_personal` | `live-sign-in work` / `personal` | every documented well-known folder asked for (the ones a mail client needs must exist; the others are reported); a whole folder round whose every folder's parent is the root or another folder of the round; a folder the test makes two levels under the Inbox (and a hidden one) reaching the next rounds with the right parents, its deletion reaching them too; a made-up delta token read as "delta expired". Leftovers of a crashed run (folders named `my-mail live test …` under the Inbox) are deleted first |
| `live_messages_work`, `live_messages_personal` | `live-sign-in work` / `personal` | the Inbox's first page (every field present, newest first); a draft the test makes read through a whole round of Drafts (subject, draft, recipient, no sent time), a flag set elsewhere arriving in the next round, the draft's deletion arriving as a removal, then the draft deleted for good; a made-up delta token read as "delta expired". Leftover test drafts are deleted first |
| `live_reading_work`, `live_reading_personal` | `live-sign-in work` / `personal` | a draft the test makes, with a file, an inline picture and an attached message: its body, Reply-To and Bcc, the list with the picture's content id, the attached message read in place, the file's exact bytes, the limit, the whole message as MIME; then the draft deleted for good and read as gone |
| `live_search_work`, `live_search_personal` | `live-sign-in work` / `personal` | a draft the test makes is found by a word of its text, the start of it, in its folder, by its recipient, by size and by having no file, in the KQL my-mail writes; then it is deleted for good. Leftover test drafts are deleted first. Not run yet |
| `live_calendar_work`, `live_calendar_personal` | `live-sign-in work` / `personal` | a meeting, a whole day and a daily series the test makes 40 days ahead, seen through the calendar view with the right times, dates and kinds, checked for conflicts, and removed. Leftover test events are deleted first |
| `live_invitation_from_work_to_personal` | both sign-ins | the work account invites the personal one: the invitation opens with its event, does not conflict with itself, is answered "maybe" with another time, which reaches the organiser; the cancellation arrives and the meeting is removed. The test's mail and events are deleted on both sides |
| `a_work_mailbox_is_synced`, `a_personal_mailbox_is_synced` | `live-sign-in work` / `personal` | the sync engine reads the whole test mailbox into a temporary store (every well-known role once, every shown folder complete), then a folder with a subfolder and a draft that the test makes, flags, moves and deletes for good reach the store. Leftovers of a crashed run are deleted first |

A test whose credential is missing fails with "no work live-test credential: run `cargo run -p
my-mail-auth --example live-sign-in -- work` first". Nothing the live tests or `live-sign-in` print
names an account or holds a token; no account detail is ever written to a file in the repository.

## CI

`.github/workflows/ci.yml` runs on every push and pull request to `main`, every Monday (so that a new
advisory or a change in Fedora or the runtime shows up without a push), and by hand. Linux only.
A newer push cancels the run it supersedes. CI must be green; a red CI is fixed before anything else.

| Job | Where | Runs |
| --- | --- | --- |
| Format, licences and advisories | Ubuntu 24.04 | `cargo fmt --all --check`; `cargo deny check` (cargo-deny 0.22.3, checksum-verified); `packaging/flatpak/update-cargo-sources.sh --check`; `packaging/openssl/test-check.sh` |
| What we carry of others | Ubuntu 24.04, weekly and by hand only | `packaging/openssl/check.sh`: red when OpenSSL published a newer version of the series we ship, or when that series nears its end; `crates/discover/table/update.sh --check`: the table of mail servers is what Thunderbird published at the commit it names; `crates/trust/roots/update.sh --check` and `--newer`: the roots trusted for mail are the ones Mozilla published, and it has no newer list |
| Clippy | a `fedora:45` container (Qt 6.12, as on the development machine) | the packages from "Tools", then `cargo clippy --workspace --all-targets --locked -- -D warnings` |
| Tests | the same container, beside Clippy | the packages from "Tools" plus Xvfb, a system bus, then `xvfb-run -a cargo test --workspace --locked --no-fail-fast`; then `packaging/check-release-binary.sh --test-build target/debug/my-mail`, which must find every test hook of its list there (see "Flatpak", "The release binary has no test hooks") |
| Encryption | the same container | builds our own OpenSSL (`packaging/openssl`, checksum-verified) and runs the tests of `my-mail-cms-envelope`, `my-mail-openssl-cms` and `my-mail-seal` on it, then clippy and the tests of the helper program `my-mail-seal` (`packaging/openssl/helper.sh`): Fedora's, which Clippy and Tests build against, is not the one that ships |
| Flatpak | Flathub's `flatpak-github-actions` image (freedesktop 26.08) | validates the desktop file and the AppStream metadata, builds the Flatpak (reusing the builder cache of earlier runs, except for a tag: a release is built from scratch), uploads the bundle (`my-mail-x86_64.flatpak`, kept 90 days), then checks the built binary and the one inside the bundle for test hooks |

The tests run as an unprivileged user in the container, not as root: `prlimit --nproc` does nothing
for root, so the "no threads left" tests would fail there. They run under Xvfb because the live X11
test (compositing detection) needs an X server, and with `CI` set (GitHub sets it) it fails rather
than skips without one; everything else draws offscreen. The container's locale is set to
`C.UTF-8`, since Qt warns about a non-UTF-8 locale and the tests fail on any Qt warning. A system bus
(`dbus-daemon --system`) is started because every desktop has one: without it Chromium logs an error,
and the tests fail on any error in the app's log.

The test container is `--privileged`, for one reason: the message view starts only with Chromium's
sandbox, which needs unprivileged user namespaces. Docker's default seccomp profile refuses them
(measured: `unshare: Operation not permitted`), and Ubuntu 24.04's AppArmor setting takes the rights in
them away, so the first step turns that setting off on GitHub's throwaway machine. The tests
still run as the user `ci` without any capability. The sandbox itself is never turned off.

Every action is pinned to a full commit SHA and every container image to a digest, with the release
named in a comment. Update them by hand: look up the new release, read its notes, replace SHA and
comment together. The workflow token can only read the repository.

`cargo deny check` reads `deny.toml`: vulnerable, unmaintained, unsound and yanked crates fail;
licences must be on its list (each compatible with GPL-3.0-or-later; a new one is added only after
reading it); crates come from crates.io only; duplicate versions are reported, not fatal. Run it
locally after changing dependencies (`cargo install --locked cargo-deny`).

MPL-2.0 was added on 2026-12-15 for `cssparser`, `cssparser-macros` and `dtoa-short` (Servo's CSS
tokenizer, used by `ammonia` and by `crates/sanitize` directly). MPL-2.0 is a file-level copyleft
licence that names the GNU GPL as a "Secondary License" (section 3.3), so MPL-2.0 files can be
combined with a GPL-3.0-or-later program; they keep their own licence inside it.

To run what the Clippy and Tests jobs run, in the same image and as a user other than root, on a
copy of the working tree (from the repository root):

```bash
podman run --rm --privileged --shm-size=1g -v "$PWD":/src:ro,z registry.fedoraproject.org/fedora:45 bash -euc '
  dnf -y -q --setopt=install_weak_deps=False install qt6-qtbase-devel qt6-qtdeclarative-devel \
    qt6-qtsvg qt6-qtwebengine-devel gcc-c++ openssl-devel pkgconf-pkg-config clang-libs dbus-daemon gnome-keyring at-spi2-core xorg-x11-server-Xvfb xorg-x11-xauth tar util-linux \
    shadow-utils rustup
  useradd --create-home --uid 1001 ci
  mkdir /home/ci/src
  tar -C /src --exclude=./target --exclude=./.git -cf - . | tar -C /home/ci/src -xf -
  chown -R ci:ci /home/ci
  mkdir -p /run/dbus
  dbus-daemon --system --fork --nopidfile
  setpriv --reuid=ci --regid=ci --init-groups env HOME=/home/ci LANG=C.UTF-8 CI=true bash -euc "
    cd ~/src
    rustup-init -y -q --no-modify-path --profile minimal --default-toolchain none
    . ~/.cargo/env
    rustup toolchain install
    cargo clippy --workspace --all-targets --locked -- -D warnings
    xvfb-run -a -s \"-screen 0 1280x1024x24 -noreset\" cargo test --workspace --locked --no-fail-fast"'
```

**Windows and macOS (a trial).** `.github/workflows/ports.yml` tries to build my-mail there: the crates with their tests, the
app with Qt's own build (`.github/ports/qt.txt`), and the helper with its sandbox, our OpenSSL and Sequoia. It is
started by hand (`gh workflow run ports.yml`, or for some parts alone `-f systems=windows-2025 -f parts=packages`; `parts=installer` makes, installs and removes
the installer for Windows with a stand-in in it, within minutes) and by changes to itself. A new crate has to be named in one of its
groups, which CI checks at every push (`ports.py groups`). The core and the store have jobs of their own, the store two: one takes the tests of
calendars and contacts (`--only`), the other all the rest (`--without` the same words), which the check compares. Its steps go on after a fault, and the job is red at the end: what failed is in its summary, grouped by
cause, and the logs are kept for 3 days. Tests known to fail there are named in `.github/ports/ports.py` (`KNOWN`).

Building is not running, so it also starts the app on those machines' real desktops (`app/tests/tour.rs`): signing in through the
system's browser at the tests' stand-in for Microsoft, opening a formatted message, closing. What the app shows is read
through UI Automation on Windows and the accessibility API on macOS, and pictures are kept with the logs. The same test then runs on the installed
packages (see "Packages"). It uses the user's real folders and credential store there, so it runs only with
`MY_MAIL_THROWAWAY_MACHINE=yes`; on Linux it is an ordinary test with folders of its own.

There it also tries what only that system has (`app/tests/tour/{windows,macos}_own.rs`): on Windows the maximised and the snapped
window against the screen's room, what the title bar answers to the system, a contrast theme switched on and off, and the icon's
tasks; on a Mac every line of the menu bar, the system's window buttons, full screen, the number in the Dock and the way back from
there; on both, the names and roles their screen readers get. `system.txt`, `narrator.txt`, `voiceover.txt` and `menu-bar.txt` are
kept beside the pictures.

Those machines can't show everything. Before a release this is tried by hand:

| Where | What |
| --- | --- |
| Windows 11 in a virtual machine | the snap layouts with `Win+Z` and choosing one; `Win+Up` and snapping with 125, 150 and 200 % scaling, and with two screens of different scaling; the taskbar at another edge and hiding itself; `Alt+Space`; the four contrast themes; the number on the icon after an installation; the icon's "New mail" and "Search" while my-mail runs and while it doesn't; a mail read and written with Narrator; keys with `Ctrl+Alt` on a keyboard with AltGr |
| A Mac | how the buttons stand in the title area, and a double click there with each setting of macOS; every key of the menu bar in the main window, in a message's and in a draft's; Services and the input of accents in the writing window; the Dock's menu; ⌘Q with a mail in its undo time; a mail read and written with VoiceOver; notifications, and the keychain's question after an update |
A new crate has to be added to one of its groups; its first step says when one is missing.

## Flatpak

The package is `packaging/flatpak/io.github.dogusp.my-mail.yml` (ARCHITECTURE §10), with the
desktop file, the AppStream metadata and the icon next to it. Install the tools once:

```bash
sudo dnf install flatpak-builder appstream desktop-file-utils
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak remote-add --user --if-not-exists flathub-beta https://dl.flathub.org/beta-repo/flathub-beta.flatpakrepo
flatpak install --user flathub-beta org.kde.Sdk//6.12-beta org.kde.Platform//6.12-beta
flatpak install --user flathub org.freedesktop.Sdk.Extension.rust-stable//26.08
```

**The runtime** (decided 2026-12-23): `org.kde.Platform` 6.12, used only as the carrier of Qt.

- *Qt 6.12 is the LTS series* and what the app is developed and tested with. The 6.11 series got its last
  release (6.11.3) in October 2026 and its open-source support ended on 2026-09-30, so its WebEngine, which
  shows untrusted mail, would live on fixes picked by hand.
- *WebEngine is in the 6.12 runtime itself* (since 2026-11-04, with the patches that make Chromium's
  sandbox through Flatpak), so the manifest has no `base`. There is no 6.12 branch of
  `io.qt.qtwebengine.BaseApp` and its maintainers plan none.
- *Not stable yet:* on 2026-12-23 it is on `flathub-beta` only, as `6.12-beta`, built on 2026-11-15 with Qt
  6.12.0. That Qt has a fault that 6.12.1 (and 6.11.3) has not: a list that comes from a signal's `var`
  argument is empty in a function that takes `list<string>`, so such a list is made anew before it is
  handed on (`ComposeView.qml`, dropped files). The stable runtime is to have 6.12.1. KDE renamed the branch to `6.12` for Flathub on 2026-12-20; the first try to publish it, on
  2026-12-22, failed because its builds were not finished, and they have succeeded since.

When `flatpak remote-info flathub org.kde.Platform//6.12` answers, `runtime-version` becomes `'6.12'` and the
beta remote goes, here and in CI. That has to happen before the Flathub submission: Flathub
accepts only stable runtimes.

Build, install and run it:

```bash
flatpak-builder --user --install --install-deps-from=flathub --force-clean \
  --state-dir ~/.cache/my-mail-flatpak/state ~/.cache/my-mail-flatpak/build \
  packaging/flatpak/io.github.dogusp.my-mail.yml
flatpak run io.github.dogusp.my-mail
```

`flatpak run` does not pass signals on to the sandbox: `timeout 10 flatpak run …` ends the
sandbox's launcher and leaves the window open. To see the clean shutdown, signal the app
itself: `pkill -TERM -x my-mail`. On X11 inside a Wayland session the sandbox has no X11 socket
(`fallback-x11`); to try X11 there, add `--socket=x11 --env=QT_QPA_PLATFORM=xcb` to `flatpak run`.

The build is offline: Cargo gets every crate from `packaging/flatpak/cargo-sources.json`, generated
from `Cargo.lock`. **Every change to `Cargo.lock` regenerates it in the same commit** (CI fails
otherwise):

```bash
packaging/flatpak/update-cargo-sources.sh          # rewrite it
packaging/flatpak/update-cargo-sources.sh --check  # what CI runs
```

The script fetches `flatpak-cargo-generator.py` from flatpak-builder-tools at a pinned commit and
checks its SHA-256. Its Python packages come only from
`packaging/flatpak/cargo-generator-requirements.txt`, every one (dependencies included) pinned with
its hashes and installed with `pip --require-hashes --no-deps` into a throwaway virtual environment.
The generator then runs with the network cut off (a Python audit hook refuses every name lookup
and connection): `Cargo.lock` already has every crate's checksum. To update those packages, edit
`cargo-generator-requirements.in` and recompile the lock with the command written at its top
(`uv pip compile --universal --generate-hashes …`).

**The release binary has no test hooks.** Test builds of the app are built with the
`test-endpoints` feature, which the app's own dev-dependencies turn on, so every `cargo test` and
`cargo build --all-targets` binary has it. Such a binary reads test-only settings from the
environment (`MY_MAIL_TEST_IDENTITY_PLATFORM`, a fake identity platform, sign-in address and
Microsoft Graph; `MY_MAIL_TEST_PICTURE_SERVER`, a server for remote pictures; `MY_MAIL_TEST_GOOGLE` and `MY_MAIL_TEST_DAV`, made-up Google and
`CardDAV` servers; `MY_MAIL_TEST_SYSTEM`, the system whose windows it draws), and a
release must never ship one. `cargo build --release -p my-mail`, which the manifest runs, does not
enable the feature, and `packaging/check-release-binary.sh` proves it on the binary itself: it exits
0 when the binary is clean, 1 when it contains a test hook or the wrong OpenSSL (`my-mail-seal` has ours, nothing else has any), and 2 when the path is missing, empty,
unreadable or no program of Linux, Windows or macOS, so a wrong path never passes. With `--test-build` it is asked the
opposite, about a test build: 0 when every hook of its `FORBIDDEN` list is in the binary, 1 when one is
missing, 2 as before. It runs in these places:

- in the manifest, on the three programs before they are installed: a test build fails the
  Flatpak build;
- in CI's Flatpak job, on the build directory's `files/bin/my-mail` and on the binary inside the
  bundle (installed with `--no-deps` into a throwaway `FLATPAK_USER_DIR`), the very bundle the
  release workflow attaches; the release is drafted only after that job passed;
- in the scripts of the other packages, on the programs built and on those inside the finished package ("Packages");
- in CI's tests job, with `--test-build` on `target/debug/my-mail`, where it must return 0: if a hook is
  renamed without updating the `FORBIDDEN` list, this turns CI red. (The first form would not notice: it
  refuses a test build for any one hook.)

A new test-only environment variable is added to `FORBIDDEN` in the same commit. To check by hand:

```bash
cargo build -p my-mail --release
packaging/check-release-binary.sh target/release/my-mail              # "has no test hooks", status 0
cargo test -p my-mail --no-run
packaging/check-release-binary.sh --test-build target/debug/my-mail   # "has every test hook of the list", status 0
packaging/check-release-binary.sh target/debug/my-mail                # "contains the test hook", status 1
```

Validate the metadata after editing it:

```bash
desktop-file-validate packaging/flatpak/io.github.dogusp.my-mail.desktop
appstreamcli validate --explain packaging/flatpak/io.github.dogusp.my-mail.metainfo.xml
```

**Permissions** (`finish-args`), the narrowest that work, each with its reason in the manifest:
`--socket=wayland`, `--socket=fallback-x11` (X11 only where there is no Wayland), `--share=ipc`
(X11 shared memory), `--device=dri` (the GPU, for Qt Quick) and `--share=network` (Microsoft Graph
and the sign-in's loopback redirect). Nothing else: the light/dark and accessibility settings,
notifications, the file chooser, opening links and the keyring all go through portals, which need no
permission. The message view's sandbox needs none either: WebEngine asks Flatpak's own portal for it. The
KDE runtime hands every app KDE's settings file (`kdeglobals`), which the manifest takes away
again, and a few KDE session-bus names, which stay: my-mail uses none of them, but Flathub refuses every
manifest with `--no-talk-name` and grants no exception. A new permission needs a reason in the
manifest and in the commit message.

**Flathub's own check** is `flatpak-builder-lint`; run it before the submission, on the manifest and on the
repository that `flatpak-builder --repo=…` wrote:

```bash
flatpak install --user flathub org.flatpak.Builder
flatpak run --command=flatpak-builder-lint --filesystem="$PWD" org.flatpak.Builder \
  manifest packaging/flatpak/io.github.dogusp.my-mail.yml
```

On 2026-12-23 it refuses one thing that is still to do: the metadata has no screenshots. The app id
names the repository, as Flathub asks of an id under `io.github.`: `io.github.dogusp.my-mail` stands for
`github.com/dogusp/my-mail` (with four parts, the linter's `get_proj_url` takes the last one as it is, so
`my_mail` would not be found). An id cannot be changed after the submission. A D-Bus object path cannot
hold a `-`: ours is `/io/github/dogusp/my_mail`, as the Desktop Entry specification writes it.

The metadata's licence is `GPL-3.0-or-later AND Ubuntu-font-1.0`: the binary contains the Ubuntu
Sans fonts. Both licence texts are installed under `/app/share/licenses/io.github.dogusp.my-mail/`:
`UBUNTU-FONT-LICENCE.txt`, and `my-mail/LICENSE`, which flatpak-builder installs by itself.

## Packages

Beside the Flatpak there are three packages for direct download (`target/plans/ports.md`, §3). They are built and
tried by scripts, here and in `release.yml` (which takes those for Windows and macOS from `ports.yml`), and nothing of them is published before the owner says so.

| Package | Its Qt | For | Folder |
| --- | --- | --- | --- |
| `.deb` | Qt's own build, in `/opt/my-mail` | Debian 12 and 13, Ubuntu 24.04 and 26.04 | `packaging/deb` |
| AppImage | the same | other distributions with glibc 2.34 or newer | `packaging/appimage` |
| `.rpm` | the distribution's | Fedora 45 and later | `packaging/rpm` |

```bash
packaging/build-packages.sh --jobs 6                 # all three of HEAD, into target/packages/packages
packaging/build-packages.sh --test-build deb rpm     # these two, and the end-to-end tests to try them with
packaging/test-packages.sh target/packages           # each on clean systems, in containers
packaging/collect-sources.sh target/packages         # the source of what they carry (about 1 GB)
packaging/tests/work-folder.sh                       # after a change to work-folder.sh: no other folder is touched
packaging/tests/signatures.sh                        # after a change to check-signatures.sh: what it refuses
packaging/tests/flatpak.sh my-mail.flatpak target/packages   # a Flatpak bundle, with the test programs of --test-build
```

`--work <folder>` takes another folder than `target/packages`. It has to be new, empty or made by the script before (a
marker file, `.my-mail-packages`, says so); any other is refused, for the script empties parts of it.

Only `podman` or `docker` is needed. One step fetches (`packaging/fetch.sh`, everything against a checksum); the others run without
network. A commit is built, never the working tree. The images are pinned by digest,
Qt's archives, Rust and AppImage's tools by checksum or version, and every time stamp is the commit's.
What the images install from their distributions is the newest of the day.

*Two builds from nothing are not yet the same to the byte* (measured on 2026-12-23). Wrapping the same program is, and
all of the Rust code is; two of Qt's tools are not. `rcc` writes the time of the build into the resources, because
`cxx-qt` 0.10.0 starts it without the environment and so without `SOURCE_DATE_EPOCH`; and `qmlcachegen` compiled one
function of `MailBodyView.qml` in one run and left it to the interpreter in the other. Both are to be repaired in those projects.

**Windows and macOS** cannot be built here. `ports.yml` builds them on GitHub's machines, then installs, starts and
removes them on other ones; they are artifacts of that run for 3 days and nothing more.

| Package | Its Qt | For | Folder |
| --- | --- | --- | --- |
| `my-mail-<version>-x86_64-setup.exe` (Inno Setup) | Qt's own build, laid out by `windeployqt` | Windows 10 and 11, for the user alone, without administrator rights | `packaging/windows` |
| `my-mail-<version>-universal.dmg` | Qt's own build, laid out by `macdeployqt` | macOS 14.4 and later, both processors in one | `packaging/macos` |

```bash
packaging/windows/build.sh --test-build target/package   # in Git's bash, or packaging/macos/build.sh on a Mac
MY_MAIL_THROWAWAY_MACHINE=yes packaging/windows/test.sh target/package target/installed   # deletes my-mail's data there
packaging/icons.py                                       # after a change to the drawing of the icon
```

Neither is signed with a certificate (CLAUDE.md, 2026-12-23). The bundle for macOS is signed "ad hoc", because Apple silicon starts
nothing without a signature. Removing my-mail on Windows keeps the mail; the uninstaller asks whether it should go too
(`/REMOVEMAIL` when silent), and then my-mail itself removes the sign-ins and its own files (`my-mail.exe --remove-everything`). Installer and
uninstaller touch only what an installed my-mail wrote (`my-mail.files`): a folder with other files is refused, and files that others put
beside ours stay. A damaged my-mail, even one without that list, is mended by installing over it, and then nothing unknown is deleted; without the list
both Windows' entry for it and `my-mail.exe` have to say that it is there. On macOS
removing is putting the app in the bin, and the mail stays.

`--remove-everything` touches a folder only when the database in it has my-mail's mark. After a crash the mark can be in the database's log alone
(`mail.db-wal`); SQLite then says from a copy of both what is so, and the folder stays as it was, whosever it is (`crates/store/src/mark.rs`). It
goes by the names things are made with: whoever makes a file or folder in one of my-mail's folders names it with
`my_mail_system::ours!` and takes its path from that name; a test in `app/src/uninstall.rs` fails for one that asks where a folder is and isn't
known. It ends with 1 when sign-ins are left, with 2 when anything is left in the folder, whosever it is, with 3 for both, and with 4 when my-mail runs:
then nothing was touched, and the uninstaller says so.

**Private keys** (`Kind::Precious`): nobody could bring one back. Before its question the uninstaller asks `my-mail.exe --has-keys`: 0 none, 1 there are,
2 it could not be found out. Only with 1 the question names them, and only a "Yes" to that question starts `--remove-everything-and-keys`. In every other
case, also with `/REMOVEMAIL`, `keys/` stays as it is, with the passphrases of its keys in the Credential Manager, and is told of as left behind (2),
unless it is certain that none of the user's keys is in it.

**One folder, two wrappers.** `packaging/bundle` builds my-mail on a RHEL 9 compatible system, which Qt's own build for
Linux is made for, and lays out the program with the parts of Qt it needs: the QML modules
`qmlimportscanner` finds, a list of plugins (`lay_out.py`), and every library those are linked to. `outside.txt`
is what is left for the system to have. Two tables answer for each of its lines, and the build stops when one is
missing or too many: `deb/depends.txt` (which Debian package has it) and `appimage/carried.txt` (whether the AppImage carries it).

**Three programs, one folder.** `my-mail-seal` (signed and encrypted mail, with our own OpenSSL, `packaging/openssl`) and `my-mail-pst`
(Outlook's files) stand beside `my-mail` in every package, for `my_mail_confine::Program::beside_this_one` looks there and nowhere else. The tests put two small programs beside them
(`crates/seal/examples/seal_installed.rs`, `crates/pst-helper/examples/pst_installed.rs`) that find them in the same way and have them work; they print how well the kernel locks
them in.

**The `.rpm`** is linked to a part of Qt that belongs to one minor version (`Qt_6.12_PRIVATE_API`; the interface
compiled ahead of time uses it), so it has to be built again when Fedora moves to the next. openSUSE Tumbleweed has the same Qt but names that
part otherwise, and refuses the package (tried on 2026-12-23): there it is the AppImage or the Flatpak.

**Which package a copy came with** is one word (`deb`, `rpm`, `AppImage`) in `../share/my-mail/package`, seen from the
folder of the program. In the Flatpak there is `/.flatpak-info` instead, and a build of one's own has neither.

**Sandbox.** It is never turned off. The `.deb` brings an AppArmor profile for Ubuntu (`packaging/apparmor`). An AppImage
cannot: on Ubuntu 24.04 and later it says that the system doesn't allow a sandbox and shows no formatted
messages. There the `.deb` or the Flatpak is the way.

**Fonts and dictionaries.** The `.deb` and the `.rpm` install Ubuntu Sans for the messages too. The engine finds fonts
through fontconfig only, so in the AppImage a message without a font of its own is shown in the system's
sans-serif. Spelling uses the dictionaries that are installed; none is shipped.

**Removing** a package leaves mail, settings and sign-ins where they are, a purge too: they are the user's.

**Updates.** The `.deb` and the AppImage carry a browser engine, and nobody updates it but us: a release follows every
security release of Qt WebEngine within days. New versions go into `bundle/qt.txt` and `sources.txt` together. my-mail
itself asks nobody whether there is a new one; the AppImage's update address is for tools the user starts.

**Licences and source.** The licence texts of everything in the `.deb` and the AppImage are in `/opt/my-mail/licences`
(`usr/licences` in the AppImage), except those of the Rust libraries, which the program shows itself (Settings, About). Qt's
are its own lists of its parts and their authors (SPDX), Chromium's included, and in `qt/texts` the texts those lists only
name. Which texts each system needs is noted in `bundle/licences/needed.txt`; CI checks at every push that they are all
there and that the note was made with the Qt in use (`packaging/tests/licences.sh`), and the build stops when Qt's lists say
otherwise. After a new Qt: `bundle/licences.py --note <system> <folder sbom>`, for all three. `runtime` has those of the program at the start of the
AppImage and of the libraries linked into it, libfuse (LGPL) among them; when its version changes in
`Containerfile.wrap`, they and `sources.txt` are to be looked at again by hand.

Qt, libfuse and some of the AppImage's libraries come under terms that ask for their source: `collect-sources.sh` puts
the exact archives (checked by checksum; Rocky Linux's by its signature, `bundle/check-signatures.sh`) into `my-mail-<version>-sources.tar`, and a release has it on the
same page as the packages. `licences/SOURCES.txt` in the package says so.

**To be done in a virtual machine**, because containers share this computer's kernel, which has no AppArmor. On a fresh
Ubuntu 24.04 desktop, and again on 26.04, with a copy of `packaging/` and of the `--work` folder of a `--test-build` in `~/p`:

1. `sysctl kernel.apparmor_restrict_unprivileged_userns` answers 1: the restriction is on.
2. `sudo ln -s ~/p/packaging /packaging; sudo ln -s ~/p/work/src /src; sudo ln -s ~/p/work/build/tests /built`,
   then `sudo MY_MAIL_THROWAWAY_MACHINE=yes bash /packaging/tests/package.sh ~/p/work/packages/my-mail_*_amd64.deb`. It has to end with "the user's mail is still
   there": a formatted message was shown, so the profile works. (`package.sh` needs a machine that can be thrown away.)
3. `sudo apt install ~/p/work/packages/my-mail_*_amd64.deb`, then `sudo aa-status | grep my-mail` names `my-mail` and
   `my-mail-engine`. After `sudo reboot` it still does.
4. Without the profile (`sudo apparmor_parser -R /etc/apparmor.d/my-mail`), run the test program of step 2 again: it must
   fail, and my-mail must say that the system doesn't allow a sandbox.
5. The same command as in step 2 with the `.AppImage` must fail in the same way. Then try whether a profile for the file's
   own path, with `userns,`, reaches what it starts; if so, the guide can name that way.
6. `sudo apt purge my-mail`: `aa-status` names neither, and `/etc/apparmor.d/my-mail` is gone.
7. By hand on Wayland and on X11: the window, its icon and title bar, a `mailto:` link from the browser.

## Releases

Only the owner releases, after testing the build on real accounts (CLAUDE.md). The versions follow
Semantic Versioning, one version for the workspace (`[workspace.package]` in `Cargo.toml`), and
`CHANGELOG.md` follows Keep a Changelog, in words for users, with `Unreleased` on top. Every
user-visible change adds a line under `Unreleased` in the same commit.

When the owner says to release `X.Y.Z`:

1. Move the `Unreleased` entries under `## [X.Y.Z] - YYYY-MM-DD`, update the links at the bottom,
   set `version = "X.Y.Z"` in `Cargo.toml` (and `Cargo.lock` follows with `cargo update -w`), add a
   `<release version="X.Y.Z" date="YYYY-MM-DD">` to the AppStream metadata (replacing the
   `type="development"` entry that stands there until the first release; AppStream requires a
   `<releases>` list), regenerate
   `cargo-sources.json`.
2. Commit "Release X.Y.Z: <headline>", tag `vX.Y.Z` on it, push both.
3. `.github/workflows/release.yml` checks first that the tag, `Cargo.toml`, `CHANGELOG.md` and the AppStream metadata
   agree (`packaging/release-notes.sh X.Y.Z` prints that version's notes). Then it runs the whole CI on the tag, builds every package
   from it, and installs, starts and removes each on clean systems. Only when all of that passed does it create a **draft** GitHub
   release with those notes and these files. The owner publishes the draft.

   | File | |
   | --- | --- |
   | `my-mail-X.Y.Z-x86_64.flatpak` | Linux, in Flatpak's sandbox |
   | `my-mail_X.Y.Z-1_amd64.deb` | Debian and Ubuntu |
   | `my-mail-X.Y.Z-1.fc45.x86_64.rpm` | Fedora |
   | `my-mail-X.Y.Z-x86_64.AppImage`, `.zsync` | other Linux distributions |
   | `my-mail-X.Y.Z-x86_64-setup.exe` | Windows |
   | `my-mail-X.Y.Z-universal.dmg` | macOS, both kinds of Mac |
   | `my-mail-X.Y.Z-sources.tar` | the source of Qt, OpenSSL and the other libraries the packages carry |
   | `SHA256SUMS` | the checksums of all of them |

   The licence texts of what a package carries are inside it. `packaging/assemble-release.sh` puts the files together, and stops when one is
   missing, not known, or no longer what was built and tried.
4. my-mail is not submitted to Flathub: its rules accept no manifest written with AI help (2026-12-23). The Flatpak
   on the release page fetches its runtime from there all the same.

**A trial** does all of it but the last step, for any commit, and makes no release and no tag. What a release would offer is kept
for 3 days as the artifact `release` of the run, with the notes from `Unreleased` in `release-notes`:

```bash
gh workflow run release.yml --ref main
```

Only the job that makes the draft may write to the repository, and it exists only for a pushed tag. It builds nothing and has no code of the
repository: it checks the list of checksums and hands the files over.

## Rules for changes

- One change, one purpose; its tests and its docs in the same commit.
- A new dependency needs a reason in the commit message. Prefer well-maintained crates with a licence
  compatible with GPL-3.0 (MIT, Apache-2.0, BSD, MPL-2.0, LGPL). `cargo deny check` must pass, and
  `packaging/flatpak/cargo-sources.json` is regenerated with the new `Cargo.lock`.
- Never commit a token, a password, a real mailbox's content or a client secret (the app has none).
- A new QML file or resource is added to `app/qml_module.rs`; a test fails when the list and the
  files on disk differ.
