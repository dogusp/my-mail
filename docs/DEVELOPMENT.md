# Development

## Tools

| Tool | Version | Where from |
| --- | --- | --- |
| Rust | latest stable, edition 2024 (pinned by `rust-toolchain.toml`); at least 1.90 (`rust-version`) | `rustup` (https://rustup.rs) |
| Qt | 6.12 or newer: Qt Quick, Qt Quick Controls, Qt Quick Test, Qt SVG, Qt Network (Qt WebEngine from M3) | the distribution's packages (below) |
| D-Bus daemon | any | the distribution's packages; the tests start a private bus with `dbus-daemon` |
| C++ compiler | GCC or Clang | the distribution's packages |
| Flatpak tooling | `flatpak-builder` | for packaging |

Linux is the only platform (2026-12-15); there is nothing to set up for Windows or macOS.

Qt 6.12 is the version the project is built and tested with; older versions are not tested.
Rust 1.90 is the minimum because from 1.90 on the toolchain links x86_64 Linux binaries with its
bundled `rust-lld` (below), and `zbus` needs 1.89.

Fedora packages:

```bash
sudo dnf install qt6-qtbase-devel qt6-qtdeclarative-devel qt6-qtsvg gcc-c++ dbus-daemon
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

`cargo test --workspace` runs everything, headless (no display is needed):

| Test | What it runs |
| --- | --- |
| `crates/core` unit and `tests/lifecycle.rs`, `tests/signals.rs` | the core's start, commands, events, shutdown (pending work, timeouts, a failing driver) and signals |
| `crates/core/tests/start_failures.rs` | starting the core with no file descriptors or no threads left (child processes limited with `prlimit`): a `CoreError::Runtime`, never a panic |
| `app` unit tests | the command line, the event dispatcher, the bridge's view of the core's status |
| `app/tests/qml.rs` | `qmltestrunner` on `app/qml/tests/` with `QT_QPA_PLATFORM=offscreen`, and `qmllint` on the module. **Any QML warning fails it.** |
| `app/tests/app.rs` | the built binary, offscreen: it opens without a single Qt or QML warning, shows the core's status, and exits 0 on `SIGTERM` and `SIGINT` (also during start-up and twice); `--help`, `--version`, bad `--theme`, Qt's own options, output to a full device, a core that cannot start |

Property tests (`proptest`) run inside these with 256 cases each; `PROPTEST_CASES=10000 cargo test
--workspace` runs more. A failing case is saved under `proptest-regressions/` next to the crate and
replayed first on every later run; those files are committed. The tests also use `kill` and
`prlimit` (util-linux), which every Linux system has.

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

## CI

`.github/workflows/ci.yml` runs on every push and pull request to `main`, every Monday (so that a new
advisory or a change in Fedora or the runtime shows up without a push), and by hand. Linux only.
A newer push cancels the run it supersedes. CI must be green; a red CI is fixed before anything else.

| Job | Where | Runs |
| --- | --- | --- |
| Format, licences and advisories | Ubuntu 24.04 | `cargo fmt --all --check`; `cargo deny check` (cargo-deny 0.22.3, checksum-verified); `packaging/flatpak/update-cargo-sources.sh --check` |
| Clippy and tests | a `fedora:45` container (Qt 6.12, as on the development machine) | the packages from "Tools" plus Xvfb, then `cargo clippy --workspace --all-targets --locked -- -D warnings` and `xvfb-run -a cargo test --workspace --locked` |
| Flatpak | Flathub's `flatpak-github-actions` image (freedesktop 26.08) | validates the desktop file and the AppStream metadata, builds the Flatpak, uploads the bundle (`my-mail-x86_64.flatpak`, kept 90 days) |

The tests run as an unprivileged user in the container, not as root: `prlimit --nproc` does nothing
for root, so the "no threads left" tests would fail there. They run under Xvfb because the live X11
test (compositing detection) needs an X server, and with `CI` set (GitHub sets it) it fails rather
than skips without one; everything else draws offscreen. The container's locale is set to
`C.UTF-8`, since Qt warns about a non-UTF-8 locale and the tests fail on any Qt warning.

Every action is pinned to a full commit SHA and every container image to a digest, with the release
named in a comment. Update them by hand: look up the new release, read its notes, replace SHA and
comment together. The workflow token can only read the repository.

`cargo deny check` reads `deny.toml`: vulnerable, unmaintained, unsound and yanked crates fail;
licences must be on its list (each compatible with GPL-3.0-or-later; a new one is added only after
reading it); crates come from crates.io only; duplicate versions are reported, not fatal. Run it
locally after changing dependencies (`cargo install --locked cargo-deny`).

To run what the Clippy and tests job runs, in the same image and as a user other than root, on a
copy of the working tree (from the repository root):

```bash
podman run --rm -v "$PWD":/src:ro,z registry.fedoraproject.org/fedora:45 bash -euc '
  dnf -y -q --setopt=install_weak_deps=False install qt6-qtbase-devel qt6-qtdeclarative-devel \
    qt6-qtsvg gcc-c++ dbus-daemon xorg-x11-server-Xvfb xorg-x11-xauth tar util-linux shadow-utils \
    rustup
  useradd --create-home --uid 1001 ci
  mkdir /home/ci/src
  tar -C /src --exclude=./target --exclude=./.git -cf - . | tar -C /home/ci/src -xf -
  chown -R ci:ci /home/ci
  setpriv --reuid=ci --regid=ci --init-groups env HOME=/home/ci LANG=C.UTF-8 CI=true bash -euc "
    cd ~/src
    rustup-init -y -q --no-modify-path --profile minimal --default-toolchain none
    . ~/.cargo/env
    rustup toolchain install
    cargo clippy --workspace --all-targets --locked -- -D warnings
    xvfb-run -a cargo test --workspace --locked"'
```

## Flatpak

The package is `packaging/flatpak/io.github.dogusp.MyMail.yml` (ARCHITECTURE §10), with the
desktop file, the AppStream metadata and the icon next to it. Install the tools once:

```bash
sudo dnf install flatpak-builder appstream desktop-file-utils
flatpak remote-add --user --if-not-exists flathub https://dl.flathub.org/repo/flathub.flatpakrepo
flatpak remote-add --user --if-not-exists flathub-beta https://dl.flathub.org/beta-repo/flathub-beta.flatpakrepo
flatpak install --user flathub-beta org.kde.Sdk//6.12-beta org.kde.Platform//6.12-beta
flatpak install --user flathub org.freedesktop.Sdk.Extension.rust-stable//26.08
```

**The runtime.** my-mail needs Qt 6.12. On 2026-12-15 Flathub's stable remote has KDE runtime 6.11
(Qt 6.11.3) at most; the 6.12 runtime is on `flathub-beta`, under the branch `6.12-beta`, built on
freedesktop 26.08 (hence `rust-stable//26.08`). When Flathub publishes `org.kde.Platform//6.12`,
`runtime-version` becomes `'6.12'` and the beta remote is no longer needed, here and in CI. That has
to happen before the Flathub submission: Flathub accepts only stable runtimes.

Build, install and run it:

```bash
flatpak-builder --user --install --install-deps-from=flathub --force-clean \
  --state-dir ~/.cache/my-mail-flatpak/state ~/.cache/my-mail-flatpak/build \
  packaging/flatpak/io.github.dogusp.MyMail.yml
flatpak run io.github.dogusp.MyMail
```

The build is offline: Cargo gets every crate from `packaging/flatpak/cargo-sources.json`, generated
from `Cargo.lock`. **Every change to `Cargo.lock` regenerates it in the same commit** (CI fails
otherwise):

```bash
packaging/flatpak/update-cargo-sources.sh          # rewrite it
packaging/flatpak/update-cargo-sources.sh --check  # what CI runs
```

The script fetches `flatpak-cargo-generator.py` from flatpak-builder-tools at a pinned commit,
checks its SHA-256 and runs it in a throwaway Python virtual environment.

Validate the metadata after editing it:

```bash
desktop-file-validate packaging/flatpak/io.github.dogusp.MyMail.desktop
appstreamcli validate --explain packaging/flatpak/io.github.dogusp.MyMail.metainfo.xml
```

**Permissions** (`finish-args`), the narrowest that work, each with its reason in the manifest:
`--socket=wayland`, `--socket=fallback-x11` (X11 only where there is no Wayland), `--share=ipc`
(X11 shared memory), `--device=dri` (the GPU, for Qt Quick) and `--share=network` (Microsoft Graph
and the sign-in's loopback redirect). Nothing else: the light/dark and accessibility settings,
notifications, the file chooser, opening links and the keyring all go through portals, which need no
permission. A new permission needs a reason in the manifest and in the commit message.

The metadata's licence is `GPL-3.0-or-later AND Ubuntu-font-1.0`: the binary contains the Ubuntu
Sans fonts. Both licence texts are installed to `/app/share/licenses/io.github.dogusp.MyMail/`.

## Releases

Only the owner releases, after testing the build on real accounts (CLAUDE.md). The versions follow
Semantic Versioning, one version for the workspace (`[workspace.package]` in `Cargo.toml`), and
`CHANGELOG.md` follows Keep a Changelog, in words for users, with `Unreleased` on top. Every
user-visible change adds a line under `Unreleased` in the same commit.

When the owner says to release `X.Y.Z`:

1. Move the `Unreleased` entries under `## [X.Y.Z] - YYYY-MM-DD`, update the links at the bottom,
   set `version = "X.Y.Z"` in `Cargo.toml` (and `Cargo.lock` follows with `cargo update -w`), add a
   `<release version="X.Y.Z" date="YYYY-MM-DD">` to the AppStream metadata, regenerate
   `cargo-sources.json`.
2. Commit "Release X.Y.Z: <headline>", tag `vX.Y.Z` on it, push both.
3. `.github/workflows/release.yml` runs the whole CI on the tag, checks that the tag, `Cargo.toml` and
   `CHANGELOG.md` agree (`packaging/release-notes.sh X.Y.Z` prints that version's notes), and
   creates a **draft** GitHub release with those notes, `my-mail-X.Y.Z-x86_64.flatpak` and
   `SHA256SUMS`. The owner publishes the draft.
4. Flathub (from R1): the Flathub repository's manifest is this one with the `dir` source replaced
   by a `git` source pinned to the tag and its commit.

## Rules for changes

- One change, one purpose; its tests and its docs in the same commit.
- A new dependency needs a reason in the commit message. Prefer well-maintained crates with a licence
  compatible with GPL-3.0 (MIT, Apache-2.0, BSD, MPL-2.0, LGPL). `cargo deny check` must pass, and
  `packaging/flatpak/cargo-sources.json` is regenerated with the new `Cargo.lock`.
- Never commit a token, a password, a real mailbox's content or a client secret (the app has none).
- A new QML file or resource is added to `app/qml_module.rs`; a test fails when the list and the
  files on disk differ.
