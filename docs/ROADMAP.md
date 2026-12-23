# Roadmap

Each milestone ends with something that runs. A milestone is done when it works on Linux (Wayland
and X11), its tests are complete and pass in CI, its live tests passed against the test accounts,
and this file says so. Linux is the only platform (2026-12-15).

## Phase 1: Microsoft 365 and Outlook.com

| # | Milestone | Done when |
| --- | --- | --- |
| M0 | **Skeleton** · done 2026-12-15 | Cargo workspace and `app/` build; a Qt Quick window opens from Rust through `cxx-qt` on Wayland and X11; CI runs fmt, clippy, the Rust tests and the QML tests on Linux |
| M1 | **Sign-in** · built 2026-12-15; waits for the live run | add and remove Microsoft accounts (work, school, personal); refresh token in the Secret Service; the admin-approval case explained with a ready message for the IT team; sign-in with the organisation's own app registration (client and tenant id); several accounts at once |
| M2 | **Folders and list** · built; waits for the live run | folder tree with unread counts and Favourites (All inboxes); message list from SQLite, kept current by delta sync, grouped by conversation; Focused and Other; filters (All, Unread, Flagged, To me, Has files); comfortable and compact density; 100 000 rows scroll smoothly; works offline with what is cached |
| M3 | **Reading** · built except "propose a new time"; long conversations being finished; waits for the live run | reading pane: sanitised HTML in a locked-down WebEngine view, plain text, attachments listed, saved and opened on request; remote pictures on request, per message or per sender; meeting invitations answered from the message (accept, maybe, decline, propose a new time) with "you are free then" |
| M4 | **Actions** · built, menus being finished; waits for the live run | read/unread, flag, categories, move, archive, delete (to Deleted Items), junk, snooze; applied locally at once, synced, undoable; multi-select; the command palette (`Ctrl+K`) reaches every action |
| M5 | **Writing** · being finished; waits for the review of sending and the live run | new mail, reply, reply all, forward; rich-text editor; attachments (upload sessions over 3 MB); server drafts; signatures; outbox that works offline; undo send (10 s) |
| D1 | **Daily driver** · built; waits for the live run | the owner leaves Outlook for it: desktop notifications for new mail, local search over cached mail (SQLite FTS5), the next-meeting card and today's agenda (read-only), keyboard shortcuts for everything built so far |
| M6 | **Search** · built; waits for the live run | one search box over the local index and the server's search; filters (from, to, has attachment, date, unread, flagged) |
| M7 | **Daily use** · built, last details being finished; waits for the live run | `mailto:` handling, automatic replies (out of office), settings, light and dark, keyboard shortcuts for everything |
| R1 | **First release** · Flatpak being prepared | only when the product is complete and the owner says so: Flatpak on Flathub, user guide in `docs/GUIDE.md`, linked from the README |

### Where phase 1 stands (2026-12-23)

Only M0 is done. **Nothing has run against real Microsoft accounts**: everything that talks to Microsoft is
tested against fakes built from Microsoft's documentation. The live tests are written and wait for the test
mailboxes ("Things the owner has to do by hand", below).

| # | What the live run has to show | Live tests | What else is left |
| --- | --- | --- | --- |
| M1 | signing in with a work and a personal account, renewing the sign-in, the codes of an organisation that has to approve the app | `crates/auth/tests/live.rs` | |
| M2 | folder and message rounds, changes, removals, expired links | `crates/graph/tests/live.rs`, `crates/sync/tests/live.rs` | |
| M3 | texts, attachments, invitations between the two accounts | `crates/graph/tests/live_reading.rs` | "propose a new time": the core has it, but it is not drawn, and no button leads to it |
| M4 | moving, flags, categories, folders, and permanent deletion, which must not be used on real mail before | `crates/graph/tests/live_write.rs` | |
| M5 | drafts, uploads, sending, answers | `crates/graph/tests/live_write.rs` | the review of sending has to end without findings before real mail is sent |
| D1 | the calendar of both kinds of account | `crates/graph/tests/live_reading.rs` | |
| M6 | the server's search | `crates/graph/tests/live_search.rs` | |
| M7 | automatic replies | `crates/graph/tests/live_write.rs` | |

For all of them: the whole app in one green CI run.

## Phase 2: calendar and contacts (Microsoft)

The full calendar (day, week, month; creating and editing meetings, recurrence, reminders,
free/busy) and contacts. Answering invitations and the read-only agenda come earlier, in M3 and D1.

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

- **Gmail verification** (Phase 3, see above).
- **"Propose a new time"** (M3): draw it, or move it to phase 2 with the full calendar.

Decided: the look (proposal D, approved by the owner on 2026-12-15, `docs/DESIGN.md`) and the
typeface (Ubuntu Sans and Ubuntu Sans Mono, bundled).

## Things the owner has to do by hand

- ~~Register the Entra app~~: done on 2026-12-15, client id `31fc2592-a617-428d-94d9-d556bbd1859e`
  (multi-tenant and personal accounts, "Mobile and desktop", redirect `http://localhost`; checked
  against Microsoft's sign-in for both account kinds). Later: apply for publisher verification
  (free, needs a Microsoft partner id).
- Create the test mailboxes the live tests need: a Microsoft 365 work mailbox and an Outlook.com
  personal one. Provider milestones (M1 on) cannot be marked done without them.
