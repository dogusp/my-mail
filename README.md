# my-mail

A native mail client for **Linux, Windows and macOS**, written in **Rust** with a **Qt Quick** interface. It is
the same program on every system and every Linux desktop, and it is free and open source for good.

> **Status: in development. There is no release and nothing to download yet.** my-mail is tested against stand-ins for the
> mail servers and has not run against real accounts, so do not use it for your daily mail. It is developed on Linux.
> For Windows and macOS it is built and tried on GitHub's machines only. What is left is in [docs/ROADMAP.md](docs/ROADMAP.md).

## What is built

- **Accounts:** Microsoft 365 and Outlook.com, Google, Yahoo, iCloud, Fastmail, and other servers with IMAP and SMTP. Several at once.
- **Mail:** folders, conversations, writing with formatting and attachments, search, flags, categories, snooze,
  signatures, an Outbox, and mail that stays readable offline. With Microsoft also Focused and Other, and automatic replies.
- **Meetings, with Microsoft:** the agenda of today and the next 7 days (read only), the next meeting beside your mail, and
  invitations answered from the message. Those that come to other accounts are shown, but cannot be answered yet.
- **Undo** for what you do to your mail, sending included; permanent deletion cannot be taken back. A
  command palette has every command, and everything can be done with the keyboard.
- **Its own interface:** GNOME, KDE Plasma, Xfce or a bare Wayland compositor show the same window; Wayland first, X11 too.
- **Safe with what strangers send:** HTML is sanitised, scripts never run, and remote pictures load only when you ask.

## What is still missing

- Sending from a Google account that is connected through Google's own sign-in. With an app password it can send.
- With IMAP accounts: my-mail's own copy in Sent, and drafts that other devices see.
- The full calendar, contacts, signed and encrypted mail (S/MIME and OpenPGP), rules, and importing and exporting mail. Parts of
  them are written, but none can be used in the app yet.
- A run against real accounts.

All of this comes before the first release. The [user guide](docs/GUIDE.md) so far explains mail with Microsoft accounts on Linux.

## Principles

- **Free and open source, forever.** GPL-3.0-or-later. No paid tier, no paid features, no ads.
- **No server of ours.** The app talks to your mail provider directly. There is no account with us,
  no telemetry, no analytics, no crash reporting that leaves your computer unless you send it.
- **Your sign-in stays with your system.** Passwords and tokens live in the operating system's credential store
  (Secret Service on Linux, Credential Manager on Windows, Keychain on macOS), never in our files or logs.

## Technology

Rust (core: accounts, sync, storage, search) · Qt 6 Qt Quick (interface, drawn by our own controls) ·
`cxx-qt` (the bridge) · SQLite (local cache and FTS5 full-text search) · Qt WebEngine (showing
HTML mail, sandboxed).

The first release will be on the project's GitHub release page: a Flatpak, an AppImage, a `.deb` and an `.rpm` for Linux, an
`.exe` for Windows and a `.dmg` for macOS, with their checksums.

How it is made is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), how it looks and behaves in
[docs/DESIGN.md](docs/DESIGN.md).

## Building it

You need Rust (from [rustup](https://rustup.rs)), Qt 6.12 or newer with Qt WebEngine, and a C++ compiler. On
Fedora 45 or newer:

```bash
sudo dnf install qt6-qtbase-devel qt6-qtdeclarative-devel qt6-qtsvg qt6-qtwebengine-devel gcc-c++
git clone https://github.com/dogusp/my-mail.git
cd my-mail
cargo run --release -p my-mail
```

Signing in needs a running keyring (GNOME Keyring, KWallet, or KeePassXC with Secret Service on).
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) has the rest: the tests, the packages for every system, and what they need.

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).
