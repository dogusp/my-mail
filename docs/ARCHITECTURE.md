# Architecture

This is the plan the code will follow. When the code and this file disagree, one of them is wrong:
fix it in the same change.

## 1. Goals that shape every decision

1. **Linux only, the same on every desktop.** Any distribution, any desktop, Wayland first and X11
   too. Windows and macOS are not targets (the owner's decision, 2026-12-15). The app draws its own
   controls; nothing depends on KDE, GNOME or any desktop's style.
2. **Native and fast.** No Electron, no web view for the interface. Measured targets, checked in
   tests and before every milestone is marked done:
   - a cold start shows the cached Inbox in under **1 second**;
   - a list of **100 000** messages scrolls at the display's refresh rate;
   - idle memory stays under **150 MB** while no HTML message is open. Qt WebEngine (Chromium) is
     loaded only when the first HTML message is shown, and only one instance exists.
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
                           upload sessions, $batch, throttling (built: folders, well-known folders and
                           message lists by delta, throttling, typed errors; the rest comes with M3–M5)
  store/                   SQLite cache (schema, migrations), message bodies on disk, FTS5 index
                           (built: accounts, folders, message lists, sync state; the rest comes with
                           M3 and M7)
  sync/                    the sync engine: per-folder delta, outbox, retries, offline queue (built:
                           folders and message lists, reading only; the outbox and the queue of
                           changes come with M4 and M5)
  sanitize/                HTML sanitising and the remote-content policy (built, §7.1)
  compose/                 writing mail: drafts, recipients, bodies, quotes, signatures and the rules
                           of the outbox; no I/O (built, §8.1)
  search/                  the search box's language, the full-text index, the server's query in KQL
                           (built, §6.1; the store uses it from D1 on)
  core/                    the facade the bridge talks to: commands in, events out
app/
  src/                     main.rs, cxx-qt bridge objects and models
  qml/                     the interface: Main.qml, views, our own controls (qml/Controls/)
  shims/                   the few C++ files (see §2)
  resources/               icons, bundled fonts
packaging/
  flatpak/                 io.github.dogusp.MyMail manifest, desktop file, AppStream metadata
docs/
```

`crates/` builds and tests without Qt. That keeps most tests fast and lets CI test the core
without a display.

## 4. Threads and data flow

- **Qt's main thread** runs the interface.
- **A Tokio runtime** on its own threads runs all I/O: network, disk, the index.
- The interface sends **commands** to the core over a channel (`OpenList`, `MarkRead(ids)`,
  `Send(draft)`…). The core answers with **events** (`Folders`, `ListChanged`, `Sync`…), delivered
  to the Qt thread with `cxx-qt`'s `qt_thread().queue`.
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
- Scopes: `openid`, `profile` (the ID token's `oid`, `tid`, `preferred_username` and `name` need
  them), `offline_access`, `User.Read`, `Mail.ReadWrite`, `Mail.Send`, `MailboxSettings.ReadWrite`,
  `Calendars.ReadWrite` (answering invitations and the agenda, phase 1). Contacts add
  `Contacts.ReadWrite` in phase 2.
- The refresh token goes to the Secret Service (the freedesktop secrets API; inside Flatpak through
  the secret portal); access tokens live in memory.
- Some organisations let only an administrator approve a new app (and many allow user consent only
  for apps from verified publishers). The app recognises that answer (`AADSTS65001`,
  `AADSTS90094` and their kin), explains it in plain words and gives the user a ready message for
  their IT team.
- **The organisation's own registration.** An organisation that will not consent to ours can
  register the app in its own tenant; the user enters that client id and tenant id in the sign-in
  screen, and the account uses them instead of ours. The same code path, no other difference.

**The app registration.** One multi-tenant Entra app registration ("accounts in any organisational
directory and personal Microsoft accounts"), platform "Mobile and desktop", redirect `http://localhost`.
Its client id is public and lives in the source. Microsoft's **publisher verification** (free) removes
the "unverified" label on the consent page. The owner registered it on 2026-12-15: client id
`31fc2592-a617-428d-94d9-d556bbd1859e` (`crates/auth`, `OUR_CLIENT_ID`). "Allow public client flows"
stays off: the authorisation code flow with PKCE does not need it (only device code and similar do).

**How sign-in is built** (`crates/auth`, 2026-12-15):
- *Redirect `http://localhost:<port>`, listener on `127.0.0.1` and `[::1]`.* Microsoft prefers
  `127.0.0.1`, but an `http://127.0.0.1` redirect can only be added through the manifest editor, while
  `http://localhost` is added in the portal's own form: easier for the owner and for every IT team
  registering its own app. Entra ignores the port of loopback redirects. Listening on both loopback
  addresses at the same port covers a browser that resolves `localhost` to either. A port that is
  free on `127.0.0.1` but taken on `[::1]` is given up for another (up to 16 tries): another program
  on `[::1]` would otherwise receive the code. Only a computer without IPv6 (`EADDRNOTAVAIL`,
  `EAFNOSUPPORT`) listens on `127.0.0.1` alone.
- *The listener* takes exactly one answer: `GET /` with exactly one `state` equal to this
  sign-in's (constant-time) and exactly one of `code` or `error`. Anything else (favicons, another
  program on the port, repeated parameters, oversized requests, other methods) gets a static page
  and changes nothing. It parses with `hyper`, reads at most 16 KiB per request, serves 8
  connections at once with a 10 s header timeout, and stops when the answer arrives, on Cancel, or
  when dropped. There is no overall timeout: it waits as long as the user needs. Its pages are
  static English HTML with `default-src 'none'`, `no-referrer` and `no-store`. The browser is opened
  by the caller (the OpenURI portal); the crate starts no process.
- *Errors are sorted by what the user can do* (`AuthErrorKind`, DESIGN §3.3): cancelled, admin
  approval, blocked by the organisation's rules (with the AADSTS code), offline, sign in again, or
  other with details. The AADSTS table and its sources (Microsoft's error-code reference) live in
  `crates/auth/src/aadsts.rs`; the whole `53xxx`/`530xxx` Conditional Access series counts as
  "blocked". A known code decides first. Without one, the browser's answer is "cancelled" only
  when it says so: `error_subcode=cancel` (as MSAL reads it), or `access_denied` with no code at all;
  an `access_denied` with a code the table does not know is shown with its details rather than
  passed off as a cancel. Microsoft's description can name the account, so it is shown and copied
  on request but never logged or printed in `Debug`; it and every other field are cut to length and
  stripped of control characters and of Unicode's default-ignorable ones (bidirectional overrides,
  zero-width characters), the same set `my-mail-model` refuses in addresses.
- *Consent: unverified until the live run.* Microsoft documents `AADSTS65001` and `AADSTS90094`
  for "an administrator must approve this app", and `AADSTS65004` for "the user declined consent".
  When an organisation requires admin approval, the browser shows Microsoft's page and the user can
  press "return to the application"; whether that redirect carries 90094/65001 (shown as "your
  organisation needs to approve my-mail") or 65004 (shown as "sign-in was cancelled") is not
  documented, and has not been seen yet: it needs a test tenant with user consent turned off. Both
  answers are classified (the unit test `a_cancel_is_told_by_its_code_its_subcode_or_a_bare_access_denied`
  covers each), and a known consent code wins over `error_subcode=cancel`. If the live run shows
  65004 there, the interface's cancelled state needs a hint about admin approval; that decision
  waits for the run.
- *The ID token's signature is not checked*: it comes straight from the token endpoint over TLS in
  exchange for a PKCE-bound code, which OpenID Connect Core §3.1.3.7 (6) allows, as MSAL does. Its
  audience and tenant are checked, and accounts are told apart by `my-mail-model`'s `IdentityKey`
  (`tid`, `oid`); the refresh token is filed in the keyring under `<oid>.<tid>`. The names it
  carries (`preferred_username`, `name`) are for display only, cleaned the same way as error text,
  and never shown by `Debug` (neither is a login hint).
- *One set of identifiers.* Client, tenant and object ids, the account's `IdentityKey` and the
  `AppRegistration` an account keeps are `my-mail-model`'s. `crates/auth` adds only what a sign-in
  needs: `Tenant` (`common`, `organizations`, `consumers`, an id, or a domain the user typed) and
  `SignInRegistration`. After a sign-in an organisation's registration is pinned to the directory
  id from the token, so a domain is never stored.
- *Tokens*: access tokens stay in memory and are replaced 5 minutes before expiry, measured on the
  wall clock (`expires_on`, as MSAL does), so a laptop that slept past the expiry does not keep
  using a dead token; the monotonic clock stops during a suspend. A request Microsoft Graph refuses
  with `401` follows one contract: `Session::reject` the token, take a new one, retry **once**, then
  report. Each rotated refresh token is saved in the background, never under the session's lock and
  never with a prompt: a locked keyring leaves it in memory until the next refresh (a save that
  hangs gives up after 30 s). The unlock prompt is only for the save right after a sign-in (DESIGN
  §3.3, state 9), when the user is at the screen. Meanwhile the stored token keeps working because
  Microsoft does not revoke the old refresh token; the live test `refresh_and_use` checks that.
  `429`/`5xx` from the token endpoint are retried twice, after `Retry-After` or a jittered back-off
  (at most 60 s). Network failures are not retried, so "offline" is said at once.
- *Only HTTPS.* The identity platform's address must be `https`. Plain `http` on the loopback
  interface, for the tests' fake platform, exists only behind the `test-endpoints` feature, which
  only the tests enable; no build of the app can send a token over plain HTTP.
- *Crates*: `reqwest` with rustls (its default aws-lc-rs provider; no OpenSSL, no process-wide
  provider to install), and `oo7` for the Secret Service: pure Rust, on zbus 6 like the core (no
  second zbus), D-Bus on the host and the secret portal inside Flatpak. Through the portal the app
  gets a key held by the host's keyring and keeps its secrets encrypted in its sandbox, as libsecret
  does there. Without a Secret Service, or when it stays locked, the store fails with a typed error;
  there is no file fallback. `oo7` 0.7 needs Rust 1.95, the workspace's minimum.
- *Fuzzing*: the parsers of untrusted input (the ID token, the token endpoint's answers and error
  fields, `Retry-After`, the tenant the user types, the browser's request to the listener) have
  cargo-fuzz targets in `crates/auth/fuzz`, outside the workspace like `my-mail-model`'s.

**Accounts in the core** (`crates/core/src/accounts`, 2026-12-15):
- *One account manager.* A single task owns the account list (a cache of the database, which is
  always written first), the sign-in in progress and every account's token service. It takes the
  interface's commands and the results of its own work from one channel, one at a time. Database
  requests are quick and awaited in place; whatever can wait on the user or the network (the
  browser, Microsoft's answer, every keyring write, which may bring up the unlock prompt) runs as a
  task of its own and reports back. Each sign-in has a generation number, so the answer of one that
  was cancelled or replaced is dropped.
- *Commands and events* (`Command`, `Event` in `crates/core`): `StartSignIn` (ours, or an
  organisation's client id and tenant, checked first with `check_registration`), `SignInAgain`,
  `OpenSignInPage`, `CancelSignIn`, `ContinueSignIn`, `MoveAccount`, `RemoveAccount`,
  `UndoRemoveAccount`, `FinishRemovingAccount`, `QueryAccounts`. The core answers with
  `Accounts` (the visible list, after the first status and after every change), `SignIn` (the
  state of DESIGN §3.3: `Idle`, `WaitingForBrowser{url}`, `BrowserNotOpened{url}`, `Finishing`,
  `SignedIn`, `KeyringLocked`, `NoKeyring`, `Failed` with `Cancelled`, `AlreadyAdded{existing}`,
  `Offline{retries_when_online}`, `Blocked{code, summary, details}`,
  `AdminApprovalNeeded{client_id, details}`, `WrongAccount{expected}`, `AccountGone`,
  `Local{problem: Keyring | Storage, details}` (this computer's keyring or database failed while
  the sign-in was saved: states 13 and 14), `InvalidRegistration`, `Other{details}`),
  `AccountRemoved` (the Undo toast), `AccountMoved{position, count}` (the screen reader's
  sentence) and `AccountsProblem` (an action that failed; the list is re-sent as the database has
  it). §9.2's objects map onto them one to one: `SignIn.state` is the state's name;
  `Finishing` is `waiting` **without its links** (`linkReady` false: the page was answered, and
  the core ignores `OpenSignInPage` in it), never `WaitingForBrowser`'s look;
  `Toasts.act()` on a removal toast is `UndoRemoveAccount`, and
  `dismiss()`, `expire()` or a newer toast is `FinishRemovingAccount`; `tryAgain()` resends the
  last `StartSignIn` or `SignInAgain`, which the bridge keeps. Values that carry an address, a name
  or Microsoft's text print nothing of them in `Debug`; the core logs events by kind only.
- *Adding never leaves half an account.* The row is written hidden (`removal_pending`), then the
  refresh token is saved (the one keyring write that may ask to unlock), then the row is confirmed.
  A locked or dismissed keyring removes the row again and holds the sign-in in memory until
  Continue (state 9), never in a file; no Secret Service is state 10. A crash at any step leaves a
  pending row, which the next start finishes like any removal. "Already added" compares identities
  (`tid`, `oid`): the same account with the same registration quietly renews its refresh token;
  with another registration nothing changes. Added again inside its Undo window, a removed account
  comes back (same registration) or is replaced (another registration). Sign in again must sign
  in the same identity, or it ends in `WrongAccount` and changes nothing.
- *An account removed during its own sign-in* (while it is being saved, or held for a locked
  keyring) ends that sign-in in `AccountGone`: a save that has not reached it yet writes nothing,
  one that already wrote leaves the token to the removal, and a held one ends at once. A hidden row
  of the same person met while adding (its removal failed, or a half-added account was left) is
  replaced like one in its Undo window.
- *A new sign-in wins over a refresh.* Before a sign-in's refresh token is written, the account's
  old token service is retired inside the keyring lock; a refresh it still had running ends with
  its access token, but its quiet save finds the service retired and writes nothing, so it cannot
  put an older refresh token over the new one. If the save then fails, the account gets a new
  service that reads the keyring.
- *Offline, then online* (state 6): the core follows the `NetworkMonitor` portal
  (`GetConnectivity`, `changed`; only "full network" counts) on the same bus as `OpenURI`. A
  sign-in whose code could not be redeemed because Microsoft was unreachable is started again by
  itself, once: at once if the portal already says the network is there, otherwise when it says
  so; the new attempt opens the browser again in the same window (an authorisation code is not
  redeemed twice). `Offline{retries_when_online: true}` promises that retry;
  `false` (no portal, the portal went away while waiting, or the attempt was the retry already)
  offers "Try again" only. `CancelSignIn` or any other sign-in disarms it, so the bridge cancels
  when the card closes.
- *Removing waits for its Undo.* The row is marked at once and the account disappears; its keyring
  entry and its row are deleted only on `FinishRemovingAccount`, at quit (bounded to 3 s, inside
  the core's shutdown timeout), or at the next start. Every keyring write and the database writes
  that go with it hold one lock, so a removal, a sign-in and a background token save never
  interleave, and a refresh that ends after its account was removed saves nothing.
  **Every `UndoRemoveAccount` is answered**, so the interface never waits on one: a pending
  account comes back (`Accounts`); an account that is visible already, or one the core never knew,
  gets `Accounts` again; one whose removal was finished, is being finished, or whose row was
  replaced by a sign-in with another registration in its Undo window gets
  `AccountsProblem{action: Undo}` with its name ("already removed for good"; the core remembers the
  last 16 accounts removed in the run for this).
- *Token services.* One per visible account: the refresh token is read from the keyring the first
  time an access token is asked for; access tokens stay in memory (auth's `Session`), and
  concurrent callers share one load and one refresh. A refused refresh token (`invalid_grant` and
  its kin, or an ID token for someone else), or no usable entry in the keyring, marks the account
  "needs sign-in again" once, re-sends the list, and from then on answers at once without asking
  Microsoft, until a new sign-in replaces the service. A locked keyring or an unreachable Microsoft
  marks nothing. Each account's sync engine is the caller ("The sync engine", below): the manager
  publishes the visible accounts with their services, and an engine runs for each. A retired
  service (its account removed, or being signed in anew) gives a waiting engine no answer at all,
  because that engine is about to be stopped or replaced and an error would show a problem that is
  not one.
- *Not yet*: the core cannot list the keyring's my-mail entries (auth's credential store has no
  search), so an entry whose database row was lost outside my-mail (the database deleted by hand)
  stays in the keyring; every path through my-mail itself is covered by the pending row.

**Sync**
- Folders: `GET /me/mailFolders/delta`.
- Messages, per folder: `GET /me/mailFolders/{id}/messages/delta` with a `$select` of the list
  fields; bodies fetched on demand (and prefetched for recent mail), the raw MIME from
  `/messages/{id}/$value` when needed (saving as `.eml`, signatures later).

**How the Graph client is built** (`crates/graph`, `my-mail-graph`, 2026-12-15). Every endpoint and
field below was checked against Microsoft's documentation pages that day (mailFolder and message
resources, `mailFolder: delta`, `message: delta`, "Get incremental changes to messages in a
folder", the delta query overview, throttling and Outlook's service limits, error responses,
immutable ids). The live tests that settle what the documentation leaves open wait for the test
mailboxes (ROADMAP, "Things the owner has to do by hand").
- *One client per mailbox* (`GraphClient`), cloned where needed; the clones share the connection
  pool, the token source and the mailbox's limit. Tokens come from an `AccessTokens` source: auth's
  `Session` implements it, and so does the core's token service (its `TokenError` maps onto
  `TokenProblem`: sign in again, offline, keyring locked, other). A `401` follows auth's contract: reject the token,
  take a new one, send once more, report a second refusal (`ErrorKind::SignInAgain`). A
  Conditional Access claims challenge (`401` with `insufficient_claims`) is reported at once,
  without spending a refresh: answering it needs an interactive sign-in, which is the user's "Sign
  in again". The error keeps the challenge's `claims`; the token service holds them until that
  sign-in, whose authorisation request repeats them (`SignInRequest::with_claims`).
- *HTTP* as auth does it: `reqwest` with rustls and the platform's verifier, HTTPS only (plain
  `http` to a loopback address exists only behind the `test-endpoints` feature, for the tests'
  fake Graph), no redirects at all, gzip asked for (Microsoft's SDKs do; a first sync of a large
  mailbox is several times smaller). Every link Graph hands back (`@odata.nextLink`,
  `@odata.deltaLink`) and every stored link is followed only when it is under the configured Graph
  address (same scheme, host, port and base path): the access token never goes anywhere else.
- *Throttling*: `429`, `509` and the transient `500`/`502`/`503`/`504` are retried, at most 4
  times. With `Retry-After` the client waits exactly that (plus up to a tenth, at most 1 s, of
  jitter) and never less; without it, an exponential back-off from 1 s with equal jitter, at most
  60 s. A `Retry-After` longer than 60 s is not waited out in place: the call ends with
  `ErrorKind::Throttled` (`ServiceUnavailable` for a `503`) and the wait, and until it has passed
  every other call for the mailbox ends at once with `MailboxPaused` and what is left of it,
  without sending anything, so the sync engine schedules the folder for later instead of
  holding a task for minutes (DESIGN §3.1's "Microsoft is slow to answer · trying again in 1
  min"). At most **4 requests** are in flight per mailbox (Outlook's documented limit of four
  concurrent requests per app and mailbox), and a throttled answer pauses every request of that
  mailbox until its `Retry-After` has passed, because Microsoft keeps counting a throttled
  client's requests. Network failures are not retried: "offline" is said at once. Only a connection that could
  not be made or broke is "offline"; no answer in time is "service unavailable", and a refused
  certificate or an unreadable answer is "other", with its details. The address is taken off every
  such error, because it holds folder ids and delta tokens.
- *Errors* are typed and sorted by what the sync engine does (`ErrorKind`): sign in again,
  offline, throttled, service unavailable, **delta expired** (start the round again), not found
  (the folder is gone), access denied, quota exceeded, mailbox unavailable (the account has no
  mailbox Graph can reach: `MailboxNotEnabledForRESTAPI`), other. Graph's codes decide before the
  status, the most detailed one included: `syncStateNotFound`, `resyncRequired` (Graph) and
  `ErrorInvalidSyncStateData` (Exchange) and a `410 Gone` on a delta request (Microsoft's
  "synchronization reset") are "delta expired"; `itemNotFound`, `ErrorItemNotFound`,
  `ErrorSyncFolderNotFound` are "not found"; `ErrorQuotaExceeded` (which the folder delta returns
  with `403`) and `507` are "quota". Microsoft's `message` is never kept: it "shouldn't be displayed
  directly to the user" and can quote an address. What is kept is the status, the codes (checked
  to be short identifiers), the request id and the date, which `Display` shows for "Details".
- *Folders*: `GET /me/mailFolders/delta?$select=displayName,parentFolderId,childFolderCount,
  unreadItemCount,totalItemCount,isHidden` with `Prefer: odata.maxpagesize=100`, read to its end by
  `folder_round` (at most 2 000 pages and 100 000 changes; a link that comes back is an error). Microsoft
  documents the delta as the folders "added, deleted, or removed from the user's mailbox", while
  listing `/me/mailFolders` "doesn't return all mail folders in a mailbox, only the child folders of
  the root folder": the round is taken as the whole tree, flattened, and the tree is built from
  `parentFolderId` (the top level's parent is `msgfolderroot`). The documentation does not say in
  so many words that nested folders are included; the live test creates a folder two levels under
  the Inbox and checks that the delta reports it. Search folders come with `@odata.type`
  `mailSearchFolder` (`FolderKind::Search`); hidden folders carry `isHidden` and the folder pane does
  not show them (Outlook does not). Whether the delta includes hidden folders at all is not
  documented (listing needs `includeHiddenFolders=true`, which the delta does not take); the live
  test reports which, and nothing depends on it.
- *Well-known folders* are found by name (`GET /me/mailFolders/{name}?$select=id`), never by
  display name: all 17 names Microsoft documents are known (`WellKnownFolder`), and the folder pane
  asks for its 7 (`msgfolderroot`, `inbox`, `drafts`, `sentitems`, `archive`, `deleteditems`,
  `junkemail`) at once, within the limit of 4. A `404` means the mailbox does not have it (an
  account that never used one-click Archive may have no `archive`). Folder ids do not change, so
  this is asked once per account. Not `$batch`: seven small requests once per account do not need
  it, and a batch's own throttling (each part has its own `429` and `Retry-After`) would need its
  own retry logic.
- *Messages*: the first round of a folder is `GET /me/mailFolders/{id}/messages/delta` with
  `$select=subject,bodyPreview,from,sender,toRecipients,ccRecipients,receivedDateTime,sentDateTime,
  lastModifiedDateTime,isRead,isDraft,hasAttachments,flag,importance,inferenceClassification,
  conversationId,categories,parentFolderId` and `$orderby=receivedDateTime desc` (the one order
  Microsoft supports), so the list fills newest first. It reads the **whole folder**: Microsoft
  describes the first round as "an initial full synchronization of all the messages in a folder",
  and documents no default time window. The optional window (`MessageWindow::ReceivedSince`, the
  one filter delta supports, `receivedDateTime ge`) is for the "keep mail offline for N months"
  setting; Microsoft: "Applying $filter in a delta query returns only up to 5,000 messages", and
  later rounds can still report changes to older messages ("Delta queries for messages can return
  change events that don't match the filter conditions"). Older mail outside a window would be read
  by listing (`GET /me/mailFolders/{id}/messages?$filter=receivedDateTime lt …&$orderby=…`), which is
  not built: the full first round needs it only once the window setting exists.
  `meetingMessageType` belongs to the derived `eventMessage` and is not in the `$select` (selecting
  a derived type's property on a message collection is documented nowhere); the item's
  `@odata.type` says the same for the list (`eventMessageRequest` is an invitation).
- *Immutable ids*: message requests send `Prefer: IdType="ImmutableId"`, so a message keeps its id
  when it moves between folders (Microsoft: delta links work with either kind of id). A move then
  shows as a removal in one folder's delta and an upsert with the same id in the other's.
- *Pages and links*: the caller reads `message_delta` page after page (`PageNext::More`) and
  stores each, so a folder of 100 000 messages never sits in memory whole; `PageNext::Done` hands
  over the `DeltaLink` for the next round. Links are typed by what they read
  (`DeltaLink<FolderChange>`, `DeltaLink<MessageChange>`), stored as text and read back with
  `from_stored`; `Debug` does not print them. A stored link that cannot be used counts as expired.
- *Records* are the crate's own (`FolderRecord`, `MessageRecord`), not my-mail-model's; the sync
  engine maps them. Microsoft says an updated item comes "with at least the updated properties", so
  every record says which fields the answer carried (`FolderFields`, `MessageFields`), a field left
  out keeps the stored value, and a JSON `null` is a value (no sender, no subject). An update that
  does not carry every field, for an id that is not stored, is never inserted: the sync engine
  fetches the item whole (`fetch_folder`, `fetch_message`) or skips it. Nor does Microsoft promise
  a removal for each folder under a deleted one: the sync engine removes the descendants itself. A value of the
  wrong form is left out rather than guessed (Microsoft's own example writes `"isRead": "true"`,
  which is read); an item without a usable id fails the page. Text is untrusted: subjects,
  previews, names, categories and folder names are cut to length (1024, 1024, 256, 255 and 512
  characters; at most 256 categories, addresses at most 512 bytes), lose
  control characters (one line) and Unicode's bidirectional controls, and keep other invisible
  characters (emoji and Persian need the joiners). Addresses are kept as sent, for my-mail-model's
  `EmailAddress` to check; one with control, bidirectional or other invisible characters is dropped.
  A message keeps at most 1 000 To and 1 000 Cc recipients, and a page with over ten times the items
  asked for (at least 1 000) is refused. Ids are visible ASCII of at most 1024
  bytes. `Debug` prints ids, states and times, never a subject, a preview, a name, an address or a
  category. Answers are read up to 32 MiB (64 KiB for errors).
- *The account's addresses* (`mailbox_addresses`): `GET /me?$select=mail,proxyAddresses`, which
  `User.Read` allows for work and personal accounts. `proxyAddresses` holds every address the
  mailbox receives mail at (`SMTP:` the primary one, `smtp:` the others); other kinds (`x500:`,
  `sip:`) are left out, and so is `otherMails`, which are addresses of the person elsewhere. Whether
  a personal account's aliases come this way is not documented and not verified yet; if they do
  not, "To me" knows only the account's own address there.
- *Fuzzing*: the delta page and item parsers, the error answer, `Retry-After`, the
  claims challenge, the link check and the date parser have cargo-fuzz targets in `crates/graph/fuzz`, outside the workspace.
- Changes made here go out as Graph calls, grouped with `$batch` ("How the Graph client writes",
  below).
- **Throttling** is normal, not an error: `429` and `503` carry `Retry-After`, which the client obeys.
  Outlook also limits concurrent requests per mailbox, so the client keeps a small per-mailbox
  concurrency limit (4).
- No push: Graph change notifications need a public HTTPS endpoint, which a desktop app does not have.
  The client polls delta, often for the open folder and the Inbox, rarely for the rest (how often is
  in "The sync engine", below).
- **Focused and Other** come from each message's `inferenceClassification`; moving a message between
  them updates it on the server, so Outlook learns from it too.
- **Conversations** group by `conversationId`; the list shows one row per conversation by default.
- **Snooze.** Graph has no snooze. my-mail moves a snoozed message to a folder of its own
  ("Snoozed") on the server, so it leaves the Inbox on every device, and stores the due time in a
  single-value extended property on the message. At the due time (or at the next start, if the app
  was closed) it moves the message back and marks it unread. Another my-mail install reads the same
  property, so either can wake it.

**How the Graph client writes** (`crates/graph`, 2026-12-22; M4 and M5). Checked that day against
Microsoft's pages for each call below; no live run yet (`tests/live_write.rs` waits for the test
accounts).
- *Nothing happens twice because an answer was lost.* Every changing request says whether repeating
  it is harmless. Harmless ones (`PATCH`, `DELETE`, moving, permanent delete, setting a
  sender's instruction, opening an upload session) are retried like reads. The others (sending,
  copying, creating a draft, an answer, a folder or a category, attaching in one request) are sent
  again only after `429`, `509` or `401`, which say that nothing was done. After `408`, any other `5xx`
  (`507` too, whose quota code is in the cause), a broken connection or no answer in time they end with
  `GraphError::OutcomeUnknown`, which carries the cause. Only a connection that was never made says
  "not sent" (offline, or TLS that could not start); TLS that breaks later does not.
- *Finding out.* **Sent?** A message keeps its immutable id when it is sent, so `settle_send` asks
  for the draft's id until `isDraft` is `false` (sent), for 2 minutes at most, because Microsoft
  says the copy in Sent Items "might take time". Still a draft after that means it was very probably
  not sent; Microsoft promises no bound, so the app says so and lets the user send again, and never
  does it alone. **Draft created?** Each new draft carries a random key of ours in an extended
  property; after a lost answer it is looked up by that key. Microsoft documents no such property
  for `createReply`, so a lost answer there can leave an unused draft behind, which is the lesser harm.
- *Many messages*: `act` takes any list of (message, action) and says for each what became of it:
  done, copied, failed, or pending when the run stopped (offline, sign in again, a wait over a
  minute). 20 go in a `$batch`; a part turned away with `429` or `5xx` goes again without the rest,
  after its own `Retry-After`. Two actions on one message never share a batch, because Graph answers
  a batch in any order, and what follows a failed one on the same message is not tried (`Skipped`):
  "copy, then delete for good" must not delete what was not copied. Graph runs up to 4 parts of a batch at once, which is the mailbox's whole
  limit: a batch takes all 4 slots and batches run one after the other; while an attachment is
  downloading, batches shrink to the free slots instead of waiting for it.
- *Deleting* is a move to Deleted Items. The page of `DELETE /me/messages/{id}` does not say where
  the message goes, so it is not used; `permanentDelete` is for deleting for good. What is gone
  already counts as deleted. A folder whose name is taken in Deleted Items gets "name (2)", as
  Exchange refuses two of the same name; when it cannot be moved after all, it gets its own name back.
- *Junk* and *not junk* are plain moves to Junk Email and to the Inbox, as the approved board says.
  Graph's `reportMessage` would also tell Microsoft about the message, so it is not used.
- *Mark all as read* has no call of its own: the unread messages received until the user's click
  are listed and marked, until a listing brings nothing new.
- *Attachments*: one request under 3 MB, an upload session in ranges of 2 MiB up to 150 MB. The
  server's `nextExpectedRanges` decides where to go on. The session's address carries its own
  authorisation on another server: it gets no access token, is used over HTTPS only and stays in
  memory, so an upload resumes while the app runs and starts over after a restart. An expired
  session is opened again, at most twice. Cancelling deletes the session; in the last moment, when
  the file may be attached already, it waits for the answer and removes the attachment; if that fails, the upload keeps its id
  (`leftover`) and removes it before anything else is sent. A file that may be attached is not sent
  again until the caller has looked (`attachments`) and said that it is not there
  (`is_not_attached`), also when the caller dropped the upload halfway.
- *Limits* are typed: message or attachment too large, sending limit, recipients refused, name
  taken. The mailbox's own message limit (35 MB by default) is known only to the server.
- *Drafts*: the last writer wins; Microsoft documents no condition (`If-Match`) for a message.
- *Categories* cannot be renamed on the server (only recoloured). *Automatic replies* are read and
  set whole, times as local time and zone.

**The sync engine** (`crates/sync`, `my-mail-sync`, 2026-12-22; M2: folders and message lists, read
only). One `Engine` per account keeps the store current; the interface reads the store and never
waits for an engine. The engine has two halves: the *agenda* decides what to do next, when, and what
the status is (no I/O, tested with a clock moved by hand), and the *worker* does it.

- *One job at a time per account*, one page each, stored with its cursor in one transaction before
  the next request. Pages are so applied in the order the server made them: an old page read beside
  a newer one could otherwise undo a move. It also leaves the other three of the mailbox's four
  requests to what the user asks for. Only the messages a page half describes are fetched together,
  four at a time. Accounts are independent of each other.
- *Folders.* A folder round is a delta round into the store. The roles come from the well-known
  names, asked once and kept in the store; only roles still missing are asked for again, when the
  engine starts or a new folder appears (an account gets its Archive the first time it uses it).
  Search folders are not stored. Hidden folders are stored, so that their subfolders are known to be
  hidden too, but their messages are not read. An update that carries only some fields is merged into
  the stored folder; for a folder that is not stored the whole one is fetched.
- *Messages.* The first pass goes page by page from the newest message; the next rounds start from
  the saved delta link. A stopped or crashed engine goes on at the page it was at. An update for a
  message that is stored in the folder writes only the fields it carries. Any other is fetched
  whole, and left out if it is gone or in another folder by now: half a message is never stored. That
  includes one that is stored in another folder, because a change made there before it moved would
  be lost: that folder's round now only says that it left. A page may speak of a message more than
  once. In the store an update applies only to a message in the page's own folder and moves none.
- *Something the server does not give* (2026-12-22). A message that has to be fetched whole and keeps
  failing (a lasting `500` or `403` on it alone) must not keep the rest of its folder out. The page
  fails twice, with the usual back-off; the third time it is stored without the message, which is
  noted in the store (`missing_messages`) and asked for again with later rounds, after 5 minutes
  doubling to a day, until it is read or gone. Throttling, no connection and a refused sign-in still
  fail the page: they are not about the message. For the folder list the same: a folder that cannot
  be read is left out the third time, and the next round reads the whole list again.
- *Starting over.* An expired link starts a full pass; what is stored stays, and is shown, until the
  pass ends, which then removes what it did not meet. The first time is immediate; a server that keeps
  refusing its own links is asked with a growing pause. A round whose next link repeats, or that has
  more than 1 000 pages plus one per message the server counts, is given up and started over the same
  way; only a round that ends clears the growing pause, not its good pages.
- *Odd values.* A message without a received time takes its sent time, then its last change, then
  1970, so it is at the end of the list and not missing from it. Everything else has the model's
  "nothing" (no sender, no subject, normal importance, not flagged).

| How often | Default | Why |
| --- | --- | --- |
| The open folder and the Inbox | 30 s | New mail shows within half a minute; two small requests that nearly always answer "nothing". |
| The folder list | 1 min | One request shows, by the counts it brings, every folder something happened in; those are checked at once. So a filed or read message elsewhere shows after a minute without asking each folder. |
| Every other folder | 15 min | What the counts do not show (a flag, an edit, one in and one out). |
| The account's addresses | 24 h | They change when an administrator changes them. |
| On demand | at once | A refresh checks everything. Opening a list checks its folders, unless that was within 10 s. |

An account with 50 folders so makes about 500 requests an hour; Outlook's limit is 10 000 in ten
minutes.

*Order.* The folder list; then checks of the watched folders that are due; then, for what was never
read in full: the Inbox's newest page, the folder the user opened, the rest of the Inbox, the
addresses, the stored folders whose counts moved (mail filed there shows although the first load of
the others goes on), the other folders. So the first screen fills first, and a folder opened during a long first
sync is read next.

| What fails | What the engine does | What the status says |
| --- | --- | --- |
| Throttled, or the mailbox paused | Asks nothing for as long as Microsoft said, whatever the user does; without a time, 30 s doubling to 15 min, with jitter. The longer of the two counts, so "0 seconds" or a date in the past is no loop; the client's own retries keep to the same rule | *Slow* once it has lasted 2 min, with the time of the next try |
| 5xx, no answer in time | That job waits (the same back-off) and the others go on; after 3 failing jobs in a row the account waits | *Slow* after 2 min; a problem if one watched folder failed 3 times |
| Offline | With the portal: waits for it. Without: 5 s doubling to 5 min. When the network is back, a request still on the old connection is sent again | *Offline* |
| Sign-in refused | Stops; a new sign-in brings a new engine | *Needs sign-in*, and the account is marked |
| Access denied, over quota, no mailbox | For the folder list, or the whole account: it waits and tries again. For one folder: only that folder waits | A typed problem; one folder's only while the user looks at it |
| Keyring locked | Waits for a refresh: each try would show the unlock prompt. The network going and coming back does not end this wait | A typed problem |
| The store fails | Waits and tries again | A typed problem |
| The folder is gone | The folder list is read | nothing |

*The status* has when the account was last found up to date (kept between runs), what it is doing, and
during the first load how many folders and messages are in. Regular checks do not show as syncing
unless they find more than a page, so the status bar stays calm; the first look after a start, after
being offline and after a refresh does, because "up to date" is not known before it.

*The "To me" filter* needs every address of the account. They come from the profile (above), which the
app's `User.Read` covers, and the sign-in's address is always one of them. If the profile cannot be
read, that one is used until the next day.

**Mail in the core** (`crates/core/src/mail`, the same day). The *mail hub* is one task beside the
account manager. It starts an engine for each visible account and stops it when the account's removal
starts; Undo starts a new one, which goes on from what is stored, and signing in again replaces it.
The hub holds the open list and turns what the engines say into events (§9.4). At quit the engines
stop first (at once, without waiting for the server; at most 1 s if the disk is stuck), then the
manager closes the store, all inside the core's shutdown timeout.

- *Events are gathered.* What the engines say only marks what is out of date; it is read from the
  store and told together 30 ms after the first change and then at most every 250 ms, or four times
  as long as the last reading took if that is more. A first sync of 100 000 messages is a thousand
  pages and a few events per second. Nothing is told twice.
- *What cannot be read is not forgotten.* When the store fails while something is read to be told, it
  stays marked and is tried again after 1 s, doubling to a minute.
- *The order can be trusted.* The hub does one thing at a time. A window that was read before a change
  is answered before the change is told, so the newest thing the interface heard is always right.

**Reading and meetings in the Graph client** (`crates/graph`: `bodies.rs`, `attachments.rs`,
`meetings.rs`, `calendar.rs`, `recurrence.rs`; 2026-12-22). Checked that day against Microsoft's pages
and v1.0's `$metadata`; the live tests (`tests/live_reading.rs`) are written and have not run yet.
- *A message's body* (`message_body`): `GET /me/messages/{id}?$select=body,replyTo,bccRecipients,
  hasAttachments,webLink,lastModifiedDateTime,internetMessageHeaders`. Graph gives HTML also for mail
  written as plain text, which would lose the design's plain text with its quoted lines. So when the
  message's own `Content-Type` header is `text/plain`, the body is asked for once more with
  `Prefer: outlook.body-content-type="text"`. A plain text with attachments is `multipart/mixed` and stays
  Graph's HTML. Nothing else of the headers is kept: the approved boards show neither List-Unsubscribe
  nor authentication results. `outlook.allow-unsafe-html` is never sent, and the body is untrusted all
  the same (§7).
- *Attachments* (`attachments`): always with a `$select`, because without one the list carries every
  file whole in base64. `contentId`, by which the body names its pictures, belongs to the derived
  `fileAttachment` and is selected as `microsoft.graph.fileAttachment/contentId`: OData's form, which
  Microsoft's pages do not show, so the live test checks it. `hasAttachments` leaves inline
  attachments out: ask for the list also when the body has `cid:` parts. A file shared as a link
  (`referenceAttachment`) has no content (`405`) and v1.0 does not give its address; the way to it is
  the message's `webLink`, in Outlook on the web.
- *Content* (`download_attachment`, `download_message` for ".eml" and "View source"): `/$value`, written to
  the caller's writer as it arrives, never whole in memory, with progress and a limit on what comes out
  of the compression. Dropping the future cancels it and closes the connection. There is no resuming:
  Microsoft documents no ranges for it, so a broken download starts over in an empty file. The time limit
  of a request applies to the start and to each wait, not to the whole. At most half of the
  mailbox's four requests are downloads, so "Save all" never holds up the message opened next.
- *Names.* An attachment has the name its sender wrote (`name`, cleaned, only to show) and
  `file_name()`, a `SafeFileName`, the only one to save under. It is in `my-mail-model`, because saving a
  message and every later provider need the same: one component, never hidden or an option, no invisible
  characters, no character or device name FAT and NTFS refuse (a USB stick is read elsewhere), at most
  200 bytes with the extension kept. An attached item gets `.eml`, `.ics` or `.vcf`.
- *An attached message* (`attached_item`) is read in place through
  `$expand=microsoft.graph.itemattachment/item`; meetings and contacts are opened as files.
- *A meeting message* (`meeting_message`): `GET /me/messages/{id}?$expand=microsoft.graph.eventMessage/event`,
  as Microsoft shows it and without `$select`: no page documents selecting a derived type's properties
  here, and a refused request would cost the invitation its buttons. The event in the calendar is the
  truth, since it follows later updates; the message's own time and place are used when the event is
  gone. `MeetingMessage::state` says what the card can offer: `Open` (answer it, or change the answer),
  `Cancelled` ("Remove from calendar", `remove_event`), `OutOfDate` (a newer invitation replaced it),
  `NotInCalendar`, `Own`, `Notice` (somebody's answer, with the time they propose). An event that cannot
  be read is an error, never "not in the calendar".
- *Answers* (`answer_meeting`): `POST /me/events/{id}/accept`, `/tentativelyAccept` or `/decline`. Another time
  goes only with a maybe or a no, and with it or a comment the organiser is always told, as Microsoft
  refuses the rest. An answer that sends a mail is never repeated when its outcome is not known
  (`OutcomeUnknown`): read the event first (`event`), whose `response` tells. Removing a meeting the user
  organises would send everybody a cancellation: `remove_event` takes the event and refuses that.
- *The calendar* (`calendar_view`): `GET /me/calendarView` with `$top=100`, every page, in UTC; the default calendar
  only. An event that cannot be read fails the whole answer, because leaving it out would make the
  user look free. `conflicts` finds what takes the user's time: not what is cancelled, declined, shown as
  free or "working elsewhere", nor the invitation itself, which stands in the calendar as tentative
  while unanswered. What is certain comes before what is tentative. `next_meeting` picks the meeting
  going on until it ends, or the first to come; `upcoming_meeting` is the first still to start, so that a
  long one hides nothing. Both leave out what does not take the user's time. Refreshed with the mail poll; the full calendar is phase 2.
- *Times.* A meeting is a span of moments, or, when it lasts all day, dates: the same dates in every
  zone. When a day starts where the user is, the caller says (`midnight`), as this crate knows no
  time zones. The zone the organiser made it in is kept as Microsoft names it. How a meeting repeats is
  data (`Recurrence`), and the interface puts it into words.
- *A connection that breaks* in the middle of an answer is a network error (offline). reqwest calls it
  a failure to decode, since it decompresses as it reads; hyper's error underneath tells the two apart.
- *Fuzzing*: the target `reading` runs every parser above on any JSON.

**Sending**
- Drafts are real server drafts (`POST /me/messages`, then `PATCH`), so they appear in Outlook on the
  web and on the phone; `POST /me/messages/{id}/send` sends.
- Attachments over 3 MB use an upload session (`…/attachments/createUploadSession`).
- An **outbox**: sending works offline and goes out when the connection is back.
- **Undo send.** A sent message waits in the outbox for 10 seconds (a setting) before the send call;
  "Undo" in that window takes it back to the editor. Nothing has reached the server, so the undo is
  certain.

## 6. Storage

- Per-user folders by the XDG Base Directory spec (`$XDG_DATA_HOME/my-mail`, cache in
  `$XDG_CACHE_HOME/my-mail`, settings in `$XDG_CONFIG_HOME/my-mail`), which the Flatpak sandbox
  maps into the app's own folders.
- **SQLite** (`rusqlite`, bundled SQLite): accounts (without secrets), folders, message headers,
  flags, the sync state (delta links), the outbox. Schema changes are numbered migrations.
- **The database** (`crates/store`) is `$XDG_DATA_HOME/my-mail/mail.db` (an unset, empty or
  relative `XDG_DATA_HOME` means `$HOME/.local/share`, as the spec says). Directories the store
  creates are `0700`, the database and its `-wal`/`-shm` files `0600`; an existing `my-mail`
  directory and existing files lose any access for others, while a directory the caller only
  pointed the store at keeps its mode (the store changes no permission it did not set). The
  directory and the database must belong to the user running my-mail (the effective uid), and the
  database and its side files are never symbolic links (`O_NOFOLLOW`, `SQLITE_OPEN_NOFOLLOW`);
  both are typed errors and nothing is changed. Each file is checked and tightened through the
  one descriptor it was opened with (`fstat`, `fchmod`), never by path twice; a side file that is
  not a plain file or is someone else's is refused too. Logs never carry the database's path. The
  connection runs in WAL mode with `synchronous=NORMAL`, except the account writes that go with a
  keyring write (adding, confirming, marking or unmarking a removal, deleting), which run with
  `FULL` so a power cut cannot undo one and keep the other; foreign keys on, a 5 s busy timeout,
  SQLite's defensive mode and an untrusted schema. The schema version is `PRAGMA user_version`
  and `PRAGMA application_id` marks the file as ours ("myML"); each migration runs in its own
  transaction with the version it sets. A file that is not SQLite or is damaged, another
  program's database, or one from a newer my-mail is refused with a typed error carrying its
  path and is never changed; the interface offers to move a damaged or foreign file aside, and
  the store never deletes anything by itself. Read-only and full disks are typed errors too.
  Accounts are keyed by a random id of ours (a GUID that keys everything the database keeps about
  the account) and are unique by directory and user (`tid`, `oid`), which is how "already added"
  is recognised. The keyring entry is filed under that identity (`<oid>.<tid>`), not under our
  id, so it is found again after the account is added anew or the database is replaced. An
  account's kind (work or personal) follows from its `tid` and the schema refuses a row that
  says otherwise. A removal waits in the row (`removal_pending`) until it is final, so a crash in
  the undo window leaves the account hidden and the core finishes the removal at the next start
  (§5, "Accounts in the core").
- **One connection on a thread of its own.** The store owns a single SQLite connection on a
  dedicated thread (`my-mail-store`) that takes requests from a bounded channel one at a time and
  answers each through a one-shot channel; the async API only awaits channels. Chosen over
  `spawn_blocking` per call: no runtime thread ever blocks on the disk, requests are serialised
  without a lock around the connection, prepared statements stay cached, and the store works from
  any runtime. One writer is all a mail client needs; if reads ever wait noticeably behind sync
  writes, read-only connections can be added beside it (WAL lets them read during a write).
  The connection caches up to 256 prepared statements: the list's queries differ by view, and each
  is prepared once.
- **Settings** (2026-12-22, `crates/core/src/settings`) are one JSON file a person can read,
  `$XDG_CONFIG_HOME/my-mail/settings.json`: `folder_pane_width` and `list_pane_width` (left out: the
  design's), `folder_pane_shown`, `density` (`comfortable`, `compact`), `previews`, `conversations`.
  It is read before the first frame, forgivingly: a value that is missing or makes no sense is the
  default, and an unknown one is kept when the file is written, so an older my-mail does not lose a
  newer one's. A change is written half a second later (dragging a pane writes once) and at the
  latest when the core stops, to a new file renamed over the old one; a symbolic link stays a link.
  A file that cannot be read, or is not a JSON object, is kept as `settings.json.old`. No fault here stops my-mail: it is
  logged without the path, and the settings last until the core stops. The sort of a list is not
  kept: DESIGN asks for it nowhere, so every list opens newest first.
- **Folders and messages** (migration 2, 2026-12-15). Every new table is `STRICT`; everything an
  account has goes with it (`ON DELETE CASCADE`).
  - `folders`: our id (`INTEGER PRIMARY KEY AUTOINCREMENT`, so an id is never reused and a list or
    an interface row holding an old one never lands on another folder), the account, Graph's id
    (unique per account), the parent's Graph id (the tree is built in my-mail-model's
    `folder_tree`, which places cycles and unknown parents too), the name, the role (`inbox`,
    `drafts`, `sent_items`, `deleted_items`, `junk_email`, `archive`, `regular`; at most one folder
    per role and account: a folder that takes a role takes it from the one that had it) and the
    server's unread and total counts.
  - `messages`: what the list shows (my-mail-model's `MessageSummary`): conversation, from and
    sender (name and address, both or neither), subject, preview, received and sent times, read,
    draft, flag (not flagged, flagged, complete), importance, attachments, meeting message kind,
    Focused or Other, size (`-1` when unknown: Graph's message has no size, so every message sorts
    as smallest until one is known). Two keys are stored for the sorts: the correspondent
    (ASCII-lowercased name, or address; for Sent Items and Drafts the first To recipient, as
    Outlook does) and the subject without its `Re:`/`Fw:` markers in 17 languages. A message is
    unique by account and Graph id: Graph's immutable ids (§5) keep a message's id when it moves,
    so an upsert of a known id in another folder *moves* the row and it keeps our id.
  - The folder pane (migration 3, 2026-12-22): `favourite_folders` (a folder and its position; an
    added one goes to the end), `collapsed_accounts` and `collapsed_folders`. They are in the
    database and not in the settings file because they name folders by our ids and go with them.
  - `missing_messages` (migration 4, 2026-12-22): the messages a folder's sync heard of and could not
    read, with how often they were given up and when to ask again (§5).
  - `recipients`: To and Cc, in order, at most 1000 of each a message (`MAX_RECIPIENTS`), with a
    lowercased address key. The list shows the first three To and the count.
  - `account_addresses`: the account's own addresses (its primary address when added; aliases
    through `set_account_addresses`), for the "To me" filter. Matching is ASCII case-insensitive:
    the local part may be case-sensitive by RFC 5321, but Exchange treats it as not, and so does
    every client.
  - Indexes: one per order, each **covering** the columns the filters and conversation grouping
    read, so a filtered window seeks and filters inside one index without touching the table:
    by date (`folder_id, received_at, id`, + conversation, read, flag, attachments, Focused),
    by conversation, by correspondent, by subject, by size; a partial index of unread messages
    (`WHERE is_read = 0`, which also counts "Other · 3" without a scan) and one of flagged messages
    across folders (`WHERE flag = 1`, the Flagged favourite). The tests check every query's plan
    (`EXPLAIN QUERY PLAN`): no window sorts in a temporary B-tree, keys turn into index seeks, and
    the count of a whole list reads one index in order.
- **Sync state.** `folder_list_sync` (per account) and `message_sync` (per folder) keep the delta
  cursor (opaque text, `next` while a round is in progress, `done` when it ended), the time the last
  round ended, and whether a **full pass** is open. A page is applied in one transaction with the
  cursor it ends at, so a crash between pages resumes at the next page. A full pass (the first
  sync, and every start-over after Graph says the delta link expired) stamps every row it sees
  with the pass number (`sync_mark`, from a global counter in `sync_passes`); when its last page
  arrives, the rows of that folder (or account) the pass did not see are deleted. So a start-over
  keeps our ids (and with them the interface's rows and, from M4, the changes waiting to go out),
  and nothing disappears in the middle of a pass. A stopped pass resumes after a restart: the pass
  stays open in the table. The two places M4's pending changes have to hook into (an upsert must
  not overwrite a local change not yet sent; the end of a pass must not delete a row a pending
  change created) are marked `M4:` in `crates/store/src/messages.rs`.
- **Counts.** A folder's counts are counted here (from `messages`) once its messages are synced
  (a round has ended and no full pass is open); before, the server's counts from the folder list
  are shown (`FolderCounts::from_server`). The collapsed account shows its Inbox's unread count
  (Outlook does; DESIGN §3.1). The favourites count every account whose removal is not pending:
  All inboxes (unread), Flagged (flagged messages outside Deleted Items and Junk Email) and Drafts
  (the total).
- **The message list** (`list_count`, `list_window`): a `ListView` (folder or favourite; filter
  All, Unread, Flagged, To me, Has files; Focused, Other or both; sort by date, from, subject or
  size, either direction; conversations or messages) is read a window at a time, at most 1000
  rows (`MAX_WINDOW`). Conversations are grouped only when sorting by date in a folder or All
  inboxes (Outlook does the same: a conversation has no single sender, subject or size); Flagged
  and Drafts are always single messages. A conversation's row is its newest message that matches
  the filter and the Focused/Other choice ("filter first, then group", so Unread shows a
  conversation by its newest unread message), with a summary (count, unread, up to four
  participants from its 200 newest messages, flagged, attachments, high importance). Equal sort
  keys fall back to the time and then our id, so every order is total and stable.
  - **Keyset, not offset, for scrolling.** Each row carries its `RowKey` (sort value, time, id);
    the next window starts `After` the last key (or `Before` the first), which is an index seek:
    the cost of a window does not grow with how far down it is, and a row deleted meanwhile does
    not shift the list (a key stays a position even when its row is gone). Offsets exist for
    jumps (the scroll bar dragged to the middle, `Home`, `End`): `Offset(n)` from the top and
    `OffsetFromEnd(n)` from the bottom, so a jump costs at most half the list. The interface keeps
    keys, and an offset only where the user jumped.
  - All inboxes and Flagged are one `UNION ALL` per folder under one `ORDER BY`: each part reads
    its folder's index in order and SQLite merges them (`MERGE (UNION ALL)`), with no sort.
  - Measured on the owner's Fedora machine (release build, `cargo bench -p my-mail-store --bench
    list`: an Inbox of 100 000 messages, 170 050 in all, 106 MB; medians of two runs): a window of
    100 rows 0.7–1.0 ms (messages) and 1.7–2.1 ms (conversations), 4.3–4.6 ms with "To me";
    scrolling the whole Inbox window by window 1.7–1.9 ms a window (p95 under 3 ms); a count
    1.6–3.4 ms (messages) and 4.8–5.8 ms (conversations); a jump 10 000 rows deep 6 ms, to the
    middle of the conversations 18 ms (an offset has to step over every row before it, which is
    why scrolling never uses one); the folder pane's counts 3–5 ms. The first sync wrote 14 000
    messages a second.
- **Removing an account** deletes its mail first, while the account is hidden (its removal
  pending), in transactions of 5000 messages (`PURGE_CHUNK`, about 65 ms each), so a large
  mailbox does not hold the store, and the other accounts' lists, for the 2 s that 150 000
  messages take; a crash in between leaves the
  account pending and its removal is finished at the next start. The rest goes in one transaction
  by cascade.
- **Bodies and attachments** as files next to it, by content hash.
- **Search:** a local **SQLite FTS5** index, in the same database, over subject, people, body text
  and attachment names; for mail not cached locally the server's `$search` (KQL) fills in. One
  search box, both sources. FTS5 keeps one store and one transaction per change (§6.1).
- A per-account "keep mail offline for N months" setting bounds disk use.

### 6.1 Search

`crates/search` (`my-mail-search`, 2026-12-22) owns the language of the search box, the local index and
the server's query. It has no network, no thread and no state: the store calls it on its own thread and
inside its own transactions. It is not wired to the store yet (D1).

**The language.** `Query::parse` reads whatever is typed; nothing is an error. Every item keeps its place
in the text (filters as chips), `Query::complete` says what can be offered at the cursor, and items are
written back as text that reads the same.

| Typed | Meaning |
| --- | --- |
| `budget` | the word and the words that begin with it; `"budget"` only itself |
| `"plan b"` | the words in a row; a quote not closed yet is still being typed |
| `-draft`, `NOT draft` | not this word, phrase or filter |
| `from:` `to:` `cc:` `subject:` `attachment:` | in that part only; `from:me` is any of the user's addresses |
| `has:attachment`, `is:unread`, `is:read`, `is:flagged` | |
| `in:` `account:` `category:` | by name; folders by role too (`in:sent`, `in:trash`) |
| `before:` `after:` `on:` | `2026-12-22`, `22.12.2026`, `22 dec`, `december`, `2025`, `monday`, `last week`, `last 7 days`, `7 days ago`, `7d` |
| `larger:` `smaller:` | `5MB`, `300kb`, bytes |

| Decision | Why |
| --- | --- |
| Outlook's and Gmail's names are both known (`received:`, `size:>5mb`, `filename:`, `older_than:`, `hasattachments:yes`) | People type what they know. One name of each is offered. |
| All items must be true; several `from:`, `in:`, `account:` or `on:` mean any of them | A message has one of each, so "and" would find nothing. |
| No `OR` and no parentheses: they are words | Not asked for, and rarely typed in mail. It can be added without changing what exists. |
| A filter without a value that makes sense limits nothing and is reported (`Unfinished`) | The results do not vanish while `is:unr` is typed; `is:banana` can be marked as wrong. |
| `after:` includes its day, `before:` does not | As in Gmail; together they split time without a gap. |
| `5/6/2026` is 5 June unless the caller says `DateOrder::MonthFirst` | The interface knows the user's locale, this crate does not. |

**The index** is an FTS5 table without a copy of the text (`content=''`, `contentless_delete=1`) with the
columns subject, sender, To, Cc, body and attachment names, beside `search_documents` (which message a
row is) and `search_categories`. A message that is deleted leaves the index by a foreign key and a
trigger. A message whose subject, people, time or body changes is indexed again as a whole; moving it or
its flags changes nothing here, because those are conditions on `messages`.

| Decision | Why |
| --- | --- |
| The text is folded in Rust (`fold`) and SQLite only splits at spaces (`tokenize='ascii'`) | One function decides for the index, the query and the highlighting, so what is found is what is marked (a property test holds them together). `unicode61` keeps the dotless `ı` apart from `i`, so `ısparta` and `ISPARTA` would not find each other, and takes a Chinese or Japanese sentence for one word. |
| Folded: case, accents, `ß`/`ss`, `ı`/`I`/`İ`/`i`, Arabic vowel marks and letter forms, Hebrew points, full-width forms | People type without them. `Müller` is found by `muller`, not by `mueller`: the second spelling would also find words it is not in. |
| Chinese, Japanese, Thai, Lao, Khmer and Burmese give one token a character, searched as a phrase | Any part of a sentence is found without a dictionary. |
| A row's number begins with the second the message was received in, and three more bits | FTS5 reads rows in the order of their numbers: the newest matches come first without sorting, and a search stops when the window is full. Rows numbered 1, 2, 3 would take 15 % less space but put the last synced first; 20 bits would take 26 % more. |
| `prefix='1 2'` | Without it the first letters typed are the slowest searches. `'2 3'` is a third larger and leaves one letter slow; without it, three letters cost up to the times below, less for real words. |
| Not `trigram` | It would find the middle of a word, for several times the size, and nothing under three characters. Attachment names, where people remember the middle, are indexed with their parts set apart too (`Invoice2026_finalVersion.pdf`: `2026`, `version`). |
| Positions are kept (`detail=full`) | Phrases need them, and every search in Chinese or Japanese is a phrase. Without them the index would be half as large. |
| Newest first; `search_best` ranks by `bm25` with the subject and the sender weighing most | Mail is looked for by when. Ranking has to read every match. |
| Snippets and matches are positions, computed from the text shown | The index holds no text, and the interface draws its own emphasis. |
| Bodies as `my_mail_sanitize::plain_text` gives them, at most 1 MiB | The text people read: no styles, scripts or addresses of links. |

Measured on the owner's Fedora machine while it was busy with other builds (load 60 on 24 threads, so an idle one
is faster), `cargo bench -p my-mail-search --bench index`: 100 000 made-up messages, 289 MB of text, medians in
milliseconds. The words are denser than a real language (a start of three letters is in 73 % of the
messages), so typing is measured at its worst.

| | matches | first 50 | count up to 1000 | best 50 |
| --- | --- | --- | --- | --- |
| a very common word | 81 797 | 0.06 | 0.4 | 353 |
| a rare word | 95 | 0.06 | 0.06 | 0.2 |
| one letter, two letters | 99 789 | 0.05, 0.08 | 0.3 | 407 |
| three letters, four letters | 72 684 | 177, 77 | 158, 97 | 616, 373 |
| two common words | 65 209 | 21 | 21 | 314 |
| a phrase of common words | 4 180 | 0.2 | 13 | 108 |
| a sender | 196 | 5.6 | 15 | 55 |
| only an exclusion | 18 203 | 28 | 25 | 33 |
| a common word, unread, in one month | 242 | 5.6 | 8.3 | 15 |
| a common word and a condition nothing meets | 0 | 41 | 73 | 87 |

The index takes 341 MB, 1.2 times the text. Filling it takes 0.8 ms of processor time a message, one by one or
in a first sync (1200 a second); give it batches, because FTS5 writes out what it collected whenever a message
is older than the one before. 50 snippets take 18 ms.

The alternatives, from 20 000 of the messages (58 MB of text), optimized; the searches ask for the first 50:

| | MB | a second | common word | 1 letter | 2 letters | 3 letters |
| --- | --- | --- | --- | --- | --- | --- |
| **chosen** | 68 | 1715 | 0.01 | 0.01 | 0.01 | 26.99 |
| only seconds in the number | 66 | 1643 | 0.02 | 0.02 | 0.02 | 14.51 |
| 20 bits below the second | 86 | 1760 | 0.02 | 0.02 | 0.02 | 23.23 |
| rows numbered 1, 2, 3 | 58 | 1779 | 0.02 | 0.01 | 0.02 | 26.80 |
| no prefix index | 43 | 1891 | 0.01 | 144.99 | 87.41 | 13.79 |
| `prefix='2'` | 59 | 1598 | 0.01 | 65.46 | 0.01 | 33.57 |
| `prefix='2 3'` | 89 | 1397 | 0.02 | 28.83 | 0.02 | 0.02 |
| no positions (`detail=column`) | 34 | 1882 | 0.02 | 0.02 | 0.03 | 10.69 |
| `unicode61`, text not folded in Rust | 69 | 2760 | 0.01 | 0.01 | 0.01 | 9.60 |
| the same with a copy of the text | 130 | 2504 | 0.02 | 0.02 | 0.02 | 9.71 |
| `trigram` | 187 | 1546 | 0.04 | finds nothing | finds nothing | 1.29 |

FTS5 is fast enough, so Tantivy is not needed.

**The server's query** (`Kql`) is written from Microsoft's documentation and has not been run against a
mailbox yet; the live test comes with M6. `AND`, `OR` and `NOT` are always written, because a space means
*and* in SharePoint's KQL and *or* in Exchange's. Only the properties Graph lists for messages are used.
What cannot be said is reported with its reason (`Unexpressed`): the folder and the account are chosen by
asking the right mailbox and folder (`AskThere`); read, flagged and category are checked on the messages
that come back, and dates too, which are asked for a day wider because the documentation does not say in
which zone a mailbox's day begins (`FilterResults`); addresses and words with punctuation match whole
words only (`WholeWords`). A search returns at most 1000 messages, by the time they were sent.

## 7. Showing mail safely

- Plain text is shown as text.
- HTML is **sanitised in Rust** (`crates/sanitize`, with our allow-lists) before the interface sees
  it; how, and what is decided there, is in §7.1.
- It is rendered by **Qt WebEngine** in a dedicated profile: JavaScript off, plugins off, no local
  file access, a strict Content-Security-Policy, and a request interceptor (the C++ shim) that blocks
  every network request unless the user allowed remote content for this message or sender.
- Links show their real target before opening and open in the system browser.
- Attachments are never opened automatically.
- **Everything else the interface shows is plain text.** Every QML element that shows text sets
  `textFormat: Text.PlainText`, so a subject or a sender's name that looks like HTML is shown as
  written and loads nothing. Styled, rich, auto and markdown text are never used: text that mixes
  weights (a name in bold inside a sentence) is drawn as separate plain runs.
  `app/tests/qml.rs` (`every_text_is_plain`) enforces it.
- **The QML engine loads nothing on its own** (`app/shims/engine_policy.cpp`). A URL interceptor
  sees every URL before it is loaded (QML, JavaScript, qmldir, and every `source` an image, font,
  loader or text image is given) and lets through only `qrc:` (our resources), `image:` (image
  providers backed by Rust) and the QML, JavaScript and qmldir files of Qt's own modules under
  Qt's QML directory. Any other file, `data:`, `http:` or `https:` URL fails without being read.
  Network requests that remain (`XMLHttpRequest`) are refused before a connection is opened, and
  the import path is only our resources and Qt's QML directory. `app/tests/network_policy.rs`
  runs it in a real engine: no connection, no file opened (they are FIFOs, which show a reader).
- **Mail images reach QML only through a Rust image provider** (`image://`, M3). Inline images,
  remote images the user allowed, avatars and attachment previews are fetched, checked and decoded
  in Rust: a limit on the encoded size, on the decoded width and height (so a small file cannot
  expand to gigabytes of pixels) and on the formats decoded. QML gets only the provider's address,
  never a file path or a remote URL.
- **Processes the application starts get the user's environment back.** `main` sets
  `QT_QPA_PLATFORMTHEME=generic` for Qt (§9) and records the user's own value first
  (`LaunchEnvironment`). Links and files are opened through the freedesktop OpenURI portal over
  D-Bus, so no process inherits anything; a command the application ever has to spawn calls
  `LaunchEnvironment::restore_for` on it, so a browser or viewer it opens does not run with
  Qt's generic theme. Nothing is spawned today.

### 7.1 The sanitiser

`my_mail_sanitize::sanitize(html, policy)` returns the message's HTML, its style sheet and a typed
report. It never fails and does no I/O; it is CPU work, so the caller runs it in `spawn_blocking`.

**How it works.** html5ever builds the tree a browser would build. Our writer walks it and writes
only what is on the allow-lists; every value (addresses, CSS, classes) is read, checked and written
anew, never copied. The result is then parsed and written again until nothing changes, and ammonia,
with the same allow-list, must leave it unchanged too. So the viewer's parser sees the tree that was
checked, and markup that means something else when it is parsed a second time (mutation XSS) does not
survive. From the fifth round on, a value that still changes is left out, so one bad address costs
itself and not the message. Should the markup not settle in eight rounds, or take too much work, only
the text is shown.

**The viewer's part** (M3): load `Sanitized::page` (it carries its own Content-Security-Policy),
answer `my-mail-cid:` URLs (`content_id_of`) from the parts of the message shown and nothing else, let
the request interceptor refuse everything but that scheme, `data:` pictures and, when allowed,
`https:`, and treat every navigation as a request to open the link in the browser. The page's policy
alone is not enough for the last two (checked in Chrome): under it a `<meta http-equiv="refresh">` still
navigates and the host of an `<iframe>` still gets as far as setting up a connection. The sanitiser
removes both elements; the interceptor and the navigation handler must refuse them as well, so that
neither depends on the other.

| Decision | Why |
| --- | --- |
| Our own writer, ammonia second | ammonia cannot clean `<style>` elements, count what it blocked, list links or limit work; as a second opinion it guards against our mistakes. |
| SVG and MathML are removed whole, wherever they are | They have scripts, links and animation of their own, and nearly every published sanitiser bypass needs them. Mail shows pictures with `img`. |
| `position` and its offsets, `z-index`, `transform` and negative margins are removed; `text-indent` may go 200 px and letter spacing 5 px below zero | A message cannot place one part over another at will (a false button over a real one). Outlook's lists need hanging indents. The interface itself is not in the page, so it cannot be covered. |
| A box lower than 10 px cuts off what does not fit (`overflow: hidden` is added, `visible` removed); `opacity` below 0.1 becomes `visibility: hidden` and any other is removed; text colours that cover less than a tenth are removed | An unseen link must not lie over what follows it. Not covered: taller boxes with too much in them, zero widths and line heights still let content spill over its neighbours, as in every browser. So the interface must show a link's real target before it opens. |
| `body` becomes the element `my-mail-body`; in the page every selector of the message ends in `:where(my-mail-body, my-mail-body *)`; ids and classes that start with `my-mail-` are removed | A message cannot style or name anything of ours. `:where` adds nothing to a selector's weight, so the message's rules win over each other and over the page's own (`:where(:any-link)`) as they should. `@scope` was tried first: in `@scope (my-mail-body)` a rule for `body` matches nothing, and in `@scope (body)` the message reaches our `<body>`. `:where` also needs no recent Chromium (88; Qt 6.12 has 140). |
| Rules for `prefers-color-scheme` are removed | A message with colours of its own is shown on white paper in both themes (DESIGN §3.1). |
| Allowed pictures load over HTTPS only; `http:` addresses are asked for over HTTPS | Everyone on the way could see what is read and change it. Browsers do the same with pictures in secure pages. A server without HTTPS shows nothing. |
| Pictures on the user's own machine or network (`localhost`, private addresses, `.local`…) never load | A message must not send requests to the user's router. |
| Tracking pixels (at most 1 × 1, or hidden) are counted as remote content and never load, even when pictures are allowed. Size and visibility are read from attributes, `style`, rules for one name, class or id, and hidden elements around the picture; backgrounds of 1 × 1 boxes count too | They show nothing; their only use is to report the reader. Not recognised: pixels sized by longer selectors or `@media`, pixels stretched to a visible size, and hidden pictures in a message that has a rule to show something (`display: block`), since they can be its variant for narrow windows. |
| No picture and no `display` in `:hover`, `:visited`, `:active` and `:focus` rules, no rules for print (`screen` becomes `all`), no `<details>` | They would load a picture when the reader does something, and tell the sender. A message is printed as it is shown. Remaining: a rule for another width can show a picture when the window is resized or the paper is narrower; messages that adapt to their width need these. |
| No rules that ask for the height or orientation of the window | The view is as high as the message, so such a rule could change what it asks about, back and forth. |
| `srcset` and `<picture>` are reduced to one address | Fewer requests; the same picture. |
| `cid:` becomes `my-mail-cid:` | A scheme that only our handler answers; `cid:` is left to nobody. |
| `data:` only for PNG, JPEG, GIF and WebP whose bytes start as that format does, up to 2 MiB | An SVG is a document. Larger pictures belong in an attached part. |
| Links keep `http`, `https`, `mailto` and `#place`; not `tel:`, `cid:` or relative ones | Nothing here answers the others, and mail has no base address. |
| A link's name and password (`https://bank.example@evil.example/`) are removed; `mailto:` keeps only the recipients, subject and text, and `mailto://…` is no address | The first exists to be misread; `attach` would add the user's files. |
| Links inside a link (in a table, say) stay and are all in the report; text belongs to the innermost | That is where a click goes, and leaving the inner one out would send the click elsewhere. |
| `Link::claims` tells when any word of a link's text shows another place than the one it goes to: a web address, or a word that ends in a known public suffix. Hosts of one owner are the same place (`shop.example.com`, `www.example.com`), by the public suffix list (the `psl` crate, compiled in: `a.github.io` and `b.github.io` are two owners). Targets are ASCII (`xn--`) | The interface can show the difference, and no look-alike letter hides in an address. Text the message hides is left out of `Link::text`, and both readings are checked. A sentence without its space ("Yes.No") can be reported too: better told than not. Not recognised: text hidden or joined by longer selectors, by layout (floats, flex) or by its colour, and addresses in pictures. The list is as old as the crate, so `cargo update` keeps it current. |
| Directional overrides (U+202D, U+202E) and `<bdo>` are removed; marks and embeddings stay | They show text backwards. Right-to-left mail does not need them. |
| `role` and `aria-*` are removed, except `role="presentation"`/`"none"` and `aria-hidden="true"` | A message must not tell a screen reader something other than what is on the screen. |

**Limits** (`Limits`): 8 MiB of HTML, 6 MiB of result, 100 000 elements, 256 levels, 512 KiB of style
sheets, 256 attributes in a tag. Beyond them the message is cut or loses markup, and
`Report::limits` says which one was reached, so the interface can tell the reader that text is
missing. The size stays at 8 MiB because pictures inside the HTML make honest mail that large, and the
target holds there: none of the messages made to be slow takes more than about two seconds.

Time and memory follow the size because of what the parser is not given: tags nested too deep, all but
the first 256 attributes of a tag and those nobody reads, comments, and end tags that end nothing (for
each, html5ever would look through every open element; a test compares the trees with and without
them). What is left is counted: the tree builder has 40 million steps for all rounds together; a thread
of 1500 replies takes about a twentieth of them in each of its two or three rounds. A message that needs more is shown as text, which is
taken from its tokens without building a tree. ammonia puts text together in quadratic time when it
comes in many pieces (a message full of `&` or of short lines), so it is shown the text in one piece.
Ordinary mail takes milliseconds and the slowest messages made to be slow one to two seconds, with
about 110 MB at most: one more reason for `spawn_blocking`. `cargo bench -p my-mail-sanitize` has the
numbers.

**Plain-text bodies** do not come here: they are shown as text by the interface, without the web view.

## 8. Writing mail

- The editor is a Qt Quick `TextArea` in rich-text mode, backed by `QTextDocument`: bold, italic,
  underline, lists, links, quotes, colours, pasted HTML reduced to what the editor supports.
- It is sent as HTML with a plain-text alternative.
- Replies and forwards quote the original; signatures per account.

### 8.1 The rules of writing (`crates/compose`)

Everything between the editor and the provider that needs no network, storage or Qt. The core keeps
the drafts and the sync engine sends them; both ask this crate what a draft becomes and what may
happen next.

**The body has three parts, kept apart**: what the user wrote (`Fragment`), the signature and the
quote. The interface shows the signature and the quote below the editor, not inside its document. So
swapping the signature when From changes, or taking the quote out, cannot touch a word the user wrote:
there is nothing to look for in the text. A signature the user changed or removed in this message is not
swapped (`DraftSignature`). In the message the parts are three `div`s with the classes `mail-text`,
`mail-signature` and `mail-quote`; `SavedBody::read` takes a server draft apart by them, and gives all
of it as the user's text when another program changed that order. An empty `mail-signature` says that
the user took the signature out, so opening the draft does not bring it back.

**From the editor.** `QTextDocument::toHtml()` writes its own dialect: a `<style>`, fonts on `<body>`,
six margins on every paragraph, quotes as margins of 40 px on both sides, two `style` attributes on a
formatted list item. `Fragment::from_editor` reads that into a small model (paragraphs, lists, quotes,
tables, pictures, runs of text) and writes the model anew as mail HTML and as plain text.
`for_editor` goes the other way. `tests/corpus` has documents written by Qt 6.12, what is expected of
them, and the same after another trip through a real `QTextDocument`, which must change nothing.

What the interface has to do for it:
- give the editor's quote button margins of 40 px left and right (what Qt makes of `<blockquote>`), and
  40 px or an indent on the left alone for plain indentation;
- name every picture in the editor by a `src` it can turn into a `PictureSource` and back;
- paste HTML through `Fragment::from_paste` and `for_editor`, never straight from the clipboard;
- pass a link's address through `link_target`;
- underline the word of "Did you mean to attach a file?" by looking for `Mention::phrase` in the
  editor, whole words in any case, past the first `Mention::occurrence` of them.

What whoever keeps the draft has to do:
- make a `SavedState::created` from the draft as the program made it, and tell it with `added` what the
  program puts in later (the quote, the files of a forwarded message). Everything that differs from
  that is the user's and is saved, a changed quote and an added recipient too;
- after a save that failed call `failed`, or `not_begun` when certainly no request was made. After
  `failed` the next save is `Save::Everything`: the server may have what the user has deleted since;
- turn `Quote::take_embedded`, `Converted::embedded` and `SavedBody::embedded` into attachments with
  those Content-IDs;
- call `Fragment::with_picture_widths` before sending;
- report an upload that failed for good with `OutboxItem::fail`;
- not save over a draft whose `written.is_cut` is set.

| Decision | Why |
| --- | --- |
| The editor's HTML is read into a model and written anew, not cleaned up | Nothing Qt adds can slip through, and the plain text, the way back into the editor and pasted HTML come from the same model. |
| A line is a `div`, an indented one a `p`; margins only on `p`, lists and `blockquote`; `align` and `bgcolor` as attributes; no classes on text | Outlook for Windows lays mail out with Word, which ignores margins on `div`; Gmail and Outlook write lines as `div` themselves. |
| The font again on every table cell | In Outlook a table does not take the font of what is around it and falls back to Times New Roman. |
| A picture without a chosen size gets its own width, at most 640 px | Outlook ignores `max-width` and would show a photo as large as it is. |
| HTML of other programs is read with its style sheet: selectors of names, classes and ids, one inside the other, outside `@media` | Outlook writes margins and colours as classes (`p.MsoNormal`); without them an opened draft gets blank lines between its lines and shows what was hidden. The sheet is the sanitiser's, so its rules are allow-listed. |
| 11 pt is not written on text | It is the message's own size, which Outlook repeats on every paragraph. |
| Arial, 11 pt, on each part; no colour | Without a font Outlook shows Times New Roman. Black on white is left out so that dark mode works for the reader. Black on a highlight stays. |
| A link has no colour or underline of its own | Qt writes its theme's link colour into every link, and the reader's program has its own. A colour the user gave to a link is lost with it: the two cannot be told apart. |
| Fonts other than monospaced are dropped | The editor offers none. |
| Pasted HTML loses sizes, fonts, colours and pictures | As drawn (DESIGN §3.2). The colours of a page belong to it: white text from a dark one would be unseen. |
| Links go to `http`, `https` and `mailto` only | The same as in shown mail (§7.1): others would be removed at the other end. |
| Content-IDs are random | A file or computer name in one would leave with the message. |

**The quote** is the sanitised original as it was, not what the editor could hold of it. It is changed
only when the user asks to (`Quote::to_fragment`, `Quote::edited`). Its style sheet goes into the
message's `<head>` with `.mail-original` in front of every selector, since Gmail and Outlook do not read
the `:where()` of the viewer's page. Rules that match nothing in the quote and `url()` are left out, and
the rest is written in `<style>` elements of at most 8192 bytes: Gmail drops a longer one, and one with a
picture in it. What a rule hides is marked `display:none` on the element too, for programs that read no
sheet. Pictures inside the HTML (`data:`), which Gmail and Outlook do not show, become parts of the message.
Pictures on the web stay in it as addresses, for the recipient's
program to block or show; tracking pixels do not. my-mail itself loads none of them: the interface shows a
quote through the sanitiser with remote content blocked, like any message.

| Decision | Why |
| --- | --- |
| A reply says "On Mon, 14 Dec 2026 at 09:58, Mara Weber wrote:"; a forwarded message has From, Sent (with the time zone), To, Cc and Subject | The first is for orientation, the second is a record. The date is in English and unambiguous: whoever reads it has other settings than the user. |
| "Reply" to a mailing list that sets `Reply-To` to itself, alone or beside the author, goes to the author; "Reply all" goes to both (2026-12-22: also with the author beside it, as Mailman writes it) | A private answer sent to a whole list cannot be taken back. With a third address in `Reply-To` it is meant and stays. |
| A reply to the user's own message goes to the people it was sent to, unless `Reply-To` names somebody else | That is who the conversation is with. A contact form writes to its owner in their own name, and only `Reply-To` says who filled it in. |
| A name with an `@` in it is not shown as the name: the address is, on the chip and above a quote | `ceo@example.com <x@evil.example>` must not look like an answer to the first. |
| From 20 people in To and Cc, `large_audience` gives their number | DESIGN §3.2. It is said while writing, not asked on sending. |
| Limits: an original is quoted up to 100 000 lines or elements and 6 MiB of HTML (`Quote::is_cut` says so); a draft is opened with limits large enough for the longest text and the longest quote | A plain original of 8 MB took seconds and gigabytes, and a draft longer than a message may be from outside came back without its quote. |
| Subjects get one `Re:` or `Fw:`, whatever markers were there | As Outlook does. |
| A text that is no address stays in its field as an invalid entry, however long; a comment becomes the name or part of it; a quotation mark or bracket that is never closed is plain text | Nothing typed or pasted is dropped without a word. Only the name in front of a group's or header's addresses (`To:`) is. |
| `Weber, Mara <…>` without quotes is one person only when it is alone or the list uses semicolons | Outlook copies names like that. With commas between recipients it could be two, and losing one is worse than a chip to remove. |
| Addresses are compared without regard to case, domains in their `xn--` form | Two spellings of one mailbox would get two copies. |

**The outbox** (`OutboxItem`) is a state machine without a clock or I/O: held (undo) → queued → sending →
sent, with failed, taken back and **unknown**: the request went out and no answer came. An unknown
message is never tried again by itself. It is looked for on the server first, and goes out once more only
when it is proven not to have been sent (its draft is still there and the request cannot be under way) or
when the user decides so, knowing that it may arrive twice. The sync engine must
1. write the item down after `begin` and before it makes the request,
2. report every answer with its attempt, however late,
3. pass every stored item through `OutboxItem::restored` when the program starts: one that was being sent
   becomes unknown, one that was held goes out.

A message whose file cannot be uploaded fails before any attempt (`OutboxItem::fail`). Eight attempts
without a word to the user, then it is failed; being offline or signed out costs none. A
property test plays random orders of events (lost and late answers, restarts, undo) against a server
that counts copies.

Not here: reading `Message-ID`s from the server, uploading, MIME for providers other than Microsoft's,
and suggestions while typing an address.

## 9. The interface

- Qt Quick Controls with the **Basic** style only as a foundation; every visible control is ours
  (`qml/Controls/`), so nothing changes with the platform.
- One `Theme` singleton holds the design tokens (colours, spacing, radii, type sizes, motion), in a
  light and a dark set; it follows the system's light/dark preference unless the user picks one.
- Qt runs with its own `generic` platform theme, never a desktop's; light/dark, contrast and
  reduced motion come from the freedesktop Settings portal, read by the core (DEVELOPMENT.md).
- Fonts are bundled, so text looks and measures the same everywhere.
- Keyboard first: every action has a shortcut, the list works without a mouse.
- **The command palette** (`Ctrl+K`) lists every action the core offers in the current context,
  with its shortcut. The list of commands is the core's (Rust), so palette, menus and shortcuts can
  never disagree; QML only filters and shows it.
- **Density**: comfortable and compact rows, a setting; both come from `Theme` tokens.
- The visual language and every screen's layout: `docs/DESIGN.md`.
- Accessibility: every control has an accessible name and role; contrast checked in both themes.
- **English only** (the owner's decision, 2026-12-15): one interface language, no translations and
  no translation tooling.

### 9.1 How the views reach the core

The views never decide; they draw a core object's properties and call its invokables. Each view
takes the objects it needs as `required property` values, so it can be tested with stand-ins
(`app/qml/tests/mock/`) and the real application hands it the bridge's singletons. The bridge
registers each object below as a QML singleton of the `MyMail` module (`cxx-qt`
`#[qml_singleton]`, the way `Session` is); `Main.qml` passes them in. The QML tests register the
stand-ins under the same singleton names (`mock/singletons/`), and `tests/qml.rs`
(`the_stand_ins_match_the_real_objects`) fails when a stand-in's properties, signals or invokables
(with their types) differ from the real object's.

Words that are fixed by DESIGN §3 and §6 live in the views. Words that carry data (an address,
a name, an error code) and every decision come from the core. Pure presentation state stays in
QML: hover, which menu is open, whether "Details" is open, and the two seconds of "Copied".

The bridge holds the view logic: what each property shows and what each invokable sends is
decided in Rust, next to the object, and the QML only draws it. The bridge objects receive the
core's events through the dispatcher (`app/src/dispatch.rs`) on Qt's thread; each event is queued
to every object in the order they attached, and whatever an object queues while handling it (a
change to the shared state below) runs after every object has seen that event. What they share
is `hub::Shared` in `app/src/bridge/hub.rs` (thread-local on Qt's thread, plain Rust, unit-tested):
how the last sign-in was started, so "Try again" repeats it wherever it began, and what keeps the
accounts on screen although the core's list may be empty (a removal waiting for its toast or its
Undo; a sign-in started over the accounts). Everything the views show is computed by plain Rust
next to each object (`sign_in_view.rs`, `accounts_view.rs`, `toast_view.rs`, `session_view.rs`)
and unit-tested there without Qt.

**Shortcuts** (2026-12-15). Each `Shortcut` belongs to one place and is enabled only while that
place is in use; `tst_Main` (`test_no_two_enabled_shortcuts_share_a_key`) fails when two enabled
shortcuts share a key in any screen. M1's few (`Ctrl+,`, the toast's `Ctrl+Z` and `F6`) are
`ApplicationShortcut`s; from M2 on, every shortcut is routed through the core's command list (the
palette's source, §9), so a key's meaning is decided once, in Rust, and the main window's own
`Ctrl+Z` (its undo history) takes over the toast's.

### 9.2 The M1 contract (sign-in, accounts, toasts, Settings)

Written on 2026-12-15 from the approved drawings (DESIGN §3.3, §3.8–§3.10), and built the same day
(`app/src/bridge/`). The stand-ins in `app/qml/tests/mock/` implement exactly this, and the views'
tests (`tst_SignInCard`, `tst_SettingsDialog`, `tst_Toast`, `tst_Main`) define the behaviour the
bridge keeps.

**`Session.screen`** (`QString`): what the window shows. `""` until the core is ready and has sent
its list; `first-start` (the sign-in card, centred) when there is no account; `accounts`
otherwise. The number of accounts (`accountCount`, `hasAccounts`) is the length of the core's
`Accounts` list, not `Status.accounts`: the screen is then decided from the same event the
`Accounts` model and `Toasts` act on, and what `Toasts` changes while handling it (an Undo's wait
ending) is worked out after it, against the same count (the status follows in a later event and
would be one event late). A removed account whose Undo toast still shows keeps `accounts`
(DESIGN §3.10: first start comes once the toast has gone), and so does a sign-in started from
Settings (Add an account, Sign in again) until it is over (`finished`): its dialog is never left
over first start when the last account's removal ends meanwhile; closing the dialog ends the
sign-in, and first start shows then. Until the main window's panes exist (M2), `accounts` is the empty window
with Settings → Accounts open over it (drawn and approved); `Ctrl+,` opens it again after `Esc`.
What the window shows with accounts before M2 is the owner's call; this is the drawn screen that
is honest about what exists. After Undo the window stays on `accounts` until the core answers it
(every Undo is answered, §5: the list with the account back, the list again, or `AccountsProblem`),
so first start never flashes in between.

State 3 ("Getting your mail…") is not on screen in M1. The core sends the list with the new
account before `SignedIn`, so the window has already switched to `accounts` (first start) or the
sign-in dialog closes on `finished` (Settings) by the time state 3 would show; and there are no
folders to wait for until M2 syncs mail. Its card is built and tested (`tst_SignInCard`) for M2,
where it stays up until the folders are in.

**`Session.focusMoved(item, kind)`** (invokable): the window reports every move of the keyboard
focus (the item's `objectName` and type, never its text) and `Session` logs it at debug level
(`focus moved item=accountList kind=…`). It decides nothing; it makes a keyboard path readable in
the log, and the end-to-end test (`app/tests/accounts.rs`) waits on it instead of on timers.

**`SignIn`** (QObject, one per application). The sign-in in progress, for the first account and
for every later one.

| Member | Kind | Meaning |
| --- | --- | --- |
| `state` | `QString`, read-only | One of `first-start`, `waiting` (1), `browser-failed` (2), `signed-in` (3), `cancelled` (4), `already-here` (5), `offline` (6 and 6b), `blocked` (7), `failed` (8), `keyring-locked` (9), `no-keyring` (10), `wrong-account` (11), `account-gone` (12), `keyring-refused` (13), `storage-failed` (14), `needs-consent` (the organisation must approve the app). The numbers are DESIGN §3.3's. The core's `Finishing` is `waiting` without its links; `InvalidRegistration` (only reachable when a check was skipped) is `needs-consent`, where the fields are. |
| `linkReady` | `bool` | State 1's links ("Open it again", "Copy the link") are offered: the core has the page. False while a sign-in starts (no link yet) and while it finishes (the link would start nothing). |
| `autoRetry` | `bool` | State 6 (the core retries by itself when the connection is back) rather than 6b (the user tries again): the core's `Offline { retries_when_online }`. The retry opens the browser again and the state goes back to `waiting`; if the network monitor goes away meanwhile the core sends `false` and the card shows 6b. Closing the card or the dialog sends `CancelSignIn`, which disarms it. |
| `authorizeUrl` | `QString` | The full authorisation URL of the sign-in waiting now (states 1, 2). |
| `errorSummary` | `QString` | State 7: the AADSTS code and Microsoft's short description, "AADSTS53003 · Access blocked by Conditional Access". |
| `details` | `QString` | States 8, 13, 14: the technical lines, `\n`-separated: endpoint and HTTP status, OAuth error, AADSTS code and message, trace and correlation ids, UTC time; the keyring's or the database's error. No token, code or secret ever. |
| `accountName`, `accountAddress`, `accountInitials`, `accountKind` | `QString` | The account a state is about: state 3 (signed in), 5 (already here), 11 (the account the sign-in was for), 12 (the account "Sign in again" was started for; empty after an add or a held sign-in that met a removal, and the card then says "This account"); `accountKind` is "Work" or "Personal". Shown as plain text: state 3 draws "Signed in as", the name (500 `text`) and "<address>." as separate plain runs; nothing the server sends is ever markup. |
| `clientId` | `QString` | The application (client) id the administrator approves in the consent card: the one the core's `AdminApprovalNeeded` names, which is my-mail's own or the organisation's own registration. my-mail's own before any. |
| `consentMessage` | `QString` | The message for the IT team with `clientId` (DESIGN §3.3), what `copyMessage` copies. |
| `consentLead`, `consentIdLabel`, `consentClose` | `QString`, constant | The message's fixed parts, so the card draws the same words with the id in `mono` between them: `consentLead + "\n" + consentIdLabel + clientId + "\n" + consentClose` is `consentMessage` (the words are written once, in Rust; `tst_SignInCard` checks shown = copied). |
| `finished(accountId)` | signal | The sign-in shown is over, decided by the core's states: signed in (the account), "Go to it" (the account already here), or back to `first-start` from any other state (empty). The sign-in dialog closes on it; with an account, the window (`Main.qml`, its only handler) opens Settings → Accounts with that account the current row (until M2, where the main window shows it). |
| `start()` | invokable | Sign in with my-mail's registration: Add a Microsoft account (first start), Settings → Add an account, Add another account, Add it again (12). Shows `waiting` without links before it returns, so a view that opens the sign-in dialog right after never shows first start's words in it. Names no account (an earlier sign-in's account is cleared). |
| `signInAgain(accountId)` | invokable | "Sign in again" for that account (a row of Settings → Accounts): `SignInAgain`, `waiting` at once, and the account is remembered with the start, so states 11 and 12 name it, also after "Try again". An id not in the core's last list starts nothing. |
| `startWith(clientId, tenant)` | invokable | Sign in with the organisation's own registration. Both values are checked again in Rust; unchecked values start nothing. |
| `clientIdProblem(text) → QString` | invokable | "" when `text` (trimmed) is a GUID, else "This doesn't look like an ID: it has the form xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx" (the core's `check_registration`). |
| `tenantProblem(text) → QString` | invokable | "" for a GUID or a domain name, else the same sentence. |
| `cancel()` | invokable | Back and Cancel: `CancelSignIn` (stops the loopback listener, drops a sign-in held for a locked keyring, disarms the offline retry); the core answers `first-start`. Closing the sign-in dialog calls it; the core ignores it when nothing waits. |
| `openAgain()` | invokable | `OpenSignInPage`: opens `authorizeUrl` in the browser again (through the portal); states 1, 2. |
| `tryAgain()` | invokable | Starts again the way the last sign-in was started (`StartSignIn` with ours or the organisation's registration, or `SignInAgain` for its account), wherever it was started; ours when none was. States 4, 6, 7, 8, 10, 11, 13, 14 and the consent card. |
| `goToAccount()` | invokable | State 5: `finished` with the account that is already here. |
| `continueSignIn()` | invokable | State 9: `ContinueSignIn`, which stores the held sign-in once the keyring is unlocked, or asks for the unlock again. |
| `copyLink()`, `copyErrorSummary()`, `copyDetails()`, `copyConsentMessage()` | invokables | Put exactly the value shown on the clipboard (`QClipboard`, through `app/shims/desktop.cpp`): `authorizeUrl` (only while `linkReady`; otherwise nothing is copied), `errorSummary`, `details`, `consentMessage`. Nothing clears the clipboard later. |

When the last account goes while `signed-in` is the state, `SignIn` shows `first-start` again by
itself; the core has nothing to stop, so no command is sent.

The browser is opened by the core, through the `OpenURI` portal. Its `parent_window` is
`x11:<window id>` on X11 (the shim reads the active window's id); on Wayland it is empty, because
an `xdg-foreign` handle needs Qt's private Wayland API, which my-mail does not use: the portal then
opens the browser without putting it in front of a particular window.

**`Accounts`** (`QAbstractListModel`, in the order of the folder pane). Each list the core sends
is replayed as row removals, moves, inserts and changes (`accounts_view::plan`), never as a reset,
so the list keeps its current row and focus. A list that comes while moves made on screen wait for
the core's answer (each move is answered by a list, then `AccountMoved` or `AccountsProblem`) is
older than the rows shown: it is held, and the last one held is shown once every move is answered
(`accounts_view::Moves`), so two quick Alt+Down never put the row back in between. A list with
other accounts in it (one added or removed meanwhile) is shown at once.

| Role | Type | Meaning |
| --- | --- | --- |
| `accountId` | `QString` | The core's stable id. |
| `displayName`, `address` | `QString` | As the server gives them; a row without a name shows its address alone. |
| `initials` | `QString` | One or two letters for the avatar. |
| `kindLine` | `QString` | "Work · Microsoft 365", "Personal · Outlook.com", with " · your organisation's own app registration" when it applies. |
| `needsSignIn` | `bool` | Its sign-in no longer works; the row shows the warning and Sign in again. |
| `spokenName` | `QString` | The row's sentence for screen readers (DESIGN §5); without a name, the address leads. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `count` | property | The number of accounts shown (a hidden, removed account is not counted). |
| `moveAccount(from, to)` | invokable | Reorders at once (`beginMoveRows`) and sends `MoveAccount`; the core's `AccountMoved` becomes `announcement("Moved Sam Lee to position 1 of 3")`. Out-of-range or equal indexes do nothing. A move the core could not save comes back as the old order and an error toast. |
| `removeAccount(row)` | invokable | Removes the row at once and sends `RemoveAccount`; the core's `AccountRemoved` raises the removal toast on `Toasts`. The data is deleted only when that toast goes without Undo (DESIGN §3.10). |
| `announcement(text)` | signal | Words for screen readers; the view calls `Accessible.announce`. |

**`Toasts`** (QObject). The one toast showing (DESIGN §3.8).

| Member | Kind | Meaning |
| --- | --- | --- |
| `message`, `actionText` | `QString` | The words; `actionText` empty for a toast without an action. |
| `error` | `bool` | An error toast: icon, assertive, stays until dismissed. |
| `undoable` | `bool` | Its action is an undo, so `Ctrl+Z` runs it and the button shows the `Ctrl+Z` hint. |
| `showing` | `bool` | A toast is up. |
| `serial` | `int` | Changes with every new toast, even with the same words; the view restarts its time and announces it. |
| `act()`, `dismiss()`, `expire()` | invokables | What became of it: its action, Dismiss, or its time ran out. On a removal toast, `act()` sends `UndoRemoveAccount`; `dismiss()`, `expire()` or a newer toast replacing it send `FinishRemovingAccount`. A late report about a toast that is gone does nothing. |

The core raises: `AccountRemoved` → "Removed <address> from my-mail. Its mail stays on the
server." with Undo; `AccountsProblem` → an error toast in plain words (DESIGN §6): "Couldn't move
<address>. The list is back as it was.", "Couldn't remove <address>. It's still in my-mail; try
again." (still listed), "Couldn't finish removing <address>. my-mail finishes it the next time it
starts." (hidden), "Couldn't bring back <address>. It stays removed." The technical cause is in
the core's log, not in the toast.

Settings → Accounts starts sign-ins on `SignIn`, not here: Add an account calls `SignIn.start()`
and a row's Sign in again `SignIn.signInAgain(accountId)`, and only then opens the sign-in dialog,
so the dialog opens on state 1. It never shows the first-start card (its title, privacy note and
"Gmail, IMAP…" footer belong to the window's first start, DESIGN §3.3); an organisation's own
registration is reached from the consent card, as on first start.

The view keeps the time (it pauses on hover, focus and an inactive window, and restarts from the
full `toastDuration`/`toastInfoDuration` × `textScale`) and reports `expire()`; the core decides
what the outcome means. After Undo, the window waits for the core's answer (above): any list
ends the wait (the account back, or the list again when it was already visible or is unknown),
and so does `AccountsProblem` for the Undo, which shows "Couldn't bring back <address>. It stays
removed."

**`Settings`** (QObject).

| Member | Kind | Meaning |
| --- | --- | --- |
| `sections` | `QStringList` | The titles of the sections that are built, in order: today only "Accounts". The navigation lists exactly these. |
| `section` | `int` | The section shown; kept between openings. With one section there is nothing to keep between runs; the setting is stored with the others when the second section is built (in the core's settings, §6). |
| `showSection(index)` | invokable | Shows that section (out of range does nothing). |

**The tests' identity platform.** Builds with the app's `test-endpoints` feature (turned on only
by the app's own dev-dependency on itself, so only for `cargo test`) read
`MY_MAIL_TEST_IDENTITY_PLATFORM` and accept plain `http` on a loopback address for it (auth's and
graph's features of the same name); it is their Microsoft Graph too, under `/v1.0`. No shipped
build has the code. A value that is set but not usable
stops the app with an error before anything starts: a test never falls back to Microsoft.

**Logging.** `MY_MAIL_DEBUG=1` turns on debug lines for my-mail's own code only (every `my_mail*`
target) and keeps every other library at warnings, so their debug output (request headers and
bodies) never reaches the log. Nothing secret is logged at any level: the end-to-end test checks
every app's log for tokens, the authorisation code, ID tokens (`eyJ`) and the people's names and
addresses.

### 9.3 The main window's contract (folders, list, status, commands)

Written on 2026-12-22 from the approved drawings (DESIGN §3.1, §3.6, §3.7), before the bridge: the
stand-ins in `app/qml/tests/mock/` have exactly this, `tests/qml.rs` (`the_main_window_s_contract_is_kept`)
compares these tables with them and with the views' rows, and the views' tests (`tst_FolderPane`,
`tst_MessageList`, `tst_StatusBar`, `tst_MainScreen`) define the behaviour the bridge keeps. When the
objects exist they join `the_stand_ins_match_the_real_objects` and `mock/singletons/`, and `Main.qml`
shows `MainScreen` for `Session.screen` `accounts`; until then the running app is as in §9.2.

Everything here is on Qt's thread and answers at once from what the bridge holds. What needs the core
is a `MailCommand`, and its events change the models later; no invokable waits. Invokables given a
row that does not exist do nothing.

**`Folders`** (`QAbstractListModel`): the folder pane's rows in order: the favourites, then each account
with its folders, without what is collapsed. It is built from `MailEvent::Folders`, `Favourites` and
`Sync` and the accounts list. Changes are replayed as inserts, removals and changes, never as a reset,
so the keys and the scroll position stay.

| Role | Type | Meaning |
| --- | --- | --- |
| `kind` | `QString` | `favourite`, `account`, `folder`, or `loading` (the three bars of an account whose folders are not here yet; the keys pass over it). |
| `name` | `QString` | The folder's name as the server gives it, or the account's. |
| `provider` | `QString` | An account's "Microsoft 365" or "Outlook.com". |
| `depth` | `int` | A folder's level: 0 at the top. |
| `count` | `QString` | The count as shown, empty for none; on a collapsed account its `collapsed_unread`. |
| `countUnread` | `bool` | An unread count (accent, 600) rather than a total. |
| `expandable`, `expanded` | `bool` | It has rows under it; they are shown. What is collapsed is kept between runs. |
| `needsSignIn` | `bool` | An account whose sign-in no longer works. |
| `current` | `bool` | The folder whose list is open: one row at most. |
| `spokenName` | `QString` | The row's sentence for screen readers. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `currentRow` | `int` property | The row with `current`, -1 when it is not shown. |
| `hasFavourites` | `bool` property | The "Favourites" heading shows. |
| `openRow(row)` | invokable | Opens a favourite or a folder: `OpenList` with its scope, the filter back to All. |
| `setExpanded(row, expanded)` | invokable | Opens or closes an account or a folder with subfolders. |
| `favouriteAction(row)` | invokable, `QString` | What the menu offers: `add`, `remove`, or empty when it can be neither. |
| `setFavourite(row, favourite)` | invokable | Adds the folder to the favourites or removes it. |
| `accountOf(row)` | invokable, `QString` | The account's id, for `SignIn.signInAgain`. |
| `parentRow(row)` | invokable, `int` | The row it is under, -1 for none (`Left`). |
| `nextRow(row, step)` | invokable, `int` | The next row the keys can stand on, up (`step` -1) or down (1), -1 for none. |
| `revealRequested(row)` | signal | The core opened a folder by itself ("Go to Inbox"): the keys go there. |

**`Messages`** (`QAbstractListModel`): the open list. It has a row for **every** row of the list
(`ListState::rows`, and the messages inside expanded conversations), and holds the data of those near
the ones shown; the others say `loaded` false and are drawn as placeholders of the same height. The
view reports what is on screen with `showRows`, once per change; the bridge then asks for the windows
that are missing (`RequestWindow`), with some rows around them: `WindowStart::After` or `Before` a row it
holds while scrolling, `Offset` after a jump. It drops what is far away. A date heading is on the
first row of its section, so each window is read with one row before it.

| Role | Type | Meaning |
| --- | --- | --- |
| `loaded` | `bool` | The row's data is here; when false every other role is empty. |
| `section` | `QString` | The date section it is in ("Today"); empty when the list is not by date. |
| `sectionStart` | `bool` | It is the first of its section and carries the heading. |
| `child` | `bool` | A message inside an expanded conversation. |
| `unread`, `selected` | `bool` | |
| `sender` | `QString` | The sender, "To: name" in Sent Items and Drafts, the participants of a conversation, "You" for one's own message inside one. |
| `initials` | `QString` | For the avatar. |
| `time`, `subject`, `preview` | `QString` | As shown (DESIGN §3.1, "Time format"). One line each. |
| `draft` | `bool` | |
| `conversationCount` | `int` | How many messages the row stands for; 1 for one. |
| `expanded` | `bool` | Its messages are shown under it. |
| `importance`, `invitation`, `attachments`, `flagged` | `bool` | The marks. |
| `spokenName` | `QString` | The row's sentence (DESIGN §5); the preview is its description. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `title`, `account` | `QString` properties | The folder's name and its account's ("All accounts" for a favourite). |
| `state` | `QString` property | `loading` (the first load: `ListState::loading` and no rows), `rows` or `empty`. |
| `emptyKind` | `QString` property | `inbox`, `folder`, `filter` or `focused`: the picture, and how the action looks. |
| `emptyTitle`, `emptyNote`, `emptyAction` | `QString` properties | The words of the empty state; the note and the action may be empty. |
| `currentRow` | `int` property | The selected row, -1 for none. It follows its message when rows come or go. |
| `focus` | `QString` property | `focused` or `other`; empty when the list has no tabs. |
| `otherLabel` | `QString` property | "Other" or "Other · 3". |
| `filter` | `QString` property | `all`, `unread`, `flagged`, `to-me` or `has-files`. |
| `sort` | `QString` property | `date`, `from`, `subject` or `size`. |
| `reversed` | `bool` property | Not the sort's first direction (oldest first, Z to A, smallest first). |
| `conversations`, `canGroup` | `bool` properties | The setting, and whether this list can be grouped (`ListView::groups_conversations`). |
| `signInText`, `signInAccount` | `QString` properties | The bar over the list, empty for none, and the account it signs in. |
| `showRows(first, last)` | invokable | The rows on screen. |
| `selectRow(row)` | invokable | Selects it. |
| `setExpanded(row, expanded)` | invokable | Opens or closes a conversation: its messages are inserted under it or removed. A selection inside moves to the conversation. |
| `conversationRow(row)` | invokable, `int` | The conversation a `child` row is in. |
| `setFilter(name)`, `setFocus(name)`, `sortBy(name)`, `setReversed(reversed)`, `setConversations(on)` | invokables | Another list of the same folder (`OpenList`). |
| `runEmptyAction()` | invokable | "Show all", or the way to Other. |
| `revealRequested(row)` | signal | Bring the row on screen; -1: another list, start at its top. |
| `announcement(text)` | signal | Words for screen readers. |

Rows are inserted, removed and changed one by one where the bridge knows where they are, and the view
then keeps what is on screen in its place. After `ListChange::Everything` the rows keep their identity
by message id.

**`MailStatus`** (QObject): the status bar, from every account's `MailEvent::Sync`.

| Member | Kind | Meaning |
| --- | --- | --- |
| `state` | `QString` property | `synced`, `syncing`, `offline`, `slow`, `needs-sign-in` or `first-load`: the dot's colour. |
| `text` | `QString` property | What it says; empty before the core has answered (no dot then). |
| `folderText` | `QString` property | "Inbox · 214 messages, 7 unread"; empty during the first load. |
| `hint` | `QString` property | "Press ? for keyboard shortcuts", from the milestone in which `?` works; empty before. |
| `signInAccount` | `QString` property | The account the "Sign in" link signs in; empty for no link. |
| `announcement(text)` | signal | A state worth saying aloud, at most once in 10 s for the same one. |

**`Commands`** (`QAbstractListModel`): the core's command list (§9.1), one row for each key of each
command that exists. A command of a later milestone is not in it, and its button in the window is
disabled.

| Role | Type | Meaning |
| --- | --- | --- |
| `commandId` | `QString` | M2: `toggle-folders`, `next-pane`, `previous-pane`, `sync-now`, `next-tab`, `previous-tab`, `go-to-inbox`, `next-message`, `previous-message`, `open-settings`, `show-mail`. Later: `new-mail`, `search`, `select-messages`, `show-calendar`. |
| `keys` | `QString` | One key sequence, as DESIGN §4.1 writes it. |
| `ready` | `bool` | It can run now. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `available` | `QStringList` property | The commands that exist. |
| `keysOf(commandId)` | invokable, `QString` | Its first key, for tooltips and screen readers; empty for none. |
| `run(commandId)` | invokable | Does it, from a key, a button or later the palette. |
| `requested(commandId)` | signal | The effect is the window's: `toggle-folders`, `next-pane`, `previous-pane`, `open-settings`. |

**`MainView`** (QObject): how the window is laid out, kept between runs with the settings.

| Member | Kind | Meaning |
| --- | --- | --- |
| `folderPaneWidth`, `listPaneWidth` | `int` properties | The widths the user chose; the view fits them to the window. |
| `folderPaneShown` | `bool` property | Shown in a window wide enough for it. |
| `previews` | `bool` property | Rows show previews. |
| `setFolderPaneWidth(width)`, `setListPaneWidth(width)`, `setFolderPaneShown(shown)`, `setPreviews(shown)` | invokables | |
| `setCompact(compact)` | invokable | The density setting, read back through `Session.compactDensity` as every token's. |

Signing in again from the pane, the bar or the status bar calls `SignIn.signInAgain(account)` first and
then asks the window for the sign-in dialog, as Settings does (§9.2).

### 9.4 Mail commands and events

What the objects of §9.3 use to talk to the core: `Command::Mail(MailCommand)` and
`Event::Mail(MailEvent)` (`crates/core/src/mail/view.rs`; the types they carry are re-exported by the
core).

| Command | Meaning |
| --- | --- |
| `OpenList{list, view}` | Shows a list and closes the one before. `list` is a `ListId` the interface chooses, a new number each time; `view` is a `ListView` (folder or favourite, filter, Focused/Other, sort, reversed, grouping). Another filter or sort is another list. Answered with `ListChanged` or `ListClosed`. |
| `RequestWindow{list, request, start, limit}` | Rows of the open list: from an offset (from the top or the end), or after or before a row's `RowKey`. At most 1 000. Always answered with `Window`, which repeats `list` and `request`. |
| `RequestConversation{list, request, conversation, start, limit}` | The messages of a conversation the open list shows as one row, for showing them under it. `conversation` is a `ConversationKey`: the `folder` and `conversation` of the row's message. They are those the list holds (its filter and Focused/Other tab), in the list's order, the row's own message among them, so as many as the row's `count`. Windows work as above. Always answered with `Conversation`. |
| `CloseList{list}` | The list is no longer shown. |
| `SetCollapsed{row, collapsed}` | An account or a folder (`PaneRow`) of the pane, kept between runs. Answered with `Folders`. |
| `SetFavourite{folder, favourite}` | Puts a folder at the end of the favourites or takes it out, kept between runs. Answered with `Favourites`. |
| `Refresh` | "Sync now", every account. |
| `Query` | Everything but the list again: folders, favourites, sync. |

| Event | Meaning |
| --- | --- |
| `Folders(AccountFolders)` | An account's whole tree: rows in the pane's order (`id`, `name`, `role`, `depth`, `has_children`, `collapsed`, `unread`, `total`, `loaded`), the account's own `collapsed`, and `collapsed_unread`. Rows under a collapsed one are in it too. No rows: the folder list has not been read yet. |
| `Favourites(Favourites)` | `counts`: unread in all inboxes, flagged, drafts. `folders`: the ones the user added, in order (`id`, `account`, `name`, `role`, `unread`, `total`, the same as in `Folders`). All inboxes, Flagged and Drafts are always there and cannot be removed: no row is left from which they could be added again. |
| `ListChanged(ListUpdate)` | `state`: `rows` of this list; `messages` and `unread` of its folders, whatever the filter; `other_unread` with a Focused/Other tab; `loading` during a first load. `change`: `Everything`, or the ids of the messages `added`, `changed` and `removed`. `conversations`: in a list of conversations, those the added and changed messages are in. |
| `ListClosed{list, reason}` | The folder is gone (or its account was removed), or the database failed. |
| `Window(WindowAnswer)` | `Window{rows, more_before, more_after}`, or `ListClosed`, `BadStart` (a row key of another sort) or `Storage{details}`. |
| `Conversation(ConversationAnswer)` | The conversation asked for, and a `ConversationWindow{rows, more_before, more_after}` or the same problems as `Window`. A row has its `key`, the `message`, and `own`: it is from one of the account's addresses ("You"). No rows: the conversation is not in the list any more. |
| `Sync(AccountSync)` | An account's `SyncStatus`: `activity` (`UpToDate`, `Syncing`, `Offline`, `Slow`, `NeedsSignIn`, `Problem{kind, details, retry_at}`), `synced_at`, `first_load` (folders and messages, done and in all). |

- **A list keeps its place.** The ids in `change` say which rows may be different; the rows
  themselves come from windows. A window asked for from a row that is shown (`After`, `Before`) stays
  right when mail arrives above it, also when that row itself is gone. More than 1 000 ids between two
  events, and anything that changes a favourite as a whole, is `Everything`.
- **No event carries a list.** `ListChanged` has counts and at most 1 000 ids, and rows only ever
  come in the windows that were asked for, so a first sync of 100 000 messages costs the interface
  no more than a small one. The bridge must not make 100 000 rows one at a time either: it inserts
  and removes them as ranges.
- **An expanded conversation is read again** when `conversations` names it, when a message shown in
  it is among `changed` or `removed`, when its row's `count` is no longer the number of its messages,
  and after `Everything`.
- **What starts by itself.** After `Status` and `Accounts` the core sends `Folders` of each account
  and `Favourites` from the store, before anything is asked of the server, so the window is full at
  once, also offline. A removed account has no event of its own here: it is gone from `Accounts`.
- A core without accounts answers `OpenList`, `RequestWindow` and `RequestConversation` with "closed"
  and ignores the rest.

**The settings** (§6), behind `MainView` and `Session.compactDensity`: `Core::settings()` gives a
`Settings` before the first frame; `Command::ChangeSetting(SettingChange)` changes one value
(`FolderPaneWidth`, `ListPaneWidth`, `FolderPaneShown`, `Density`, `Previews`, `Conversations`) and
is answered with `Event::Settings(Settings)` when something changed; `Command::QuerySettings` asks
for them again. A width of `None` is the design's.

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
