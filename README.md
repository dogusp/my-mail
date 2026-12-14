# my-mail

A native, cross-platform mail client written in **Rust** with a **Qt Quick** interface. It opens the
same way on every Linux distribution and desktop, on Windows and on macOS, and it is free and open
source for good.

> **Status: planning.** There is no code yet. The plan is written down in
> [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/ROADMAP.md](docs/ROADMAP.md).

## What it will be

- **Microsoft 365 and Outlook.com first**, through Microsoft Graph: folders, a fast message list,
  a reading pane, writing in rich text, attachments, search, flags, categories, offline mail.
- **Then every other account:** Gmail and Google Workspace, Yahoo, iCloud, Fastmail and any IMAP/SMTP
  or JMAP server; calendar and contacts after mail.
- **The same product everywhere.** It draws its own interface and does not take the look of the
  desktop it runs on, so a screenshot from Fedora, Ubuntu, Windows and macOS shows the same window.
- **Safe with what strangers send.** Mail content is untrusted: HTML is sanitised, scripts never run,
  remote pictures load only when you ask.

## Principles

- **Free and open source, forever.** GPL-3.0-or-later. No paid tier, no paid features, no ads.
- **No server of ours.** The app talks to your mail provider directly. There is no account with us,
  no telemetry, no analytics, no crash reporting that leaves your computer unless you send it.
- **Your sign-in stays with your system.** Tokens live in the operating system's credential store
  (Secret Service on Linux, Credential Manager on Windows, Keychain on macOS), never in our files or logs.

## Technology

Rust (core: accounts, sync, storage, search) · Qt 6 Qt Quick (interface, drawn by our own controls) ·
`cxx-qt` (the bridge) · SQLite (local cache) · Tantivy (full-text search) · Qt WebEngine (showing
HTML mail, sandboxed). Packages: Flatpak on Linux, an installer on Windows, an app bundle on macOS.

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).
