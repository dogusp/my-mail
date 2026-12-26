# Changelog

All notable changes to my-mail are written down here, in words for the people who use it.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and my-mail uses
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). Nothing has been released yet.

## [Unreleased]

The first release: mail, calendar and contacts for Microsoft 365, Outlook.com, Gmail and Google Workspace, Yahoo,
iCloud, Fastmail and any other mail server, on Linux, Windows and macOS. It is written and tested on Linux. So far
only mail has been tried much with real accounts, at Microsoft 365 and Gmail, so it is not for daily use.

### Added

**Accounts**

- Sign in to Microsoft 365 (work or school) and Outlook.com, Hotmail and Live accounts in your own
  browser: my-mail never sees your password. The sign-in is kept in your system's keyring (GNOME Keyring,
  KWallet, KeePassXC or any other Secret Service; Credential Manager on Windows, the keychain on macOS), never in a
  file. Several accounts at once.
- Gmail and Google Workspace, in two ways: with an app password, for mail only, or with your own Google client, which adds
  the calendar, contacts and automatic replies. my-mail takes you through the steps, and you can change from the first to the
  second later.
- Yahoo, AOL, iCloud, GMX and Web.de with the steps for each, Fastmail, and any other server for mail (IMAP and SMTP),
  calendars (CalDAV) and contacts (CardDAV). my-mail looks for the settings at your address's own domain, and never connects
  without encryption.
- A page for each account: what works with it, its servers, its folders, its calendar and contacts, and a new password.
- Every way a sign-in can go wrong has its own words and a way forward, also when your organisation has to
  approve my-mail first: there is a message to copy for your IT team, and your organisation's own app
  registration can be used.
- Settings → Accounts: order your accounts, sign in again, or remove one. Removing has Undo, deletes only
  what my-mail keeps on this computer, and asks first when something would be lost, also events you began to write.

**Reading**

- Folders with their unread counts, Favourites, and all Inboxes in one list. Conversations, Focused and
  Other (Microsoft), Gmail's labels, filters, sorting, and two densities.
- Mail stays on this computer, so it can be read without a connection. How long the texts and files are kept
  is a setting (3 months at first).
- The reading pane shows HTML mail cleaned, without scripts, and with pictures from the internet blocked
  until you allow them, once or for a sender. A link that names another place than it goes to, and a sender's
  name that does not match the address, are pointed out.
- Attachments are opened when you click them, or saved. Programs are never opened.
- Invitations are answered from the message with every kind of account, with whether you are free then. You can propose
  another time with a note, there or by dragging the meeting in the calendar, and the times others propose for your meetings are shown. Where nobody can say who really
  sent an invitation, my-mail says so and changes your calendar only when you press a button.
- Long conversations are folded, and a message can be opened in its own window.

**Actions**

- Archive, delete, move (also by dragging), flag with a date (Microsoft), categories or labels, mark as read or unread, junk, and
  moving between Focused and Other, for one message or many. They show at once, wait while you are offline,
  and `Ctrl+Z` takes back the last 20. The status bar says when a server hasn't taken a change for more than a day.
- Snooze: a message leaves the Inbox and comes back at the time you choose, while my-mail runs or when it
  starts next.
- Deleting permanently, which asks first.
- Folders can be created, renamed, deleted, emptied and added to Favourites.
- The command palette (`Ctrl+K`) has every command by name. `?` lists the keyboard shortcuts.

**Writing**

- New mail, replies and forwards with formatting, links, pictures and attachments up to 150 MB.
  When a message you attach as a file names people in Bcc, my-mail asks before it goes.
- Drafts are saved while you write, on this computer and on the server. my-mail says when a draft was changed, sent or deleted on another device.
- While you type a name, my-mail suggests your contacts and groups, then people from your mail, and searches your company's directory when you
  ask for it. A group is one name in the field, and somebody in it can be left out.
- Undo send (10 seconds at first), and an Outbox that works offline and never sends a message twice by itself.
- Signatures for each account.
- Spell checking with the dictionaries on your computer.
- Links to mail addresses from other programs open in my-mail (`mailto:`).
- Automatic replies (Microsoft, and Gmail with your own Google client), with a reminder while they are on.

**Calendar**

- One calendar for all your accounts, by day, work week, week, month or as an agenda, with a small month to go to any day and a second time
  zone if you want one. The calendars can be shown, hidden, coloured, renamed, added and deleted. Deleting one says first what goes with it.
- Make an event by typing in the calendar ("Lunch with Sam fri 12:30-13:15") or in a form with people, place, repetition, reminder and the
  rest. Change it by dragging, with the keyboard or in the form. `Ctrl+Z` takes it back.
- Meetings: see when the others are free, with three times that suit, where your account can ask. Invitations, changes and cancellations wait 10
  seconds, so that you can take them back, and my-mail says how many people are told. Where a server doesn't write to people, my-mail does.
- For an event that repeats: change this one, this one and all later ones, or the whole series. What would be lost is listed first.
- Move an event to another calendar, also of another account.
- Files can be attached to events in your own calendars at Microsoft.
- Open a colleague's calendar at a work or school account of Microsoft, by name or address. The permission for it is asked for only then. Where they
  share only when they are busy, my-mail says so and helps to ask for more.
- Search for events a year back and ahead. What is coming up stands first.
- A card with the next meeting and its "Join" button, and reminders at the time each event asks for: on the card and as a notification, with
  "Join", "Snooze" and "Done". When many come at once, the first three have a notification each and the others share one. What came while my-mail was closed is
  in one list at the next start.
- Settings → Calendar: the day your week starts on, working days and hours, week numbers, where new events go and when they remind you.

**Contacts**

- The people of all your accounts in one list. Somebody who is in two accounts stands there once. Add, change and delete them, also without a
  connection.
- Favourites, groups you can write to all at once, and a search for the same person twice.
- A click on a sender's name shows a small card, from which a new person can be added. Nobody is saved without being asked.
- Your company's directory (Microsoft and Google work accounts), asked only when you search in it.

**Signed and encrypted mail**

- Write and read encrypted and signed mail, with keys (OpenPGP) and with certificates (S/MIME). One switch, "Encrypt", does it; drafts are encrypted
  too.
- my-mail makes a key for you and asks you to save a backup right away; without one it reminds you every month. Or bring in a key or
  certificate you have.
- The marks under the sender say who can read a message, who signed it and whether you have compared their key. A key that changes is pointed out, and my-mail
  asks before it encrypts to a new one in place of one you had compared.
- The keys of others in one place, to compare, add from a file or remove. Your company's certificate can be trusted there too, and from
  the details of a signature it vouches for.
- Settings → Encryption can sign every message you write, and leave out the offer to encrypt.
- When a key is missing, nothing is sent. my-mail looks for one at the other side's mail server and at keys.openpgp.org only when you press the
  button.
- Encrypted mail can be found by its text when you switch that on. The text of what you open is then kept readable on this computer.
- What it can't do: mails about meetings can't be encrypted, your own mail server can see blind copies, and smart cards and security keys don't work.

**Rules**

- Rules sort new mail: move, copy, flag, give a category or label, mark as read or important, delete. The quickest way is "Always do this with such
  mail…" in a message's menu.
- At Microsoft and Google they run at the server, also while your computer is off. For other accounts, and for what Google can't do, they run on this
  computer while my-mail is running. Each rule says where it runs.
- my-mail makes no forwarding rules, and shows those that were made elsewhere.

**Import and export**

- Settings → Import and export brings in mail from Outlook (`.pst`, also with a password), Thunderbird and others (`.mbox`), Google Takeout, Apple Mail and single messages
  (`.eml`), calendars (`.ics`) and contacts (`.vcf`) into the account you choose. You see what is in the file first and leave out what you don't want.
  Nobody gets an invitation.
- It runs behind everything else, can be paused, waits while you are offline, and goes on after a restart. At the end everything that is missing is
  named, one by one. For 30 days you can take out again what came in, where the server allows it.
- Save an account's mail as files, one `.mbox` for each folder or one `.eml` for each message, all of it or some folders and days, and its calendars
  (`.ics`) and contacts (`.vcf`), with a list of what couldn't be saved and what such a file cannot hold.
- Open a message that is a file (`.eml`) in a window of its own, answer or forward it, or copy it to a folder. Drop `.eml` and `.mbox` files on a
  folder, and drag messages from the list into your file manager.

**Every day**

- Search while you type, over the mail on this computer and, when you ask, on the server. Filters can be
  clicked or typed (`from:mara is:unread`).
- Notifications for new mail and for mail that could not be sent. What they show is a setting.
- Settings for appearance, mail, calendar, writing, encryption, rules, automatic replies and notifications.
- Drafts that were open come back after a crash.

**The app**

- The same window on every system and every Linux desktop, on Wayland and on X11, with its own title bar or the desktop's.
  The Ubuntu Sans typeface is built in.
- Light and dark, accent colours, text size, higher contrast and reduced motion, following the desktop
  unless you choose. `--theme light`, `--theme dark` or `--theme system` (or the `MY_MAIL_THEME`
  environment variable) choose for one run.
- The window's top has the search in the middle, a button that hides the reading pane (`Ctrl+Shift+B`), the
  main menu (`F10`) and round window buttons. Without the reading pane a message opens in the
  list's place, and `Esc` goes back.
- The window can be as narrow as 500 pixels. Below 740 it shows one part at a time, in mail, calendar, contacts and
  settings.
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
- Packages for Linux (`.deb`, `.rpm`, AppImage and Flatpak), Windows (`.exe`) and macOS (`.dmg`). The Flatpak sees none of
  your files but those you choose. Each file comes with a proof from GitHub that it was built from my-mail's public source.
- A user guide: `docs/GUIDE.md`.

[Unreleased]: https://github.com/dogusp/my-mail/commits/main
