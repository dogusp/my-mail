# my-mail

A native mail client for **Linux, Windows and macOS**, written in **Rust** with a **Qt Quick** interface. It is
the same program on every system and every Linux desktop, and it is free and open source for good.

> **Status: in development. There is no release and nothing to download yet.** my-mail is tested against stand-ins for the
> mail servers and has not run against real accounts, so do not use it for your daily mail. It is developed on Linux.
> For Windows and macOS it is built and tried on GitHub's machines only. What is left is in [docs/ROADMAP.md](docs/ROADMAP.md).

## What it does

All of this is written, built and tested together on Linux. None of it has run against real accounts.

- **Accounts:** Microsoft 365 and Outlook.com, Gmail and Google Workspace, Yahoo, iCloud, Fastmail, and any other server with IMAP and SMTP.
  Several at once. Not every account can do everything; the [user guide](docs/GUIDE.md#what-works-with-which-account) says which can do what.
- **Mail:** folders, conversations, writing with formatting and attachments, search, flags, categories and labels, snooze, signatures, an
  Outbox, automatic replies, and mail that stays readable offline.
- **Calendar:** day, week, month and agenda, events and meetings with people, series, reminders, and invitations answered from the message
  (Microsoft, Google, CalDAV).
- **Contacts:** one list for all accounts, with groups and favourites (Microsoft, Google, CardDAV).
- **Signed and encrypted mail:** OpenPGP and S/MIME.
- **Rules**, at the server where it has them, otherwise on this computer.
- **Import and export:** Outlook's `.pst`, `.mbox`, `.eml`, `.ics` and `.vcf`.
- **Undo** for what you do to your mail, sending included; permanent deletion cannot be taken back. A
  command palette has every command, and everything can be done with the keyboard.
- **Its own interface:** GNOME, KDE Plasma, Xfce or a bare Wayland compositor show the same window; Wayland first, X11 too.
- **Safe with what strangers send:** HTML is sanitised, scripts never run, and remote pictures load only when you ask.

What is left before the first release: a run against real accounts of every kind, the end of the security review, Windows and macOS on real
computers, and the owner's own trial. The [user guide](docs/GUIDE.md) describes that release.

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
`.exe` for Windows and a `.dmg` for macOS, with their checksums and GitHub's proof that they were built from this source.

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
