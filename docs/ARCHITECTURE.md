# Architecture

This is the plan the code will follow. When the code and this file disagree, one of them is wrong:
fix it in the same change.

## 1. Goals that shape every decision

1. **Linux only, the same on every desktop.** Any distribution, any desktop, Wayland first and X11
   too. Windows and macOS are not targets (the owner's decision, 2026-12-15). The app draws its own
   controls; nothing depends on KDE, GNOME or any desktop's style.
2. **Native and fast.** No Electron, no web view for the interface. A list of 100 000 messages
   scrolls at the display's refresh rate.
3. **Safe with untrusted input.** Every message is written by a stranger. Parsing happens in Rust,
   HTML is sanitised and shown with scripts off, remote content is blocked by default.
4. **Free, open, private.** GPL-3.0-or-later, no server of ours, no telemetry.

## 2. Languages and the one boundary

| Layer | Language | Owns |
| --- | --- | --- |
| Core | **Rust** (edition 2024, stable toolchain) | accounts, sign-in, provider clients, sync, storage, search, every rule and every piece of state |
| Bridge | **Rust with `cxx-qt`** | Qt objects and list models that expose the core to QML, nothing else |
| Interface | **QML** (Qt Quick) | drawing and input only |
| Shims | **C++**, only where Qt has no QML or Rust API | e.g. Qt WebEngine's request interceptor |

**The boundary rule:** QML never decides anything. It shows what the core gives it and reports what
the user did ("delete pressed on these ids"). The core never knows about pixels. A feature that
needs logic in QML is designed wrong.

## 3. Repository layout (planned)

```
Cargo.toml                 workspace
crates/
  mail-model/              plain types: Account, Folder, Message, Address, Flag, Category… (no I/O)
  auth/                    OAuth 2.0 (authorisation code + PKCE, loopback redirect), token refresh,
                           the OS credential store
  graph/                   Microsoft Graph client: mail folders, messages, delta, send, attachments,
                           upload sessions, $batch, throttling
  store/                   SQLite cache (schema, migrations), message bodies on disk, Tantivy index
  sync/                    the sync engine: per-folder delta, outbox, retries, offline queue
  sanitize/                HTML sanitising and the remote-content policy
  core/                    the facade the bridge talks to: commands in, events out
app/
  src/                     main.rs, cxx-qt bridge objects and models
  qml/                     the interface: Main.qml, views, our own controls (qml/Controls/)
  shims/                   the few C++ files (see §2)
  resources/               icons, bundled fonts, translations
packaging/
  flatpak/                 io.github.dogusp.MyMail manifest, desktop file, AppStream metadata
docs/
```

`crates/` builds and tests without Qt. That keeps most tests fast and lets CI test the core
without a display.

## 4. Threads and data flow

- **Qt's main thread** runs the interface.
- **A Tokio runtime** on its own threads runs all I/O: network, disk, the index.
- The interface sends **commands** to the core over a channel (`SelectFolder`, `MarkRead(ids)`,
  `Send(draft)`…). The core answers with **events** (`FolderChanged`, `MessagesInserted`,
  `SyncError`…), delivered to the Qt thread with `cxx-qt`'s `qt_thread().queue`.
- Models are **windowed**: the message list model holds the rows the view needs plus a margin and asks
  the store for more as the user scrolls. It never loads a whole folder.
- Every user action is applied **locally first** (the row changes at once) and queued for the
  server; a failure rolls it back and says why.

## 5. Microsoft 365 and Outlook.com (phase 1)

**Sign-in**
- Microsoft identity platform v2, authority `common` (work, school and personal accounts).
- Authorisation code flow with **PKCE**, as a **public client**: no client secret exists or is
  ever needed. The system browser opens Microsoft's page; the answer comes back to a loopback
  redirect (`http://localhost:<random port>`), which Entra allows for native apps.
- Scopes: `offline_access`, `User.Read`, `Mail.ReadWrite`, `Mail.Send`, `MailboxSettings.ReadWrite`.
  Calendar and contacts add `Calendars.ReadWrite` and `Contacts.ReadWrite` later.
- The refresh token goes to the Secret Service (the freedesktop secrets API; inside Flatpak through
  the secret portal); access tokens live in memory.
- Some organisations let only an administrator approve a new app. The app recognises that answer,
  explains it in plain words and gives the user a short message to send to their administrator.

**The app registration.** One multi-tenant Entra app registration ("accounts in any organisational
directory and personal Microsoft accounts"), platform "Mobile and desktop", redirect `http://localhost`.
Its client id is public and lives in the source. Microsoft's **publisher verification** (free) removes
the "unverified" label on the consent page.

**Sync**
- Folders: `GET /me/mailFolders/delta`.
- Messages, per folder: `GET /me/mailFolders/{id}/messages/delta` with a `$select` of the list
  fields; bodies fetched on demand (and prefetched for recent mail), the raw MIME from
  `/messages/{id}/$value` when needed (saving as `.eml`, signatures later).
- Changes made here go out as Graph calls (`PATCH` for read/flag/categories, `POST …/move`,
  `DELETE` only for already-deleted items) and are grouped with `$batch` (at most 20 per batch).
- **Throttling** is normal, not an error: `429` and `503` carry `Retry-After`, which the client obeys.
  Outlook also limits concurrent requests per mailbox, so the client keeps a small per-mailbox
  concurrency limit (4).
- No push: Graph change notifications need a public HTTPS endpoint, which a desktop app does not have.
  The client polls delta, often for the open folder and the Inbox, rarely for the rest.

**Sending**
- Drafts are real server drafts (`POST /me/messages`, then `PATCH`), so they appear in Outlook on the
  web and on the phone; `POST /me/messages/{id}/send` sends.
- Attachments over 3 MB use an upload session (`…/attachments/createUploadSession`).
- An **outbox**: sending works offline and goes out when the connection is back.

## 6. Storage

- Per-user folders by the XDG Base Directory spec (`$XDG_DATA_HOME/my-mail`, cache in
  `$XDG_CACHE_HOME/my-mail`, settings in `$XDG_CONFIG_HOME/my-mail`), which the Flatpak sandbox
  maps into the app's own folders.
- **SQLite** (`rusqlite`, bundled SQLite): accounts (without secrets), folders, message headers,
  flags, the sync state (delta links), the outbox. Schema changes are numbered migrations.
- **Bodies and attachments** as files next to it, by content hash.
- **Search:** a local **Tantivy** index over subject, people, body text and attachment names; for
  mail not cached locally the server's `$search` (KQL) fills in. One search box, both sources.
- A per-account "keep mail offline for N months" setting bounds disk use.

## 7. Showing mail safely

- Plain text is shown as text.
- HTML is **sanitised in Rust** (`ammonia`, with our allow-list) before the interface sees it.
- It is rendered by **Qt WebEngine** in a dedicated profile: JavaScript off, plugins off, no local
  file access, a strict Content-Security-Policy, and a request interceptor (the C++ shim) that blocks
  every network request unless the user allowed remote content for this message or sender.
- Links show their real target before opening and open in the system browser.
- Attachments are never opened automatically.

## 8. Writing mail

- The editor is a Qt Quick `TextArea` in rich-text mode, backed by `QTextDocument`: bold, italic,
  underline, lists, links, quotes, colours, pasted HTML reduced to what the editor supports.
- It is sent as HTML with a plain-text alternative.
- Replies and forwards quote the original; signatures per account.

## 9. The interface

- Qt Quick Controls with the **Basic** style only as a foundation; every visible control is ours
  (`qml/Controls/`), so nothing changes with the platform.
- One `Theme` singleton holds the design tokens (colours, spacing, radii, type sizes, motion), in a
  light and a dark set; it follows the system's light/dark preference
  (`Qt.styleHints.colorScheme`) unless the user picks one.
- Fonts are bundled, so text looks and measures the same everywhere.
- Keyboard first: every action has a shortcut, the list works without a mouse.
- Accessibility: every control has an accessible name and role; contrast checked in both themes.
- Translations with Qt's `.ts` files.

## 10. Packaging

One package: a **Flatpak** (`io.github.dogusp.MyMail`), published on Flathub. The KDE runtime
only supplies Qt; nothing of KDE's look is used. Distribution packages (Fedora, Arch…) are welcome
from their packagers; the build needs nothing beyond `cargo` and Qt.

## 11. Quality

- `cargo fmt`, `cargo clippy -D warnings`, `cargo test` and the QML tests (headless) in CI, Linux.
- Graph responses are recorded as fixtures and replayed with `wiremock`, so CI needs no account.
- Live tests run against real test mailboxes for every provider operation, locally before every
  change that touches a provider (never in public CI); a provider feature is done only when its live
  test passed (the `testing` skill).
- Parsers and the sanitiser get fuzz targets (`cargo fuzz`).
- Logs (`tracing`) never contain tokens, message bodies or addresses beyond what a bug report needs.
