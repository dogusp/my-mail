# Roadmap

Each milestone ends with something that runs. A milestone is done when it works on Linux (Wayland
and X11), its tests are complete and pass in CI, its live tests passed against the test accounts,
and this file says so. Windows and macOS follow from the same code (phase 4, 2026-12-23).

## Phase 1: Microsoft 365 and Outlook.com

| # | Milestone | Done when |
| --- | --- | --- |
| M0 | **Skeleton** · done 2026-12-15 | Cargo workspace and `app/` build; a Qt Quick window opens from Rust through `cxx-qt` on Wayland and X11; CI runs fmt, clippy, the Rust tests and the QML tests on Linux |
| M1 | **Sign-in** · built 2026-12-15; waits for the live run | add and remove Microsoft accounts (work, school, personal); refresh token in the Secret Service; the admin-approval case explained with a ready message for the IT team; sign-in with the organisation's own app registration (client and tenant id); several accounts at once |
| M2 | **Folders and list** · built; waits for the live run | folder tree with unread counts and Favourites (All inboxes); message list from SQLite, kept current by delta sync, grouped by conversation; Focused and Other; filters (All, Unread, Flagged, To me, Has files); comfortable and compact density; 100 000 rows scroll smoothly; works offline with what is cached |
| M3 | **Reading** · built; waits for the live run | reading pane: sanitised HTML in a locked-down WebEngine view, plain text, attachments listed, saved and opened on request; remote pictures on request, per message or per sender; meeting invitations answered from the message (accept, maybe, decline, propose a new time) with "you are free then" |
| M4 | **Actions** · built; waits for the live run | read/unread, flag, categories, move, archive, delete (to Deleted Items), junk, snooze; applied locally at once, synced, undoable; multi-select; the command palette (`Ctrl+K`) reaches every action |
| M5 | **Writing** · built; waits for the review of sending and the live run | new mail, reply, reply all, forward; rich-text editor; attachments (upload sessions over 3 MB); server drafts; signatures; outbox that works offline; undo send (10 s) |
| D1 | **Daily driver** · built; waits for the live run | the owner leaves Outlook for it: desktop notifications for new mail, local search over cached mail (SQLite FTS5), the next-meeting card and today's agenda (read-only then; phase 2 has the full calendar), keyboard shortcuts for everything built so far |
| M6 | **Search** · built; waits for the live run | one search box over the local index and the server's search; filters (from, to, has attachment, date, unread, flagged) |
| M7 | **Daily use** · built; waits for the live run | `mailto:` handling, automatic replies (out of office), settings, light and dark, keyboard shortcuts for everything |
| R1 | **First release** · packages being prepared | only when the product is complete and the owner says so: the packages of phase 4 on GitHub's release page, user guide in `docs/GUIDE.md`, linked from the README |

### Where phase 1 stands (2026-12-23)

Only M0 is done. **Nothing has run against real Microsoft accounts**: everything that talks to Microsoft is
tested against fakes built from Microsoft's documentation. The live tests are written and wait for the test
mailboxes ("Things the owner has to do by hand", below).

| # | What the live run has to show | Live tests | What else is left |
| --- | --- | --- | --- |
| M1 | signing in with a work and a personal account, renewing the sign-in, the codes of an organisation that has to approve the app | `crates/auth/tests/live.rs` | |
| M2 | folder and message rounds, changes, removals, expired links | `crates/graph/tests/live.rs`, `crates/sync/tests/live.rs` | |
| M3 | texts, attachments, invitations between the two accounts, another time proposed with a Maybe and with a Decline | `crates/graph/tests/live_reading.rs` | for "propose a new time" also, in Outlook: how the mail with the proposal looks to its organiser; what Microsoft says to one with a personal account, for one meeting of a series and for whole days, where my-mail does not offer it |
| M4 | moving, flags, categories, folders, and permanent deletion, which must not be used on real mail before | `crates/graph/tests/live_write.rs` | |
| M5 | drafts, uploads, sending, answers | `crates/graph/tests/live_write.rs` | the review of sending has to end without findings before real mail is sent |
| D1 | the calendar of both kinds of account | `crates/graph/tests/live_reading.rs` | |
| M6 | the server's search | `crates/graph/tests/live_search.rs` | |
| M7 | automatic replies; whether a change of one part (off, the times, one text) leaves the others as they are, and whether the answer has all of them | `crates/graph/tests/live_write.rs` | |

For all of them: the whole app in one green CI run.

## Phase 2: every other account, calendar and contacts

**Written, not done (2026-12-25).** The code and its tests are there for points 1 to 5, apart from the two exceptions below. The parts
written last have not been built and tested together yet, and nothing has run against a real account of any provider. The live tests are
written for Microsoft and Google (`crates/graph`, `crates/google`, `crates/gmail`). For IMAP, CalDAV and CardDAV there are tests against real
server programs on this computer (Dovecot, Radicale, Cyrus, Nextcloud), started by scripts beside them; live tests against Yahoo, iCloud
and Fastmail are not written.
Not written: JMAP, and Fastmail's sign-in in the browser. Fastmail works over IMAP with an app password.

Decided by the owner on 2026-12-23: the other providers, the full calendar and contacts are built
together, right after phase 1, on one common base. Live tests come at the very end.

1. **The common base.** What is tied to Microsoft in the core is separated, and each provider says what
   it can do; the interface hides or replaces what it cannot. Microsoft keeps working as it does.
   Calendar and contacts are built on this base from the start.
2. **Screens**, drawn and approved before their code: choosing the kind of account, server settings, app
   password; the calendar (day, week, month, meetings, people and free times, recurrence, reminders);
   contacts.
3. **Mail**
   - **Gmail and Google Workspace.** Google treats full Gmail access as a *restricted scope*: a public
     app needs Google's verification and perhaps a yearly security assessment. Until that is settled,
     Gmail works over IMAP with an app password, or with a client id the user registers themselves.
   - **IMAP and SMTP** for Yahoo, iCloud, Fastmail and any server: OAuth 2.0 (`XOAUTH2`) where the
     provider allows it, app passwords otherwise; IDLE for push.
   - **JMAP** (Fastmail and others).
4. **Calendar and meetings:** Microsoft first, then Google, then CalDAV. Day, week and month; creating
   and editing meetings, recurrence, reminders, free/busy. Answering invitations and the read-only
   agenda come earlier, in M3 and D1.
5. **Contacts:** Microsoft, Google, CardDAV; they also suggest recipients while writing.

## Phase 3: encryption, rules, import and export

Part of the first release too (the owner, 2026-12-23), built beside phase 2 as places are free.

**Written, not done (2026-12-25).** All three are written with their screens and tests, but the parts written last have not been built and tested
together yet. Missing: finding encrypted mail by its text (`docs/DESIGN.md` §3.41), the independent security review, and a run against real
accounts.

- **S/MIME and OpenPGP:** reading, writing, signing and checking signatures, with proven libraries and no
  cryptography of our own; an independent security review of its own.
- **Rules** for incoming mail: move, flag, categorise. On the server where the provider has rules, otherwise on
  this computer while my-mail runs.
- **Import** of `.pst`, `.mbox`, `.eml`, `.ics` and `.vcf`; **export** to `.mbox`, `.eml`, `.ics` and `.vcf`.

## Phase 4: every system

Part of the first release (the owner, 2026-12-23). my-mail is finished on Linux first; new code is portable from now on.

- **Linux packages:** AppImage, `.deb` and `.rpm` beside the Flatpak.
- **Windows:** credential store, notifications, file dialogs, folders, the mail viewer's sandbox, `.exe`.
- **macOS:** the same parts, `.dmg` for Apple silicon and Intel.
- Built by CI for all three; each is called supported only after my-mail ran on it. No app stores, no paid signing:
  the guide shows how to allow the app once.

The first release comes once phases 1 to 4 are complete, the live tests have passed and the owner says so.

## Decisions still to make

Taken in the project by industry standards and ease of use, recorded in `docs/DESIGN.md`, without
waiting for the owner (CLAUDE.md, "How to work"), except where money or the owner's accounts are
involved.

- **Gmail verification** (Phase 2, see above).

Decided: the look (proposal D, approved by the owner on 2026-12-15, `docs/DESIGN.md`) and the
typeface (Ubuntu Sans and Ubuntu Sans Mono, bundled).

## Things the owner has to do by hand

- ~~Register the Entra app~~: done on 2026-12-15, client id `31fc2592-a617-428d-94d9-d556bbd1859e`
  (multi-tenant and personal accounts, "Mobile and desktop", redirect `http://localhost`; checked
  against Microsoft's sign-in for both account kinds). Later: apply for publisher verification
  (free, needs a Microsoft partner id).
- Create the test mailboxes the live tests need: a Microsoft 365 work mailbox and an Outlook.com
  personal one. Provider milestones (M1 on) cannot be marked done without them.
- Add one permission to the Entra app, for bringing old mail into an account at Microsoft: "Office 365 Exchange Online",
  delegated, `IMAP.AccessAsUser.All`. Users are asked for it only at their first import.
