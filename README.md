# my-mail

A native mail client **for Linux**, written in **Rust** with a **Qt Quick** interface. It opens the
same way on every distribution and every desktop, and it is free and open source for good. For
people who want their Microsoft 365 mail without Outlook.

> **Status: early development, not released.** my-mail opens and signs in to Microsoft 365 and
> Outlook.com accounts; it cannot read mail yet. The plan is in
> [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) and [docs/ROADMAP.md](docs/ROADMAP.md).

## What it will be

- **Microsoft 365 and Outlook.com first**, through Microsoft Graph: folders, a fast message list,
  a reading pane, writing in rich text, attachments, search, flags, categories, offline mail.
- **Then every other account:** Gmail and Google Workspace, Yahoo, iCloud, Fastmail and any IMAP/SMTP
  or JMAP server; calendar and contacts after mail.
- **Linux only, done properly.** No Windows or macOS version, ever: every hour goes into Linux.
  It draws its own interface, so GNOME, KDE Plasma, Xfce or a bare Wayland compositor show the
  same window; Wayland first, X11 too.
- **Safe with what strangers send.** Mail content is untrusted: HTML is sanitised, scripts never run,
  remote pictures load only when you ask.

## Principles

- **Free and open source, forever.** GPL-3.0-or-later. No paid tier, no paid features, no ads.
- **No server of ours.** The app talks to your mail provider directly. There is no account with us,
  no telemetry, no analytics, no crash reporting that leaves your computer unless you send it.
- **Your sign-in stays with your system.** Tokens live in the operating system's credential store
  (Secret Service), never in our files or logs.

## Technology

Rust (core: accounts, sync, storage, search) · Qt 6 Qt Quick (interface, drawn by our own controls) ·
`cxx-qt` (the bridge) · SQLite (local cache and FTS5 full-text search) · Qt WebEngine (showing
HTML mail, sandboxed). Package: a Flatpak, on Flathub.

## Licence

GPL-3.0-or-later. See [LICENSE](LICENSE).
