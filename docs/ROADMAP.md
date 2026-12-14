# Roadmap

Each milestone ends with something that runs. A milestone is done when it works on Linux and
Windows (macOS as soon as CI covers it), its tests pass in CI, and this file says so.

## Phase 1: Microsoft 365 and Outlook.com

| # | Milestone | Done when |
| --- | --- | --- |
| M0 | **Skeleton** | Cargo workspace and `app/` build; a Qt Quick window opens from Rust through `cxx-qt` on Linux, Windows and macOS; CI runs fmt, clippy and tests on all three |
| M1 | **Sign-in** | add and remove Microsoft accounts (work, school, personal); refresh token in the OS credential store; the admin-approval case explained; several accounts at once |
| M2 | **Folders and list** | folder tree with unread counts; message list from SQLite, kept current by delta sync; 100 000 rows scroll smoothly; works offline with what is cached |
| M3 | **Reading** | reading pane: sanitised HTML in a locked-down WebEngine view, plain text, attachments listed, saved and opened on request; remote pictures on request, per message or per sender |
| M4 | **Actions** | read/unread, flag, categories, move, archive, delete (to Deleted Items), junk; applied locally at once, synced, undoable; multi-select |
| M5 | **Writing** | new mail, reply, reply all, forward; rich-text editor; attachments (upload sessions over 3 MB); server drafts; signatures; outbox that works offline |
| M6 | **Search** | one search box over the local index and the server's search; filters (from, to, has attachment, date, unread, flagged) |
| M7 | **Daily use** | desktop notifications for new mail, `mailto:` handling, automatic replies (out of office), settings, light and dark, keyboard shortcuts for everything |
| R1 | **Release 0.1** | Flatpak on Flathub, Windows installer, macOS bundle; user guide in the README |

## Phase 2: calendar and contacts (Microsoft)

Calendar (day, week, month; meetings, invitations, recurrence, reminders, free/busy), contacts,
answering invitations from the message itself.

## Phase 3: every other account

- **Gmail and Google Workspace** through the Gmail API. Google treats full Gmail access as a
  *restricted scope*: a public app needs Google's verification and a yearly security assessment.
  Until that is settled, Gmail works over IMAP with an app password, or with a client id the user
  registers themselves.
- **IMAP and SMTP** for Yahoo, iCloud, Fastmail and any server: OAuth 2.0 (`XOAUTH2`) where the
  provider allows it, app passwords otherwise; IDLE for push.
- **JMAP** (Fastmail and others).
- Calendar and contacts over CalDAV and CardDAV.

## Phase 4

S/MIME and OpenPGP (signing, encryption), rules, `.pst` import, `.eml`/`.mbox` import and export.

## Decisions still to make

Taken in the project by industry standards and ease of use, recorded in `docs/DESIGN.md`, without
waiting for the owner (CLAUDE.md, "How to work"), except where money or the owner's accounts are
involved.

- **The look** (before M2's first screen). Three directions for the main screen were drawn (three
  panes; a dense keyboard-first "commander"; conversations with the day's agenda beside them).
- **The typeface** to bundle.
- **macOS signing.** Apple's developer account costs money every year; without it the app runs
  after the user allows it once. The project itself stays free either way.
- **Gmail verification** (Phase 3, see above).

## Things the owner has to do by hand

- Register the Entra app (ARCHITECTURE §5) and put its client id in the source; later apply for
  publisher verification (free, needs a Microsoft partner id).
- Create a Microsoft 365 test mailbox for the integration tests.
