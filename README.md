# my-mail

A native mail client **for Linux**, written in **Rust** with a **Qt Quick** interface. It opens the
same way on every distribution and every desktop, and it is free and open source for good. For
people who want their Microsoft 365 mail without Outlook.

> **Status: in development, not released.** Nearly everything planned for the first version is built. It is
> tested against stand-ins for Microsoft's servers, and has not run against real Microsoft accounts yet. Do not use
> it for your daily mail. What is left is in [docs/ROADMAP.md](docs/ROADMAP.md).

## What it does

- **Microsoft 365 and Outlook.com**, through Microsoft Graph: folders, conversations, Focused and Other,
  reading, writing with formatting and attachments, search, flags, categories, snooze, automatic replies,
  several accounts, and mail that stays readable offline.
- **A day at a glance:** today's agenda and the next 7 days (read only), the next meeting, notifications.
- **Undo** for what you do to your mail, sending included; only permanent deletion cannot be taken back. A
  command palette has every command.
- **Linux first, done properly.** Windows and macOS versions are planned from the same code; neither exists yet. It draws
  its own interface, so GNOME, KDE Plasma, Xfce or a bare Wayland compositor show the same window;
  Wayland first, X11 too.
- **Safe with what strangers send.** Mail content is untrusted: HTML is sanitised, scripts never run,
  remote pictures load only when you ask.

The [user guide](docs/GUIDE.md) explains all of it. **Later:** the full calendar and contacts, then Gmail, IMAP
and JMAP accounts.

## Principles

- **Free and open source, forever.** GPL-3.0-or-later. No paid tier, no paid features, no ads.
- **No server of ours.** The app talks to your mail provider directly. There is no account with us,
  no telemetry, no analytics, no crash reporting that leaves your computer unless you send it.
- **Your sign-in stays with your system.** Tokens live in the operating system's credential store
  (Secret Service), never in our files or logs.

## Technology

Rust (core: accounts, sync, storage, search) · Qt 6 Qt Quick (interface, drawn by our own controls) ·
`cxx-qt` (the bridge) · SQLite (local cache and FTS5 full-text search) · Qt WebEngine (showing
HTML mail, sandboxed). The packages will be on the project's GitHub release page.

How it is made is in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), how it looks and behaves in
[docs/DESIGN.md](docs/DESIGN.md).

## Building it

You need Rust (from [rustup](https://rustup.rs)), Qt 6.12 or newer with Qt WebEngine, and a C++ compiler. On
Fedora:

```bash
sudo dnf install qt6-qtbase-devel qt6-qtdeclarative-devel qt6-qtsvg qt6-qtwebengine-devel gcc-c++
git clone https://github.com/dogusp/my-mail.git
cd my-mail
cargo run --release -p my-mail
```

Signing in needs a running keyring (GNOME Keyring, KWallet, or KeePassXC with Secret Service on).
[docs/DEVELOPMENT.md](docs/DEVELOPMENT.md) has the rest: the tests, the Flatpak, and what they need.

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).
