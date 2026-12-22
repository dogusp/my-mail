# Changelog

All notable changes to my-mail are written down here, in words for the people who use it.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and my-mail uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). Nothing has been released yet.

## [Unreleased]

The first steps: the window, signing in and the accounts. my-mail cannot show mail yet: it
already fetches the folders and the message lists and keeps them on this computer, and showing
them comes next.

### Added

- The my-mail window: its own title bar and window buttons, the same on every Linux desktop, on
  Wayland and on X11.
- Sign in to Microsoft 365 (work or school) and Outlook.com, Hotmail and Live accounts in your
  own browser: my-mail never sees your password. The sign-in is kept in your system's keyring
  (GNOME Keyring, KWallet, KeePassXC or any other Secret Service), never in a file.
- Every way a sign-in can go wrong has its own words and a way forward: cancelled, offline (it
  tries again by itself when the connection is back, where the system can tell), blocked by your
  organisation's rules, your organisation needs to approve my-mail first (with a message to copy
  for your IT team, or your organisation's own app registration), a locked or missing keyring,
  and more.
- Settings → Accounts: put your accounts in the order you like, sign in again, or remove one.
  Removing asks nothing and offers Undo; it deletes only what my-mail keeps on this computer.
- The folders and message lists of your accounts are fetched in the background and kept up to date
  on this computer (sender, subject, first words; the whole messages come later). my-mail only
  reads: it changes nothing in your mailbox.
- Light and dark, following the system's preference, its higher-contrast setting and its
  reduced-motion setting. `--theme light`, `--theme dark` or `--theme system` (or the
  `MY_MAIL_THEME` environment variable) choose one by hand.
- The Ubuntu Sans typeface is built in, so text looks the same on every system.
- Everything can be reached from the keyboard, with a visible focus ring.
- A status bar that shows what my-mail is doing.
- my-mail closes cleanly when the system asks it to (on log-out, or Ctrl+C in a terminal).
- `--help` and `--version` on the command line.
- A Flatpak package (`io.github.dogusp.MyMail`) that needs only the display, the GPU and the
  network; everything else goes through portals.

[Unreleased]: https://github.com/dogusp/my-mail/commits/main
