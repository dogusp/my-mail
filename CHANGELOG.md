# Changelog

All notable changes to my-mail are written down here, in words for the people who use it.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and my-mail uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). Nothing has been released yet.

## [Unreleased]

Phase 1: mail for Microsoft 365 and Outlook.com. It is built, and tested against stand-ins for Microsoft's
servers. Nothing has run against real Microsoft accounts yet, so it is not for daily use.

### Added

**Accounts**

- Sign in to Microsoft 365 (work or school) and Outlook.com, Hotmail and Live accounts in your own
  browser: my-mail never sees your password. The sign-in is kept in your system's keyring (GNOME Keyring,
  KWallet, KeePassXC or any other Secret Service), never in a file. Several accounts at once.
- Every way a sign-in can go wrong has its own words and a way forward, also when your organisation has to
  approve my-mail first: there is a message to copy for your IT team, and your organisation's own app
  registration can be used.
- Settings → Accounts: order your accounts, sign in again, or remove one. Removing has Undo, deletes only
  what my-mail keeps on this computer, and asks first when something would be lost.

**Reading**

- Folders with their unread counts, Favourites, and all Inboxes in one list. Conversations, Focused and
  Other, filters, sorting, and two densities.
- Mail stays on this computer, so it can be read without a connection. How long the texts and files are kept
  is a setting (3 months at first).
- The reading pane shows HTML mail cleaned, without scripts, and with pictures from the internet blocked
  until you allow them, once or for a sender. A link that names another place than it goes to, and a sender's
  name that does not match the address, are pointed out.
- Attachments are opened when you click them, or saved. Programs are never opened.
- Invitations are answered from the message, with whether you are free then. You can propose another time with
  a note, and the times others propose for your meetings are shown.
- Long conversations are folded, and a message can be opened in its own window.

**Actions**

- Archive, delete, move (also by dragging), flag with a date, categories, mark as read or unread, junk, and
  moving between Focused and Other, for one message or many. They show at once, wait while you are offline,
  and `Ctrl+Z` takes back the last 20.
- Snooze: a message leaves the Inbox and comes back at the time you choose, while my-mail runs or when it
  starts next.
- Deleting permanently, which asks first.
- Folders can be created, renamed, deleted, emptied and added to Favourites.
- The command palette (`Ctrl+K`) has every command by name. `?` lists the keyboard shortcuts.

**Writing**

- New mail, replies and forwards with formatting, links, pictures and attachments up to 150 MB.
- Drafts are saved while you write, on this computer and at Microsoft.
- Undo send (10 seconds at first), and an Outbox that works offline and never sends a message twice by itself.
- Signatures for each account.
- Spell checking with the dictionaries on your computer.
- Links to mail addresses from other programs open in my-mail (`mailto:`).
- Automatic replies, with a reminder while they are on.

**Every day**

- Search while you type, over the mail on this computer and, when you ask, on the server. Filters can be
  clicked or typed (`from:mara is:unread`).
- The agenda of today and the next 7 days (read only), and a card with the next meeting and its "Join"
  button.
- Notifications for new mail and for mail that could not be sent. What they show is a setting.
- Settings for appearance, mail, writing, automatic replies and notifications.
- Drafts that were open come back after a crash.

**The app**

- The same window on every Linux desktop, on Wayland and on X11, with its own title bar or the desktop's.
  The Ubuntu Sans typeface is built in.
- Light and dark, accent colours, text size, higher contrast and reduced motion, following the desktop
  unless you choose. `--theme light`, `--theme dark` or `--theme system` (or the `MY_MAIL_THEME`
  environment variable) choose for one run.
- The window's top has the search in the middle, a button that hides the reading pane (`Ctrl+Shift+B`), the
  main menu (`F10`) and round window buttons. Without the reading pane a message opens in the
  list's place, and `Esc` goes back.
- The window can be as narrow as 500 pixels. Below 740 it shows one part at a time: the list or a message, the pages
  of the settings or one of them.
- Neutral greys and eight accent colours, or your desktop's own. The chosen message stands out in the full
  accent colour.
- Everything can be reached from the keyboard, with a visible focus ring, and has a name for screen readers.
- "Check for a new version" under About asks GitHub when you press it, and only then. my-mail downloads and
  installs nothing by itself. A version that is three months old says so once a month.
- On Windows: the title bar of Windows 11 with its snap layouts, contrast themes, the number of unread mail on
  the icon, and "New mail" and "Search" in the icon's menu.
- On a Mac: the Mac's own window buttons, the menu bar, the Mac's keys, the number of unread mail in the Dock, and
  my-mail stays open when its last window is closed.
- No telemetry and no server of ours.
- `--help` and `--version` on the command line, and `--new-mail` and `--search` to start with one of them.
- A recipe for a Flatpak package (`io.github.dogusp.my-mail`) that needs only the display, the GPU and the network;
  everything else goes through portals.
- A user guide: `docs/GUIDE.md`.

[Unreleased]: https://github.com/dogusp/my-mail/commits/main
