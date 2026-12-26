# Architecture

This is the plan the code will follow. When the code and this file disagree, one of them is wrong:
fix it in the same change.

## 1. Goals that shape every decision

1. **Linux first, the same on every desktop; then Windows and macOS.** Any distribution, any desktop, Wayland
   first and X11 too. Windows and macOS follow from the same code (the owner's decision, 2026-12-23, which replaces
   "Linux only" of 2026-12-15): what belongs to one system stands behind an interface of its own. Neither has been
   built or run yet. The app draws its own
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
| Shims | **C++**, only where Qt has no QML or Rust API | e.g. Qt WebEngine's request interceptor; the handler that notes a crash, which safe Rust cannot install (§9.11) |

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
                           (built: accounts, folders, message lists, sync state, bodies; the rest comes with
                           M3 and M7)
  sync/                    the sync engine: per-folder delta, outbox, retries, offline queue (built:
                           folders and message lists, reading only; the outbox and the queue of
                           changes come with M4 and M5)
  sanitize/                HTML sanitising and the remote-content policy (built, §7.1)
  search/                  the search box's language, the full-text index, the server's query in KQL
                           (built, §6.1; the store uses it from D1 on)
  spell/                   spell checking with the dictionaries of the system (built, §9.7)
  compose/                 writing mail: drafts, recipients, bodies, quotes, signatures and the rules
                           of the outbox; no I/O (built, §8.1)
  system/                  what is asked of the operating system: folders, private files, and on Windows and
                           macOS links, file dialogs and notifications (§9.17)
  core/                    the facade the bridge talks to: commands in, events out
app/
  src/                     main.rs, cxx-qt bridge objects and models
  qml/                     the interface: Main.qml, views, our own controls (qml/Controls/)
  shims/                   the few C++ files (see §2)
  resources/               icons, bundled fonts
packaging/
  flatpak/                 io.github.dogusp.my-mail manifest, desktop file, AppStream metadata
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
  and changes nothing. It parses with `hyper`, reads at most 16 KiB per request, serves 32
  connections at once (the oldest gives way to a new one, so that idle connections of another program
  never keep the browser waiting) with a 10 s header timeout, and stops when the answer arrives, on Cancel, or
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
  `OpenSignInPage`, `CancelSignIn`, `ContinueSignIn`, `MoveAccount`, `DescribeRemoval`, `RemoveAccount`,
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
  last `StartSignIn` or `SignInAgain`, which the bridge keeps. Every sign-in has a number (`SignInAttempt`) that the bridge
  gives it; its cancelling and every `SignIn` event carry it, and what is late for another number does nothing: the core answers
  the closing of a card that is over while the next sign-in has begun. Values that carry an address, a name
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
- **The top of a mailbox** is what its Inbox lies in: a folder at Microsoft, nothing elsewhere. That is not the same as a folder that is gone (`FolderProblem::Gone`), nor as an
  account whose folders nobody has read yet (`FolderProblem::NotReadYet`). At mail servers that keep the user's folders inside the inbox (`INBOX.`, by `NAMESPACE`, or because
  nothing is anywhere else) those are shown at the top, and what is made at the top is made there, so the list gives it back in the place the store knows it by.
- **Conversations where the server has none** (IMAP; `crates/store/src/threads.rs`): made here from `Message-ID`, `References` and `In-Reply-To`. `thread_ids` has every id a
  message names, also of mail that never came. Whoever sends mail chooses these ids, and what is done to a conversation is done to all of it, so two conversations become one
  only when everybody in both has the same subject (without `Re:`), and a message that others named before it came is let in only where everybody has its subject or names it.
  Apart is harmless, together is not. What a server says of conversations always holds.
- **Snooze.** Graph has no snooze. my-mail moves a snoozed message to a folder of its own
  ("Snoozed", made with the first one) on the server, so it leaves the Inbox on every device. The time is
  kept here, in `snoozes`, by the message's Graph id (decided 2026-12-22; first planned as an extended
  property of the message: writing one is a second request that can fail alone, and another client moving
  the message would leave it behind). While my-mail runs, or at its next start, the message goes back to the
  Inbox, unread and on top. Moved out of Snoozed by anybody, it is not snoozed any more. The price: another
  computer's my-mail shows the folder but does not wake what was snoozed here. A server can give a message another id without anybody
  hearing of it, so a snooze also notes by what the message is known again (`Message-ID`, date and size, migration 22): when the id dies, the
  time waits, and the message takes it up again under its new id. A time is never dropped in silence.
  Nothing lies in the Snoozed folder without a time that wakes it, whatever failed, was undone or tried again: a message that could not
  leave it has its time back, at once when that has passed, and when it was the waking that failed, the user is told and it is tried again a day later.
  A snooze that is tried again after its time leaves the message where it is.

**How the Graph client writes** (`crates/graph`, 2026-12-22; M4 and M5). Checked that day against
Microsoft's pages for each call below; no live run yet (`tests/live_write.rs` waits for the test
accounts).
- *Nothing happens twice because an answer was lost.* Every changing request says whether repeating
  it is harmless. Harmless ones (`PATCH`, `DELETE`, moving, setting a
  sender's instruction, opening an upload session) are retried like reads. The others (sending,
  copying, creating a draft, an answer, a folder or a category, attaching in one request) are sent
  again only after `429`, `509` or `401`, which say that nothing was done. After `408`, any other `5xx`
  (`507` too, whose quota code is in the cause), a broken connection or no answer in time they end with
  `GraphError::OutcomeUnknown`, which carries the cause. Only a connection that was never made says
  "not sent" (offline, or TLS that could not start); TLS that breaks later does not.
- *Deleting for good is sent once* (`Repeat::Checked`), one message or empty folder at a time (`deletion.rs`:
  `delete_message_forever`, `delete_folder_forever`). It is right only because the server has just said where
  the thing is, and a throttled client would repeat it minutes later. So the caller names the moment until
  which its look is good; the client sends nothing after that (a pause, no free slot, a token to renew: then
  `GraphError::CheckAgain`), waits for no answer longer than that, and never sends it again by itself: the
  caller looks again first. Everything else that is `Checked` leaves within 3 s of being asked for (`CHECK_HOLDS`).
- *What must follow a look at once has what it needs before it* (`GraphClient::in_hand`): an access token and one
  of the mailbox's four requests. Renewing a token, or waiting for others, then comes before the look and never
  between it and `/send`, which leaves within 3 s of the look or not at all.
  The request is the last of a `$batch` whose parts run one after the other (`dependsOn`; a part whose
  predecessor failed is answered `424` and not run). Before it, each step of the way the caller saw is asked for
  once more through its parent: `GET /mailFolders/{bin}/childFolders/{folder}`, …,
  `GET /mailFolders/{folder}/messages/{id}`, then `POST` of the same address with `/permanentDelete`. So a
  message, or a folder above it, that has gone somewhere else since the look is not deleted.
  An empty folder goes with a plain `DELETE` of its address, not with `permanentDelete` (decided 2026-12-23).
  Both remove the folder for good, but `permanentDelete` also "removes its items from the user's mailbox", and mail
  that came in after the look was never asked about. Exchange documents that a folder deleted inside Deleted Items
  is hard deleted "while its contents will move under Recoverable Items\Deletions where they can be recovered for up
  to 14 days by default" (its page "Recoverable Items folder"), so such mail can still be recovered in Outlook.
  **The live run has to confirm** (`crates/graph/tests/live_write.rs`) that Graph's `DELETE` does the same (its page
  says only "delete"; if the folder stayed, nothing would be lost and it would come back at the next look), and
  that such an address answers `404` once the thing, or the folder above it, is in another folder. Microsoft documents the addresses and `dependsOn`, but
  not that. If it is wrong the batch protects nothing, and what protects is the look right before it (§5, "Deleting
  for good"); the engine's tests run with a mailbox of either kind.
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
  "copy, then delete" must not delete what was not copied. Graph runs up to 4 parts of a batch at once, which is the mailbox's whole
  limit: a batch takes all 4 slots and batches run one after the other; while an attachment is
  downloading, batches shrink to the free slots instead of waiting for it.
- *Deleting* is a move to Deleted Items. The page of `DELETE /me/messages/{id}` does not say where
  the message goes, so it is not used; `permanentDelete` is for deleting for good. A folder whose name is taken in Deleted Items gets "name (2)", as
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
- *Categories* cannot be renamed on the server (only recoloured). *Automatic replies* are read whole;
  a change sends only what changed, and the rest stays (`user-update-mailboxsettings`, read 2026-12-23). Times go as local time and zone.

**Changes on their way** (`crates/store/src/actions/`, `crates/provider/src/graph/changes.rs`, 2026-12-22; M4).
What the user does is applied to the store at once, kept there until the server has it, and taken back
with a reason when it refuses. No live run yet: it is tested against a fake mailbox, with random mixes of
actions, undo, pages, failures and restarts that must end with both sides equal.
- *Two sides of a message.* `messages` holds what is **shown**. From its first change on, a message has a
  *shadow* (`message_shadows`: what the server has) and a row in `message_changes` for each changed
  field (read, flag, Focused/Other, categories, folder) with the value it is to have. Always: shown =
  shadow with the changes over it. A page of the sync writes the shadow and only shows what nobody is
  changing: an old state never flickers back, and a newer one of the server is never lost. Categories
  change by name, so somebody else's category on the same message stays.
- *Merging.* A field has one waiting value: the last. A change taken back before it was sent equals the
  shadow and is never sent. The order between messages is the order of the user's steps.
- *An answer that never came.* Before anything is sent the shadow is marked **unsure**, in the
  transaction that hands out the work. When no answer is stored (the network went, my-mail was
  stopped, `OutcomeUnknown`, `Skipped`), the message is asked for before anything about it is sent again;
  then what is still missing is sent. So a crash between any two steps repeats nothing. Every change sets
  a state (nothing here copies or sends), so asking and sending the rest is safe also after `Skipped`.
- *Only in doubt.* A message the user isn't changing can be in doubt too: a full pass did not name it, or a list lacks a mark it has. That can be a whole mailbox, and nobody
  waits for it. So it is `Work::Check`, not `Work::Ask`: after everything the user did, twenty messages every ten seconds with the rest of the sync in between, and at Gmail
  outside the part of the quota kept for the user. It is written down with the message, so a restart goes on with it. The update that brought places leaves none: the
  lists of the full pass say them, and only a message they have in another folder is checked.
- *Back where it was.* A folder does not say every place a message was in (a draft in the inbox is shown in Drafts). Where moving it back into that folder would lose one,
  the step keeps them all, and Undo sets exactly those (`Places::of_return`).
- *Where it is.* When a page says that a changed message left its folder, it may have been moved by our own
  request, by the user's telephone, or deleted: it is asked for, and its row stays meanwhile. A message the
  server moved for us is remembered (`message_arrivals`) until a page of the new folder names it; if a
  round of that folder ends without it, it is asked for, because it went on from there in between.
- *Deleting for good* (`message_deletions`) is only ever what the user said yes to, message by message.
  Right before each one the server is asked where it is: moved anywhere else, by anybody, it is not deleted
  and comes back here. The folder can have been taken out too, with the message still in it: whatever
  lay in Deleted Items or Junk Email when the user was asked (its *bin*, kept with the deletion) has to lie there
  still, here when the user says yes and on the server right before, where the parents are followed up to
  the bin. When it left, the deletion is called off (`MovedElsewhere`) and what it was about is shown again.
  What was moved here between the question and the yes is not deleted either, and counts as failed for that reason.
  A yes is about what the user was asked, not about whatever looks the same later: a message or a folder that was taken out
  and deleted again is another deletion, which can be undone. So `messages.place_stamp` and `folders.place_stamp` count (by
  triggers) whatever happens to where they are, here or on the server, and the yes counts only with the stamps of the question. The user's own move
  that arrives meanwhile is no such change. The stamps of the folders up to the bin (`way`) are kept with the deletion, so that the same holds until it is sent.
  Where the server had the message before the user's own move counts as well, but only when that move was
  never sent; after a lost answer nobody can say whether somebody put it back. A folder is deleted
  for good only when the server says that it is empty and still in its bin, and only after everything the user
  moved out of it. Each message is looked at and deleted by itself, so none waits while another is looked
  at; the folders above are asked for first and the thing itself last. All of it has 5 s
  (`CHECK_HOLDS` in `changes.rs`), or nothing is deleted and it is tried again later. What moves between that look
  and the deletion is caught by the batch the deletion goes in, if Microsoft's addresses work as assumed (above, "How
  the Graph client writes"); if not, what is left is the time between two requests that follow each other. For mail that comes into
  a folder right then there is no condition in either case: that it is empty is read last, one request before. It goes
  with the folder, to where Outlook can recover it for a while; the question for an empty folder says that it is deleted.
- *Emptying* and deleting a folder need its whole content, so while it is still being read for the first
  time they are refused with a reason. "Mark all as read" is not: what comes in of the mail received until
  the click is marked as it comes.
- *Folders and categories* are kept the same way: a new folder has a provisional id and can be
  used at once; moves into it wait until the server has it.
- *Failures.* No connection, throttling and a sign-in to renew are not failures: the change waits, for
  days if need be. A change the server did not do is tried again with growing pauses (30 s first) and given up after five times,
  whatever the server said, an OK included. Work of any kind that ends without a report (the server busy or away) is no try. When a report can't say what became of it, it is asked for and sent up to ten times without
  a pause of its own first. A report that carries `stopped` (the server was busy or away) counts for nothing, however often: its changes wait
  until the server said to come back. A move the server says it did, and the new folder never names, is asked for as well; when the message is still
  where it was, the step says so. When a mail server numbers a folder anew, what waits is found again under its new number; a deletion for good
  whose mail is not found ends there and is told, as nobody can say any more what became of it. A refusal
  (`FailureReason`) takes the change back. The step tells it once, when nothing of it is on its way.
- *Try again* does each part again whose own reason can pass, whatever the step's most common one is, and
  tells the others again. A deletion for good is tried again only on what is still in the folder, and that
  in the bin, the user saw when they said yes (`step_changes.seen_in`, `seen_bin`, `seen_way`): a message that was moved
  since, by anybody, was rescued, even if it is back (it came back as a new row, so its `place_stamp` is 0 until then).
- *Undo* (20 steps of this run) is a step of its own that sets the values from before, on what still is as
  the step left it. Deleting for good is not in it: it asks first. Undoing a new folder takes the messages out
  that the step had moved into it. The folder itself goes (to Deleted Items) only when it is empty and the server had
  said that our request made it (`folders.made_here`): one of that name that was there already, made on
  another device, became ours only by name, and after a lost answer nobody can tell the two apart. Taking it away is
  a step of its own ("delete the folder"), so when it stays, or the server refuses, that is told like any
  failure (`NotEmpty`, `NotMadeHere`), and `Undone` is told only when messages came back.
- *Many at once.* Archiving 100 000 messages is one step and one transaction; `bulk.rs` changes the
  messages nobody is changing yet with a few statements (about 5 s of processor time for 100 000, 0.05 s for
  1000, `cargo bench -p my-mail-store --bench actions`), and the server gets them 100 at a time.
- *Flag days.* Graph keeps moments, the user means days: the local midnight is sent as UTC, and a moment is
  read back as the local day it falls on 12 hours later, which is right for our midnight and for the
  UTC midnights other clients write.
- *The engine* sends after the folder list and the open folder are current, one piece at a time between
  pages, and at once when the user did something. The categories' list is read every hour.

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
| A folder something was just written to | at once, then 5 s and 20 s after the last write | See "What the user just wrote". |
| On demand | at once | A refresh checks everything. Opening a list checks its folders, unless that was within 5 s and nothing was written there since. |

An account with 50 folders so makes about 500 requests an hour; Outlook's limit is 10 000 in ten
minutes.

*What the user just wrote* (2026-12-23). Drafts, sent mail and thrown-away drafts do not go through the engine: the writing hub
sends them. When the server has confirmed one, the hub tells the mail hub which folders have something new (`Input::Wrote`: Drafts;
Drafts and Sent Items; Drafts and Deleted Items), and the account's engine looks there (`Engine::wrote`), before other work. The row comes
from that look and not from the answer to the write: with one way in there are no double rows, no half-known ones and none
that flicker when the delta round disagrees. The delta can lag behind the write, so it looks again 5 s and 20 s after the last write.
Autosaves come every 2 to 10 s while somebody types: writes make one look in 3 s at most, and each new write
replaces the later looks of the one before, so typing without a pause costs 20 small requests a minute at worst. A folder with such a look
to come is read at once when it is opened. A pause Microsoft asked for, and the wait after a failure, still hold.

*A discarded draft* leaves Drafts, its count and the favourite's at once, while the server keeps it until the time to undo is over (30 s).
The lists leave out what a draft with `drafts.dropped` stands for, so Undo brings it back as it was, and after a restart
it stays hidden and the discard is finished, as with messages the user deleted. When it is done its row goes in the same
transaction (`Store::finish_discard`), so nothing reappears before the next look; when another device had written on and it stays, it is
listed again. The writing hub tells the mail hub of each (`Input::Touched`).

*A draft that is only on this computer* (the owner's decision, 2026-12-23) is in Drafts too: not saved yet, written offline, or refused by
the server. It has a row in `messages` like any other, so lists, counts, conversations, sorting, filters, windows and the search index need
no second way. Its `server_id` is one my-mail makes, `my-mail:draft:<DraftId>` (`ServerId::of_draft`), which no server gives out.
- *Written:* triggers note in `drafts_to_list` every draft that changed, in the transaction of the change; the mail hub works that off
  whenever the store was written to, and at its start. So a crash forgets nothing, drafts from before get their rows, and the writing
  hub has nothing to call. The core reads subject, people and text from the draft; the row stands at the time of its last change. One that
  is in the outbox has no row, and one that was thrown away keeps its row, hidden, for Undo.
- *Taken over:* the transaction that notes the server's id (`Store::draft_saved`) writes it into the row. It is the same row with the same
  `MessageId`: nothing is doubled, nothing flickers, and the selection stays. The next look at the folder brings the server's version of it.
  Had such a look brought the message before the answer to our write came, the two become one, under the id of ours.
- *Kept apart:* a sync pass never takes such a row for one the server deleted (`sync_mark` is the highest there is), no action takes it
  (`choose` leaves it out), it is not read, not fetched and not part of a conversation in the reading pane.
- *Not known:* a creation that got no answer may be on the server already; until the writing hub has found it by its key there can be two rows.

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

*Whether there is a connection* (every part of the core, decided 2026-12-23):

1. What the `NetworkMonitor` portal says counts first. Once it says "offline", that stays until it says otherwise or
   a request that **began after that** is answered: the portal can be wrong, so a refresh tries all the same.
2. An answer to a request that began before the drop proves nothing about now. What it brings is kept and shown
   (a page, a calendar, a failure of that item), but it neither ends "offline" nor turns it into "slow" or
   "no answer". A refused sign-in and a locked keyring are told, since they are true either way.
3. Without the portal only requests tell: one that could not connect says "offline", the next answer ends it. When
   the portal goes away while it said "offline", one request is made at once to find out.

The engine's plan (`sync/agenda.rs`) and the agenda's calendars mark what was under way when the network went
(`overtaken`). Search, replies and writing take "offline" from the portal; what a failed request adds there belongs to that
one message, draft or search, and no other answer clears it.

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
  attachments out, and not each of them is in the text: a sender can call a contract inline. So the core asks for the
  list of every message, together with its body (`reading/load.rs`). A file shared as a link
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
  long one hides nothing. Both leave out what does not take the user's time. The full calendar is phase 2.
- *The agenda* (`agenda.rs`): the same request with `attendees`, `bodyPreview` and `sensitivity`, `$top=50`. Here an event that
  cannot be read is left out, as it must not hide the others. Rooms are not people, and what Teams writes under an
  invitation's own words is cut off. When it is read: §9.9.
- *Search* (`search.rs`): `$search` with the caller's KQL, in the mailbox or one folder, all pages up to the 1000 messages Graph
  gives at most (`ServerFound::cut`). A message that cannot be read is left out. What is asked, and why: §6.1.
- *Times.* A meeting is a span of moments, or, when it lasts all day, dates: the same dates in every
  zone. When a day starts where the user is, the caller says (`midnight`), as this crate knows no
  time zones. The zone the organiser made it in is kept as Microsoft names it. How a meeting repeats is
  data (`Recurrence`), and the interface puts it into words.
- *A connection that breaks* in the middle of an answer is a network error (offline). reqwest calls it
  a failure to decode, since it decompresses as it reads; hyper's error underneath tells the two apart.
- *Fuzzing*: the target `reading` runs every parser above on any JSON.

**Writing and sending in the core** (`crates/core/src/writing/`; its commands and events are §9.12). The
rules are `crates/compose` (§8.1), the requests `crates/graph`; this puts them together, with two
promises that hold whatever fails and whenever my-mail ends:

The hub never asks which provider an account is at, only which **way** a mail leaves it (`courier.rs`, `Way`): the server has the
draft and sends it (`server_draft.rs`, Microsoft), or the message is made here and handed over whole (mail servers and Gmail). The way says when a file is where it has to be: with the server, or on this computer. What follows is about the first.

- **What was written is never lost.** The text is on this computer before anything else is done with it: a
  mail is written down 2 s after the last change, at the latest every 10 s while the user goes on
  typing, and before it is closed, sent or moved to another account. A window closes when that
  succeeded. When the disk refuses it, Microsoft is asked to keep it (a mail with files stays open, since
  they would be missing); when that fails too the window stays and says so. The most a crash or a power
  cut can take is what was typed since the last writing.
  *A text that is too long to be sent* (over 8 MiB of the editor's HTML) is written down like any other, up to 24 MiB (§9.12, "How long a text may be"), and Send says why it
  does not go. It stays on this computer until it is shorter (`Fields::is_too_long`): Microsoft would refuse it, or give it back longer than what is
  read of a mail from outside. It comes back whole: the limits for mail from outside (elements, lines, work) are not for what was written
  here (`SavedBody::read_own`). A longer one is said to be kept nowhere (`CannotKeep`) while it is still in the editor, and what
  was kept before stays. Should a stored text ever not be readable whole, it is not opened, since the next saving would write the
  rest over it. *A file* has its place in the stored draft before it is copied, so whatever ends my-mail, the
  draft shows it as one to attach again; a disk that refuses even that says so on the file's row at once.
- **No message is sent twice by itself.** An attempt is in the database before the request is made, and is
  not made when it cannot be written there. One without an answer is only looked for (`settle_send`, once by
  itself): found sent, it is done; still a draft, gone or not to be told, it waits under "Needs you".
  A draft that is still there does not prove that the request is not under way, so it is not taken as
  leave to try again (§8.1 allows that when it is proven; Graph proves it never). A state in the database that cannot be read
  counts as "may have been sent".

*Drafts at a mail server and at Gmail* (2026-12-25; `writing/versions.rs`, `writing/parcels/saving.rs`). Neither has what Graph has: a draft that is changed in parts. Each
version is the whole message with all its files. At a mail server it is another message, with a `Message-ID` of its own; at Gmail the draft has a number that stays, and its message changes.

- **Every version is noted before it goes** (`draft_copies`: asked, there, leaving). One without an answer is looked for before another goes up beside it, so a crash or a lost answer leaves neither two drafts nor none.
- The answer to a new draft is lost, and another device writes in that draft before it was looked for: when the new message kept our `Message-ID`, that name says that ours was there, and the user is told as below. One case is left: a program
  that gives it another name, as at Gmail. Nothing says then whose it was. my-mail doesn't guess: ours goes up beside it, and both stay.
- The version before is removed only when the new one was seen there. One that another device changed is not ours any more, even if it kept our `Message-ID` (its size says so): it stays, both are kept, and the user is told, also when all that is known is that ours is gone.
- **When**: when the window closes or my-mail ends, and while writing at most once a minute; with more than 5 MB of files only then, as each version uploads all of them. The words are on this computer all the time, and the window says where they are.
- A file that only a version there has (a draft another program wrote) is fetched before that version is replaced. A message without a `Message-ID` or size, or one too long to show whole, is opened as a copy.
- Before a mail goes, it is looked once more how its draft there stands. Is it gone, another device may have sent it: the user is asked ("This draft is no longer on the server"). Was it changed, both are kept: ours goes, theirs stays in Drafts, and a toast says so, as at Microsoft.
  If the server can't be asked, the mail goes after a few tries: that is what the user wants.
- **That a version was gone without us is written down of the draft** (`drafts.was_gone`), in the step in which that version is forgotten or a new one takes its place. So it survives a crash and a normal end. It is said while my-mail runs, and
  forgotten only once it was said where the mail is open, or the user answered in the outbox ("Send anyway", "Open as a draft"): a mail on its way out is asked about before that. What else the server may have of the draft stays noted, and goes with it.
- After a mail server numbered its folder anew, a draft it does not show is not taken for one that is gone: it is looked for again for a while (`OldDraft::Unseen`).
- To another account a draft moves as at Microsoft: the new row has the words, and the old one stays behind until every version of it is gone there.
  When another device changed that version and the mail has gone from the new account by then, it is said all the same (`Left::GoneBefore(None)`): `left_for` goes with the
  mail, `erase` stays.
- Bcc is in the draft, or it would be lost. `versions::make` is the only place that makes what goes up, and it can say "not readable there", as of a mail that goes out signed or encrypted: then nothing readable is asked of the server.
- **An encrypted draft is a version too, encrypted for its writer alone** (`writing/own_draft.rs`), at every provider. To and Cc, the date and the `Message-ID` can be read outside; the subject,
  the text, the files and Bcc are inside. It is known by a mark (`X-My-Mail-Draft`) that stands outside and inside and belongs to its `Message-ID`; an encrypted draft without it is another program's and is
  not opened. What the message can't say (that it quotes an encrypted one, how many files it has) goes along inside, without anything of this computer. Opened on another
  computer it is written down there encrypted as well. One of which a file is missing isn't opened, as the next version would take its place.
  The mark proves nothing: whoever can write into the mailbox can lay a draft there that is encrypted for its owner. It is opened by the owner, read, and sent by nobody else.
- **The copy in Sent of an encrypted mail names Bcc outside** where my-mail lays it there itself (accounts at mail servers): its server had these addresses when it sent the mail, and nobody else gets that copy.
- **At Microsoft** an encrypted draft is a whole message laid into Drafts, while every other draft there is changed in parts. Exchange may write its frame in other words, so what is encrypted in it says whether it is still ours;
  visible text, other recipients or another number of files mean that another device changed it, and both stay. Graph takes a whole message of about 3 MB (`LARGEST_WHOLE`): a larger one stays on this computer, and the window says so.
  A draft that is only signed stays on this computer at every provider.

*Sending through a mail server.* The hub has the message made (a **parcel**) as soon as the mail is in the outbox and its window is gone, with or without a connection, and
then hands it to the outgoing server. This way is for accounts at mail servers and at Gmail; what is different at Gmail stands after it.

- A parcel says what it was made of, and is the mail's only while that is what is agreed to. After any other agreement it is made anew; Undo and "Take back" delete it with its bytes.
- The time to undo does not end before the parcel is there. What the disk refuses is tried again; what only the user can mend (a file that is cut short, a recipient that is none) is said at once.
- No copy of the draft is saved at the server while the mail waits: another device could send it.
- A file that only another message has is fetched first (`fetching.rs`). A draft no server knows of is thrown away without asking one.
- After a restart a mail that was being sent is taken for one that may be out, unless it has parcels and none of them was marked: the mark is written right before the end of the message leaves.
- **One attempt** (`parcels/handing.rs`): it is written that it begins, and only then a task connects, says whom it is for, gives the bytes, **writes the mark** and lets the end of the message leave. The task
  writes nothing else. The hub writes what came of it, in one transaction with where the mail is in the outbox, and begins nothing else for the mail while the disk refuses that. What was refused for good is noted beside the
  database too (`withheld/`): stored is an attempt without a mark, which would go again.
- Before the mark every end means that nobody has the mail, and it goes again by itself. After it only the server's own no does. **Without an answer it never goes again by itself**: the user is asked. "Send again" sends
  the same bytes with the same `Message-ID`, so that a program that has both can tell; such a mail may be out for good from then on, and can no longer be changed or sent without a file.
- **Looking for it** (`parcels/looking.rs`): in Sent, for its `Message-ID` and size, and in the Inbox, for the mail itself, an answer to it or a report that it could not be delivered. One of them is enough, and then the mail is
  sent. **Nothing found proves nothing**: a server may keep no copy, or a late one. It is looked for at once, and 10 s, 1 min and 5 min after the mark (`look_pauses`); meanwhile the outbox says `Checking`, and only then the user
  is asked. Without a connection nothing is looked for and the outbox says `Unsure` at once. While the question is open it is looked for every 15 minutes, at every new connection and when the user presses the button, and what is found closes it. Right before "Send again" there is one look more, which
  sends nothing when the first is found; when nobody answers it, the mail goes, as the user decided.
- Where Sent ends is asked for beside the transfer and noted with the mark (`parcels.sent_end`), as a server's search can be behind: what came since is looked at one by one. A mailbox that does not say so in 5 s
  (`end_patience`) holds nothing back.
- **The copy in Sent** (`parcels/copying.rs`) is a step of its own after "Sent", which nobody waits for and which never leads to another sending. Many servers put one there by themselves and don't say so. It is looked for at once, after 3 s
  and 15 s, and where the server is known to keep copies also after 1 and 5 min. Then ours is put there, read, with Bcc; that is written down first, so after a lost answer or a crash it is looked for before anything is uploaded
  again. When the server's own comes after ours, ours goes, but only when exactly these two are there and each is known (`ImapMailbox::yield_in_sent`).
- What the server takes (size, 8-bit text, addresses with letters outside ASCII) is noted at every sending (`Store::note_post_takes`). A mail to an address it is known not to take
  says so while it is written (`DraftState::is_ascii_only`), and Send stops there (`SendBlocker::International`).
- Who keeps copies is learned from the first mail (`Store::note_sent_copy`, `account_sending`), and what the user chose comes before it: `Server` chosen where nobody keeps one means that there is to be none.
- A mailbox that is full, five refusals, a damaged file or a mailbox without a folder for sent mail: `CopyMissing` in the outbox, with `CopyAgain` ("Try the copy again"). The only copy is here then. A look in Sent that is refused five times ends the same way: the server is asked once to take ours, and its no is what the user hears; with `Server` chosen there is nothing to miss. It is not counted among the mails that could not be sent, as it was; it counts as a change that
  hasn't reached the server when the account is removed. The row of a mail stays until its copy is settled.
- Quitting waits for no look and for no copy; the next start goes on with both. How long nobody knew is counted from the mark, so a mail of yesterday is looked for once before the user is asked.
- Refused for good after that, it is `NotSentAgain`: the first one may have arrived, so nobody says that it did not, and "It was sent" takes it out. When the sealed bytes turn out damaged, "Try again" makes them
  anew from what was written, but only while nothing of the mail may be out: another one beside it would be a second mail.
- An account sends one mail after the other. A refused password for sending is not tried again until the account's sign-in changes: servers lock an account after a few.
- *Quitting*: what is in its time to undo is sent, as at Microsoft. After three quarters of the time quitting has (`quit_patience`) no mail begins, and one that is not marked is ended; the last quarter is for the answers.
  A report that arrived while the tasks were ended is still read and written down.

*Sending through Gmail.* Everything about parcels holds, but Gmail has no end of a message that can be held back. What goes at most once there is a **draft**, so the parcel is laid into one and that draft is sent
(`writing/laying.rs`, `crates/provider/src/gmail_post`).

- **What is asked for is written down first** (`parcels.remote`): that a draft is made, under which `Message-ID` and since when; then which draft it is; and with the mark, that it is asked to be sent. After a lost
  answer or a crash the same draft is found again, and no second one is made. When it is not found, what was sent since is looked through first: the user may have sent it from the phone. When the disk refuses one of these notes, the step after it is not taken.
- **While the draft is there the mail was not sent.** Such a proof mail servers don't have: after an attempt without an answer the same draft is looked at, and the mail goes again by itself, at most as often as others that
  fail (`TriedTooOften` after that). What was sent is known by the message itself, then by its `Message-ID`, then by its words and people.
- A draft that is **gone**, and nothing that was sent is ours, is a question for the user: it may have been sent and deleted. Only "Send again" lays down another one. What was sent since the draft was made counts, not only since it was asked to be sent.
- A draft that another device **changed** is somebody else's text: it stays, the mail goes in a new one, and `OtherKept` says so. After an attempt without an answer it is a question instead: that request can still come through and send what is there. A draft sent from another device as it was is the mail. Gmail sends what is in the draft at that moment and takes no condition along: what went is compared afterwards by its `Message-ID`, people, texts and files, and `SentChanged` says when it was another.
- Gmail reads from the header who gets the mail, so it gets the bytes with Bcc, and takes Bcc out for the others. It keeps the copy in Sent itself: nothing is looked for or uploaded there.
- **What does not go any more leaves no draft there** (`parcels/giving_back.rs`). Taken back, thrown away, sealed in fewer parts or sent from another account, the note stays in the database without the mail
  (`Store::laid_behind`) until its draft is deleted, over restarts and without a connection too. One that was only asked for may come late and is looked for during ten minutes. One that another device changed stays, and `CopyKept` says so.
  When the account is removed in that time, the draft stays in Drafts at Gmail: nobody is signed in any more to delete it.

- `seal.rs` makes the message, whole, from exactly what the user agreed to: once without a word of Bcc, and, when there is Bcc, once more with it for Sent.
  Each sealing has a `Message-ID` nobody can guess; the Date is the moment of Send. The bytes are flushed, read again from the disk, checked as a server will
  check them, and known by their SHA-256. An attached file goes only while its copy has the bytes it was attached with (`draft_files.sha256`, taken while it is
  copied, or read again from the disk when it came from a server). With others, or none, it fails as `FileDamaged`, and `copies.rs` says which files those are, after a restart anew, as only the reason is stored:
  the user has to attach them again. The same is asked before a file goes up to Microsoft. It can be dropped at any time and leaves no file then. What stands against it says what is done (`NotSealed::then`).
- `carrier.rs` hands the bytes over once. It reads them whole and compares them before the server hears of them; the mark is written right before the message ends.
  `Handed::outcome` is what the end means for the outbox. A server that ends the conversation before it has the message is tried again after 5 s, 15 s, 1 min, 5 min, 15 min and
  then every hour, and that is no try (`Wait::Reached`); neither is what this side stopped (`Outcome::NotMade`).
- An answer names what it answers itself (`record::Thread`): from the original's header, or, when only its text is kept, by its own `Message-ID`.

*Mails about meetings* (2026-12-25; `writing/meeting.rs`, `crates/store/src/meeting_orders.rs`). my-mail writes them by itself, from `crates/meeting-mail`: an answer to an
invitation that came by mail.
- **An order is a draft nobody sees** (`drafts.purpose = 'meeting'`): the whole mail in `drafts.meeting`, in the outbox from its first moment, in one transaction with
  the answer it gives (`meeting_replies`). It is never in Drafts, here or at a server, never opens in a window, and always goes as a parcel, with everything that
  holds for parcels: not twice, not again without asking when its fate is unknown. What is agreed to covers all of it, the calendar text too (`MeetingMail::digest`): one
  that reads otherwise later is not sent (`NotAsAgreed`).
- **Its time stamp is the time of the press** (`DTSTAMP`), written down once and always later than that of the answer before, as the organiser's program takes the
  later one. So a second answer takes the place of a first that has not left, in one transaction; beside one that may have left it goes, and the order in which
  they arrive makes no difference.
- **It is in the Outbox only when the user has to do something**; until then its toast has Undo (`TakeMeetingBack`), and the card says how it goes. Sent and thrown away look the
  same to the outbox (`OrderState::Over`), and the store says which it was: the answer stays when its mail was sent or let go as sent, and goes when it was taken back or thrown away.

- **They can't be encrypted, so nobody marked "Always encrypt" gets one without a yes** (2026-12-25; `protection/marked.rs`). `marked_among` asks the keys
  (`Protects::marked`) before an order is queued; when they can't be asked, everybody counts as marked (`Marked::is_certain` is `false`). An order for somebody
  marked is not queued and comes back as `NotQueued::Marked` with the people. It goes when it is given again with a `Marked` that names all of them
  (`Marked::has_all`), which only a press of the user makes: somebody else who is marked by then is asked about anew. Nothing of the question is stored, so
  Undo, a crash or a closed window send nothing. The mark is asked for when the order is queued, not again when it leaves.

*The mails to guests* (2026-12-25; `calendar/mails.rs`, `crates/sync/src/calendars/mails.rs`). At a server that tells nobody, the engine has the mails written once the outcome
of a change is known, and **the outcome and the mails are stored in one transaction** (`Store::item_change_told`): before it nothing is queued, after it each guest has a mail in the
outbox, whatever is cut off. What is in them follows from the event before (kept with the change) and after (the outcome's news):

- **Who hears.** `Told::ByMail`: everybody the change is about. `Told::ByServer` with some it couldn't reach: only those. `Told::Nobody`: nobody. `Told::Unknown`: nobody by
  itself, because they could hear of it twice; the notice stays in `item_notices` until the user decides.
- **When.** The time for Undo was spent before the server was asked, so these mails go at once. `DTSTAMP` is the moment of the click.
- **"Send it by mail"** compares the event as it was with what the calendars have now, takes all open questions about the same event together, and hands the mails to the
  writing hub (`MeetingTask::Tell`), where they have the time for Undo. They are one press: they are taken back together or not at all, and then the question is there again.
  `notice_mails` keeps the press after the question is over: once one of its mails is out, the others can't be taken back. One that was thrown away doesn't come back by Undo
  when another press, or "Leave it", settled its question meanwhile (`StoreError::Overtaken`).
- **What can't be written** (the calendar text can't be read) leaves its notice, and the user hears that my-mail told nobody. The change itself is saved all the same.
- **Who has no mail address** is counted while the mails are written (`Written::no_address`) and stored with the outcome in its notice, as the others' mails go: rooms
  are not counted, nor are people the server named by their addresses. On "Send it by mail" nothing of it is said, as the server may have told them.
- **Whoever is marked "Always encrypt"** gets no mail by itself. The others get theirs, and a notice of its own (`Afterwards::held`, by account, as a
  move has two) is stored in the same transaction, beside the one for whatever else is left. `After::held` names them, several changes of an event in one.
  `CalendarCommand::TellReadably` has the mails written after all, `Seen` leaves it. "Send it by mail" for somebody marked is answered with `TellingAsks`.
- The writing hub begins after the calendar's. What is queued before it hears is kept by `Mailer`, and is in the outbox anyway.

*Signed and encrypted.* A mail that is to be protected goes out as a parcel at every provider, Microsoft too (`writing/protecting.rs`, `Protection` in `crates/store`).

- **Nothing readable is made in the place of what can't be protected.** Without a key of ours, a key of everybody it goes to, the helper program or
  a passphrase there is no parcel, and so nothing to send: the mail waits in the Outbox and says why (`FailureReason`). What was found out while it
  was written counts for nothing there; whose keys there are, and whether the user has to be asked about one, is asked anew. The only ways to a readable
  mail are the user's own switch and "Send without encryption".
- It is sealed **once**, for what is really sent. The copy in Sent is the encrypted message itself, which our own key opens too.
- **Whoever is in Bcc gets a part of his own**: the keys that open a message stand in it for everybody to see. The part that failed goes first when it is
  sent again, and one of which a part went out can't be taken back or sealed anew.
- **A draft of it is never readable outside of memory** (`closing.rs`, `sealed_drafts.rs`): text and files are encrypted for its writer before they are
  written down, the table refuses a row where that isn't so, and only a version encrypted the same way goes to the server (above). What was saved readable at the server
  before Encrypt was switched on is deleted there for good, over restarts and offline too; until then the bar says so. When it can't be encrypted, the last
  version that could be stays and the window says that the newest isn't saved.
- **It is noted which key of ours opens a draft and each of its files** (`sealed_for`), because that key may be replaced or removed, and the draft may
  go to another account (`closed_for.rs`). What another key opens than the account's is closed anew beside the hub, one draft at a time, and stays the
  same draft: its version, and with it what the user agreed to send, does not change. **A key is removed only after the drafts have left it**
  (`ForDrafts`): from the moment it is to go nothing is closed for it, and the drafts and unsealed messages nothing else would open are named, with those
  that were thrown away and that Undo still brings back. With any that the user didn't agree to lose (`KeysCommand::Remove::with_drafts`, by their
  numbers, none at first), the key stays and the user is asked again. While one is still being encrypted, or when nobody answers, nothing is named that could
  be agreed to, and the key stays.
- **The passphrase is tried on the key that is asked for.** An account may have a key and a certificate; the bar, the Outbox and what is opened all
  carry the same `OwnKeyId` (`NotProtected::Locked`). A new key of somebody else is agreed to by its name, so one that came while the bar was
  shown is asked about again.
- **An answer takes its text from what was opened** (`Opens`, `writing/open.rs`), never from the screen. One to an encrypted message is encrypted by itself.
  Nothing of the message is quoted while it is closed, when it isn't certain whose it is (`Rules::is_never_quoted`), or when the account has no key; also not
  what stood around it. Of one that is encrypted in part, the text around that is quoted and no frame. One that is signed alone is quoted as any other.
  What was in a protected message is on no server, so its files come from there too. Whom the answer goes to, and its thread, stand outside.
- `guard.rs` finds out while it is written what could be done, and what the bar says. Send waits for the answer that belongs to what stands there now.
- **An error never means readable.** When the keys can't be asked, whoever may be marked "Always encrypt" counts as marked (`Unsure`, `WithoutKeys`), so
  Encrypt goes on by itself, and off again once it is known better. A mail whose way isn't known, or whose newest text isn't kept in that way yet, is
  not put into the outbox; when my-mail quits in that moment it stays a draft. That Send was pressed when its way wasn't known is written down of it
  (`drafts.held_back`, migration 47, `held_back.rs`), and the user is told once at the next start.
- **Nothing is told before somebody hears it** (`listening.rs`): the core reads what was left at the last end before there is a window. Every notice waits for
  `WritingCommand::Listen`, which `Compose` sends once it is attached, and what is said only once counts as told only then. The other hubs do the same in
  the way that fits them:
  - *Changes to mail that failed* come after `ActionCommand::Listen`, from `Actions`, and stay "not told" in the store until `ActionCommand::Seen`, which is sent
    when the user is done with the toast (`Store::failures`, `Store::failure_was_told`).
  - *Changes to events* that wait or stopped, what is left after them and what was written and not sent are told again on `CalendarCommand::TellAfter`. Every object that
    needs them asks when it is made.
  - *How old this version is* is told, and noted, after `AppCommand::TellAge`, from `MailStatus`.
  - *What is said once and stored nowhere* (`dispatch.rs`, `Once`: a removal that couldn't be finished, a contact's change that stopped, a rule that is gone or may not be
    changed) waits in the dispatcher for the object that tells it (`Dispatcher::attach_for`).
- **Several of these never cover each other**: `Toasts` says them one after the other (`tell_in_turn`), and each is done with only when its own toast was.
- **What a draft leaves behind is deleted for good** (`drafts.erase`, migration 41): at another account, before it was signed or encrypted, or saved past the
  store. The draft here has all of it and may be encrypted later, so nothing of it goes into Deleted Items, and a copy that lies there already is
  deleted from there. Files that are only in such a copy are fetched before it goes.
- **Only a draft that is to go out readable is saved at a server** (`versions::may_be_readable`, and `ask_draft_copy` in the store). The wish stands in the
  draft's own row, so it holds before Send, in the outbox and after Undo; while the first of it is still being encrypted the open window says so.
- **A subject that stands only inside stays inside** (`MessageSummary::hides_subject`, `HiddenSubject`). An answer says it only in a mail that hides it too:
  OpenPGP does, S/MIME doesn't. Everywhere else it is "Encrypted message", in the window, in the draft at the server and in what is made at last, also
  when the switch or the keys change. What the user types where others can read it is his own.
- A draft that another program encrypted isn't opened, and one that it signed is opened as a copy, so that the original stays.

`tests/sealed.rs` holds both against a store and an outgoing server that does something wrong at each step; `tests/sealing.rs` holds what the hub does with the first,
and `tests/handing.rs` what it does with the second. `tests/looking.rs` has the looks and `tests/copying.rs` the copy in Sent. `tests/upgraded.rs`
opens the outbox of an earlier version and proves that what waited there goes once.

`tests/steps.rs` ends the hub, and fails a request, at each request of a sending in turn, whether the
server did it or not.

- **What goes out is what is here.** `/send` sends whatever the server has, so right before each attempt all of it is
  read once more (`server_draft::Courier::check`): text, people, files, and the folder it is in. The date is not enough to go by, it has only
  seconds. Changed on another device: ours becomes a draft of its own and that one is sent; theirs stays in Drafts and a toast says so (after four times
  in a row it is given up, so that it leaves no drafts for ever). **Deleted there** (Deleted Items, a folder in it, Recoverable
  Items, or gone for 30 s): it is not sent and waits under "Needs you" until the user says that it goes all the same. **Sent there**:
  it waits there too, and there is no way to send it again, only to open what is written here as a new draft. Between this
  look and the request there is only the writing down of the attempt.
- **What is next follows from what is stored** (`parcels.rs`), so it makes no difference where my-mail
  ended: throw away on the server, look for, save the text, upload or remove files, compare, send. When the
  accounts or the drafts cannot be read at the start they are read again every 15 s, since nothing would go on without them. Text and files go side by
  side; a message is sent only when the server has all of it.
- *Drafts are real server drafts* (`POST /me/messages`, then `PATCH`), so they appear in Outlook on the
  web and on the phone. An answer is made by `createReply`, `createReplyAll` or `createForward`, which keeps it in its
  conversation, and then written over with ours; when the original is gone, or the user writes from another
  account, it is a new mail. The first saving of a draft notes that it was asked for, so that after a
  crash the draft is looked up by its key and not made twice. An answer has no such key: one spare empty draft can be
  left behind.
- *Changed on another device.* Graph documents no "only if unchanged" for a message (§9.12, "To try in the live run"). The draft is read before it
  is written, and compared (a hash of subject, people and text) with how our last writing left it, which the answer to that writing says and
  not a later look (§9.12, "Which answer proves what"). If it says something else, **both
  are kept**: ours becomes a draft of its own and a toast says so. Merging would guess, and asking would interrupt the writing. Between that look and the
  writing a change can still be written over. A draft that was deleted there and is written on here becomes a new one in Drafts, without a word: what was
  written must not end in Deleted Items, which is emptied one day. A draft nobody changed here is read again from the server when it is opened; the newer one takes its
  place only if nobody opened or changed the one that is here while the server was asked.
- *A conflict* (409 or 412: something else was changing it at that moment) is tried again four times before it counts as refused.
- *From another account*: the draft moves, and the one in the old account goes to its Deleted Items. Files
  that were not on this computer are fetched from there. The old one may have been sent from another device: which draft took its place is
  written down in the same step (`drafts.left_for`, migration 16), and that one is not sent until the old one was looked at, also after a restart. It does not wait for
  what only a sign-in helps, or once asking again did not help: the user may have left that account for that reason.
  Before the draft moves, whatever still runs for it is stopped *and waited for* (`parcels::Work::stop`): a save that wrote down its message only
  afterwards would give the new draft the old account's message, and our own deletion would look like one made elsewhere.
- *What was agreed to is one record.* The outbox keeps what the user agreed to send: this version of the text, from this account, with these files
  (`outbox.agreed_*`, migration 17). It is written in the same step as the message's state and as whatever changes it ("Send without the files" takes the
  files out in that step), and the check right before the sending clears nothing else: what does not match it exactly fails (`NotAsAgreed`) and
  waits for the user. A file the user refused stays refused: "Try again" sends without it, and `Failed` names it as long as it is still there.
- *What the user takes back wins over the disk.* When a message must not go any more and the outbox cannot be told (the disk is full), it is
  noted a second time in the name of a file, which needs no room (`withheld/`, §6), and the outbox is tried again every 5 s. After a restart what is noted there is
  not sent and waits under "Needs you"; while the note cannot be read, nothing is sent. A disk on which not even a file can be renamed until my-mail ends
  is the one case left: then the order stays as it was written.
- *Files* are copied beside the database at once (`drafts/`, §6), so that what is sent is what was
  attached, whatever happens to the file. A file whose upload got no answer is looked for in the draft's list first,
  each time before it is sent again; when it arrives even later, the second copy is taken out before the message goes.
  One that cannot be uploaded holds the message: it is never left out without a word. Neither is one added without a word: what a sender or another
  program calls a picture of the text, and the text does not show, is a file in the list, and what `createForward` adds beyond that list is taken out.
- *What is typed after Send belongs to the mail.* Send, Close and Discard are only noted when a file is still being copied or something is not
  written down yet; the user can go on typing, and nothing says that they should not. So right before the window goes the editor is asked for its text
  (`ContentWanted`), and everything the user did up to then is heard first (`Hub::go_on`). Sending the older text would lose words without telling, and
  locking the editor would make the user wait for a disk. What is missing, or to be asked, is said when Send is pressed, not after the wait.
  Close after Send does not take the sending back; Discard does. An editor that gives no text for 5 s (`text_patience`) keeps its window, with a message;
  only Discard goes on without. When the account is removed meanwhile, the mail is not sent from another one by itself: Send has to be pressed again.
  **Every Send is answered**, by `Closed`, `Blocked` or `Asked`: also when it stops for something that is found out only after it, as that another device sent the draft
  (`SendBlocker::SentElsewhere`) or that the account is gone (`Hub::stop_send`).
  **That another device sent it is told in one way only** (`Hub::tell_of_another`), wherever it is found out: while the draft is saved, when its other version is deleted,
  with a copy that was left in another account or saved with Microsoft alone. What is said there also stops a Send that waits, takes a mail that still waits in the outbox out of the
  queue ("Already sent from another device"), and answers a press on Send within a second of it with `Blocked`, for nobody could have read it by then. A notice that goes past this
  fails every test (`Hub::emit`). A copy saved with Microsoft alone names the draft that took its place (`left_for`), which waits until it is known what became of the copy.
- *Quitting while a file is copied* waits for it as long as for a message (2.5 s). One that is not whole by then stays in its draft as a file to attach
  again. Was Send pressed, the mail waits in the outbox under "Needs you" and names the file; without Send it is a draft. The same when it turns out only while quitting that another device sent it: "Already sent from another device". A text too long to be sent (over 8 MiB, up to 24) is written down all the same.
- *Pictures of the text* that the user deleted stay with the draft (undoing brings them back) and are taken out when it is
  sent.
- **Undo send** (10 s, a setting) begins when the last file is uploaded. Nothing is sent before it is over, so the
  undo is certain. After a restart nothing is held any more. Quitting ends the time and gives what is on its way about 2.5 s; the
  rest goes at the next start.
- *Waiting*: for the connection (tried when the system says it is back, and every 15 s), for the sign-in, or
  5 s, 15 s, 1 min and then every 5 min, unless the server says how long.
- *Thrown away* means hidden here for 30 s, for Undo, and only then deleted on the server, if it is still a draft there and still what was seen last.
  A version another device changed since stays in Drafts, and a toast says so (`Notice::OtherKept`): nobody here has read it. The same holds for the copy a
  draft leaves in the account it moved from, and for the other version of `DropOtherVersion`, which is asked about again.
- *An account that is removed*: what is open goes on with another account; what is stored waits for Undo and
  goes with the account.
- *Suggestions* are the contacts and the groups of all accounts, and people from the mail in the database; nothing is collected: people written to first, old
  habits fading (half after 90 days), machines (`no-reply`) only when they were written to.
- *From* is always the account's own address. Graph's draft in `crates/graph` has no other sender yet, so an answer
  to mail that came to an alias does not go out from it.

### The calendars' engine

`crates/sync/src/calendars` keeps the calendars of one account current and brings to the server what the user changed there. It is the same for every
provider: it works with `Calendars` (`crates/provider`) and the store, and never asks which provider it is (2026-12-24).

- **One request at a time for each account**, in this order: which part of each calendar is wanted, the user's changes, what the user looks at, the calendars
  that are shown, the hidden ones, the list of calendars, events that have to be read whole. A page never holds up a change longer than itself. `plan.rs`
  decides it, without a clock or a network of its own, so that it can be tested in any order of events.
- **How often**: a shown calendar every 5 minutes, hidden ones and the list every hour, and 3 s after an own change or a mail about a meeting. What the
  user looks at beyond a year from today is read when they look, unless that was done in the last minute.
- **What an error means** is said once, in `ending.rs`. Of the whole account: no network, a busy server (as long as it says), the sign-in, the keyring. Of one calendar:
  everything else; the others go on, and that one is asked later and later (1 to 30 minutes). A server that fails three times in a row is left alone as a whole.
- **How a change ends.** Only a refusal at the first try proves that nothing was done, and only that ends a change without an answer. After
  any other error it is asked for again, and the provider looks first whether it was done. Whether it is the first try is the store's word; the engine never decides it.
  Trouble of the account counts no try against a change.
- **An outcome is never lost.** When the store cannot take it (the disk is full), it is kept and stored before anything else is asked for. When my-mail ends in between,
  the change is asked for again at the next start, as one that may have been done.
- **Changed elsewhere**: nothing is written over it. The change waits as a question, and the event is read again at once.
- **What is left to do** after a change that went through (people the server did not tell, wishes it did not take, single meetings a cut could not carry over) is kept with it as
  `Afterwards`, for whoever writes to the people.
- **A move to another account** needs that account's client. While it is signed out, or its server is busy, only the move waits.
- **A calendar that is gone** leaves with the list. A colleague's is on no list: it goes when its own server says twice in a row that it is not there. A
  refusal (403) is not that: what was read stays, it is tried again later and later, and `CalendarNotice::Closed` names the calendars it is so with (2026-12-25).
  It is never the account's trouble, and how old such a calendar is says nothing about the rest.
- **Counting** a series (Google and `CalDAV`) needs no server. It runs beside the requests, on threads of its own, and so also without a network. When the computer
  comes to another time zone, or the zones' rules change, everything is counted again.

### The contacts' engine

`crates/sync/src/contacts` does the same for the address books of one account, by the calendars' plan (`calendars/plan.rs`), with address books in place
of calendars and windows (2026-12-24).

- An address book is read every hour, when somebody looks at it, and 3 s after an own change. When the user switched the contacts of an account off, only
  what waits is still sent.
- **A change is compared with what the user saw when they made it, always.** When an earlier change of theirs is done, a later one takes from the server's
  answer only the fields the earlier one wrote (`change_own`, `store/src/calendars/seen.rs`). Everything else in the answer can be somebody else's.
  The store says which fields, and the provider joins them (`Seen`), as only it can read what is kept. A field the server answers with something else than was
  wished is not taken over either: whether the server writes it its own way or somebody was there meanwhile can't be told, so the user is asked when they
  change or delete it later.
- **What an own change hides is asked about too.** A change that waits lies over what the server says. Where somebody else wrote something under it, a later
  change was made without knowing of that: before it goes out for the first time, or is planned, the user is asked, and what they agreed to is not asked again.
  Of a contact's field with an own change over it, the user knows what they saw when they made that one: a later change is compared with that
  (`note_hidden`), so nobody is asked about a note that only they had touched.
- **A long reading doesn't undo what the user just did.** A reading from the start can go on after a call of ours was answered, and still say what was
  before it. What the call brought stays, and the contact is read by itself, so that nothing somebody else wrote meanwhile is missed (`contacts/news.rs`).
- **A contact that is gone may only have another id.** Some servers give one by themselves, and their lists say so later. Whoever is to be deleted
  and isn't there is deleted here at once, but the deletion stays until a list that was read an hour later still doesn't name them (`LAG`,
  `contacts/outcomes.rs`): if they come back under another id, they are deleted under that one. Who was to join a group and wasn't found is looked for in the
  same way (`contacts/sought.rs`).
- **An answer counts only for the sign-in it was asked with.** One that comes after a new sign-in says nothing about the new one.
- **Whatever comes to rest is told, once.** Most changes stop with the answer to their own request; some stop in the store with what became of another
  one. When nothing is left to ask, each engine looks at what waits, and tells what stopped since (`sync/src/at_rest.rs`).
- **What was hidden stays hidden until the user was asked about it** (2026-12-25). An own change that waits lies over what somebody else wrote. However that change ends, done, refused,
  let go or taken back, the later ones made on top of it still ask first: this is noted with them before the change that hid it goes (`saw::remember`). Only the answer to "somebody
  else changed this" counts as having seen it. After any other answer ("who tells the others?") the change stays compared with what the user saw when they made it.

### The calendar's hub

`crates/core/src/calendar/hub.rs` is one task for all accounts, between the engines, the store and the interface (2026-12-24). It takes
`CalendarCommand` and tells `CalendarEvent`; nothing in it is a sentence, a pixel or a colour of the theme.

- **It begins and ends the engines** with the accounts (`engines.rs`, `clients.rs`). Whoever changes the server of an account's calendars first waits until nobody
  works there (`places.rs`): what one server said is never written among the calendars of another. Work that does not end in time leaves the server as it was.
- **A view is worked out of the store**, never handed on from an engine: a notice only says that it is to be read again, and many of them are one
  reading. What comes to the same is not told again. A view that is asked for is always answered, with the number of its request.
- **It has the clock**: at each full minute the present, what is over and what can be joined are worked out anew, and after sleep or in another time zone everything.
- **What is chosen stays chosen** by its key while the rows change, and goes on to the days beside with the keys (`chosen.rs`, `keys.rs`).
- **Without a calendar of its own yet** an account shows what the agenda has kept of it, once; the agenda still reads by itself until the hub takes over.
- **What the user does is an `Act`, and one thing answers it** (`acting.rs`, 2026-12-25): it is stored (`Done`), something has to be asked first (`Asks`, and nothing was
  done), it can't be done (`CannotBeDone`), or it is so already (`NothingToDo`). The hub keeps no open question: the interface sends the same act again with what the user
  agreed to (`Agreed`), and the hub works it out anew. So a question that is left open for an hour, or a window that is closed, holds up nothing.
- **A copy is a new event** (`Act::Copy`): what can only be read is copied into the calendar for new events, one meeting of a series as that meeting alone. People, files,
  reminders and categories stay behind, and what is private stays private or is asked about (`Question::CopyNotPrivate`); a link to join comes along in the description, so nobody is invited by it and nothing is written to where it came from.
- **Who sends an account's invitations** is told while its page is open (`CalendarCommand::Telling` → `CalendarEvent::Telling`): what the server says and what the user
  said once and for all, again whenever either is something else. `SetTelling` changes the choice, or with `None` has the user asked each time.
- **A move says how far it is** (`Moving` in `waiting.rs`). When it was first handed out is what the store wrote down before it (`handed::first`); a day later it counts as
  late, until the user has seen that (`CalendarCommand::SeenLate`). That it was said in passing (`SaidLate`) and that the user knows are kept in the store
  (`Store::note_late`), so that no restart says it again. A move that ended for certain with the event where it was *begins anew*
  (`Act::GoOn`): all is asked again, and it is made under another key, as a server may still know the old one. Where nobody can say how far it came, the same call goes out
  again, under the same key, so that nothing is made twice. It *begins anew* only when it is proven that no copy is left: a copy that somebody changed half-way
  leaves both (`MoveOutcome::BothStay`, stored as `both_stay`), and whatever refuses to take a copy back, or only the look at it, is "not seen" and never a plain refusal. The days that would come back stand behind the problem in the store (`would_come_back 20270112`).
- **What was agreed to holds for the event as it was then.** The event is looked at when the question is asked (`Store::event_sight`), and the change is stored only when
  nobody else has written to it since (`Store::add_seen_change`, in one transaction). Otherwise the question comes again, with the event as it is now.
- **Nobody gets mail without the user's word.** Who is told, how many, and what an earlier change that was let go may have sent already (`Store::told_before`) are said before. One that is on its way for the first time is not counted: the next change waits for its answer.
  What people hear of waits as long as Undo send, everything else 10 seconds. The first answer to an invitation is the user's word already, and asks nothing.
- **"Always do this" is kept for the one account the question named** (`Question::WhoTells`): the one whose server leaves it open, which in a move can be either. Where nobody was
  asked, nothing is kept.
- **A move between two accounts can write two mails, and each follows its own account.** The invitation goes by what always holds for the account it goes to
  (`MoveCall::telling`), the cancellation by what holds for the one it leaves (`MoveCall::called_off`). One question is asked at most, about an account whose server leaves it
  open and that has no answer; where a server certainly tells nobody my-mail writes itself, and nobody is asked. An answer that the others are told is for the accounts whose
  servers leave it open. **"Nobody" is for the whole move**: no mail goes from either account, but where "Always do this" says otherwise. The same holds when the question comes
  only later (`MoveCall::told_by`). Where a server can't keep quiet, the user is asked whether people may hear of it.
  That yes is for such a server: an account of which "nobody" always holds stays silent everywhere else (`Telling::ByServerOnly`), and my-mail writes nothing from it, also
  not to people the server says it did not reach. This holds for a move as for every other change.
- **A whole series loses at Microsoft only what the user was shown.** What they agreed to goes along in the call (`EventWork::Change::loses`), and the server is looked at once more right before the
  change. Is it something else by then, nothing is written, and the question comes with what it is now (`EventOutcome::WouldLose`). Exchange has no condition for all meetings of a series
  together, so what somebody writes in the instant between that look and the change is still lost. Google and CalDAV servers keep what differs.
- **In a file a meeting that differs says everything itself**, also what it only has from its series. So a change of a CalDAV series, or of "this one and all later ones", is written into
  each of them too (`Writer::say_to_all`, `dav/carrying.rs` in the provider crate): a field where the meeting still said what the series said, and of the people only the difference. Whoever is
  uninvited is in none of them any more, and a meeting's own title, place and guests stay. The time of a meeting that was moved is its own.
- **What waits is shown as that server will have it** (`calendars/shown.rs` in the store crate, 2026-12-26). The rule for a meeting that differs is one, in the model (`EventWish::carried`,
  `carried_kind`): the CalDAV writer uses it, and `EventRecord::with_series_wish` shows by it. In a file such a meeting takes what it had from its series, and comes along into the new series of a cut, where
  it has a row of its own as long as the cut waits. At Google and Microsoft it stays as it is, and what a cut loses is not shown in the new series. Microsoft puts back what differs, and what was called off,
  when a series takes place otherwise. Each wish is kept with the series as it was before, and the changes of a meeting and of its series are laid in the order the user made them. So somebody who was
  uninvited is not in the list when the people of one meeting are changed meanwhile, and is not invited again.
- **A message to the guests is offered only where it goes out.** To end a series no server takes one, so "this one and all later ones" is asked without the field; from the first meeting on it is the
  whole series, and the message goes along. One that is given all the same brings the question again.
- **What stopped is told once, and what waits always** (`waiting.rs`): also with the calendar closed, and after a new start. A change that guests may have heard of is not let go
  before the user knows that. A change that only this computer refused was never sent: its record of being handed out goes (`handed::not_sent`), and for nothing else.
- **Why a change failed is one of a few reasons** (`WhyNot`), taken from the first word of the problem in the store. That word is the refusal's own name where there is one, else
  the kind of the error.
- **A form is held in the core** (`form.rs` without any reading or writing, `hub/forms.rs`, 2026-12-25): the interface sets one field after the other and shows what comes back.
  It is on the disk a second after the last change, on closing, before it is sent and when my-mail ends. **Sending stores the change and forgets the draft in one transaction**
  (`Store::send_event_draft`), and Undo takes the change back and brings the draft in one (`Store::undo_sent_draft`), also after a new start: until the change is handed out the draft waits beside it (`sent_step`): whatever breaks off in between, it is there once, and nobody
  is invited twice.
- **Only what differs is sent.** The form keeps the event as the user was shown it beside what they made of it. What somebody else changes meanwhile is told, and until the user has said whether
  it is taken over nothing can be sent. What the user does with the event in the grid is followed without a question. An event that is gone is never made anew unasked.
- **Words that no list says are read when somebody looks at the event** (Microsoft's lists leave them out). Until then, and without a network, they are locked and everything else can be changed.
  They are never sent as empty.
- **The files of an event** (`files.rs`, `hub/files.rs`, 2026-12-25). `Attach`, `Detach` and `TryFileAgain` of a form copy what the user chose under `drafts/` (`calendars/files.rs` in the store crate), at once
  and beside the hub, so the file may change or go afterwards. A copy belongs to its draft and to the change it is sent with, for a while to both, as Undo makes a draft of it again; what neither needs is
  swept. A form that is closed while a file is copied says so when it is opened again. Nothing is sent while one is copied or missing (`FormProblem::FilesComing`, `File`).
  - *Only events at Microsoft take files*, in one's own calendars, up to 150 MB each. Elsewhere `FormOffers::files` is false, and a calendar that is chosen afterwards names them among what it can't keep.
  - *At Microsoft files come before the guests* (`graph/files.rs` in the provider crate): a new event is made without them, gets its files, and only then its people, so that the invitation is of the whole event.
    Every step can be asked about again after an answer that was lost. When a file or the invitation is refused for good, the new event is deleted again before the error is told; a server that is away or
    busy never ends it. The same holds for the second series of "this one and all later ones".
    A new event is read before it is deleted (`give_up_new`). When it has people, whom an earlier try may have invited unheard, or somebody else changed it since that try, nothing is deleted and
    nobody gets a cancellation: it is saved, with `Told::Unknown` when it was to have guests. When it can't be read, the outcome is one nobody knows (`CalendarError::NotSeen`), and it is looked at again.
    A second series that has its people from an earlier try is ready: nothing is attached or asked again, and the old one is ended. When one of them can't be read, that is so only if nothing else
    differs and just as many are there as were wished; its files are looked for, and the outcome says `Told::Unknown`. Otherwise both series stay, as ending the old one could take a meeting from
    somebody who was never invited to the new one.
  - *A cut that is refused leaves one series, at every provider.* As long as the old series goes on, whatever is refused for good takes the new one back (`give_up` in the provider crate's `graph/cut.rs`
    and `google/cut.rs`, and in `crates/dav/src/write.rs`). Its guests can have an invitation and a cancellation by then, so the change ends at once (`CalendarError::TakenBack`, with why) and is not tried
    again by itself. When the new one stays, as deleting it is refused or somebody changed it, the outcome is one nobody knows (`CalendarError::NotSeen`) and never a plain refusal. **After a request whose
    outcome nobody knows nothing is taken back**: the old series may have ended, and with the new one every later meeting would be gone. Nor is it once the old series has ended. At a CalDAV server
    `Split::Refused` says what became of the new one (`Second`); where nobody heard of it the refusal is a plain one. Google never takes an id twice, so there a cut that was taken back always ends, also without guests.
    A new series that a CalDAV server refuses for good to delete is both of them for good: `Second::Unsure`, told at once and not asked again.
  - *A cut that was taken back is tried again under another key* (`calendars/again.rs` in the store crate, 2026-12-26). `CalendarError::TakenBack`, and `EventOutcome::TakenBack` around a question, are the
    only proof that what was made under the key is deleted; the store notes it (`item_changes.taken_back`). "Try again" and "Keep mine" then give the cut a new `NewItemKey` in one transaction, with every
    later change that names its series, and the plan is made anew. After an outcome nobody knows the key stays, as it is what finds the series. When the answer to the deletion was lost, Google says under the
    old key that its series is gone: with the old series as it was that is a cut taken back too, and no change by somebody else. At a CalDAV server a cut that is asked for again and finds no new series sends it
    with a higher `SEQUENCE`, as guests may have its cancellation, and a program may ignore an invitation that isn't newer.
  - *Called-off days that Exchange brings back* are called off again a few times, and looked at once more after the last: only those that are really there are named.
  - *A change adds first and takes off last*: the new files, then the rest of the change, then the files that go. What is refused leaves the event with its old files, and what was attached for it goes
    again. Guests get what was taken off with one more update.
  - *Files taken out for a whole series* were seen at one meeting, where Exchange can give them other ids. `FilesWish::seen_at` names that meeting and `FilesWish::known` how each file stood among those like
    it; the provider finds it among the series' own by name, size and place. One it can't find with certainty stays, and the outcome is not `is_as_wished`, which the user is told.
  - *The files an event has* are asked for only by whoever shows them (`CalendarCommand::Files` with `FileAct::List`), never for the quick look, and again when the event changed. They are opened
    and saved by the same code as attachments of mail (`reading/files.rs`), with its checks: no program is opened, and the name is made safe. In iCalendar they stand in the event itself; a link opens in the browser, and its card names the host (`link_host`), as the file's name is a stranger's. Mail does the same (`AttachedFile::link_host`).
- **The calendars themselves are managed by one command** (`pane.rs` without any reading or writing, `hub/pane.rs`, 2026-12-25): `CalendarCommand::List`, answered once with
  `ListAnswer`. Hiding, the colour and where new events go (`calendars.for_new`, migration 42) are this computer's and ask no server; another name, a new one and a deletion are changes like
  those of events, without Undo. What may be done with a calendar comes with it (`Offers`), so no rule of it stands in the interface.
- **A calendar is deleted only by somebody who was told what goes with it.** The deletion carries what the user was shown (`Goes`), and is asked about again when more would go by then. What waits in
  it is given up in the same transaction (`Store::delete_calendar`), as the question says, and none of it is sent first; what the server was asked for already has its end before that.
- **A colleague's calendar is closed here and nowhere else.** The way back is the hub's memory until my-mail ends: it is opened anew, with the look it had.
- **A colleague's calendar is opened by one command** (`shared.rs`, `hub/shared.rs`, 2026-12-25): `CalendarCommand::Shared`, at work and school accounts of Microsoft only.
  - *The permission is asked for only when it is used.* The hub looks into what the account granted before it sends anything and answers `NeedsPermission`; the browser is the interface's, and
    the same command comes again after the sign-in. One that is in the list is shown without the permission and without a network.
  - *A "no" counts only for the sign-in the account has now*, as without the permission everything looks as if it were not shared: after a new sign-in the server is asked once more, and before
    "not shared" is said the permission is looked up again.
  - *Nothing is opened that the user didn't agree to*: where only busy times are shared it says so first. A question that was given up, or that a newer one took the place of, stores nothing. After a minute
    without an answer it ends.
  - *There is one calendar of a person*, whatever the capitals of the address. When they share more or less than before, the new one takes the old one's place, colour and all, and Undo brings that back. One
    with something unsaved in it is not replaced.
  - A shared calendar that was accepted in Outlook is in the account's own list, and Microsoft doesn't say there that it is somebody's main one. Opening it by the address as well shows it twice.
- **The small month is worked out beside its view** (`small_month_view.rs`, 2026-12-25) from the core's `Stretch`, `week_number` and `plus_months`, with the days of `Shown` and the week of `Preferences`.
  It has a place for the keys and is turned without a view being asked for, which the core has no part in; the core had a second one that nobody heard, and it is gone.
- **How the user's week is comes from three places** (`preferences.rs`, `hub/preferences.rs`, 2026-12-25): what they set, else what their mailbox says (Microsoft's working hours, Google's when its
  settings may be read; the first account in their order that says any), else the desktop's first day and Monday to Friday. What a mailbox said is kept (`work_times`, migration 43), so a start
  without a network looks the same. Nobody is asked for a permission because of it. Google's hours of each day become one span, from the first to the last.
- **A new event gets its reminder and its link here**, not in the interface: the reminder of the settings when it has a time and its calendar has none for all its events, and a link with its first
  guest where the calendar makes links. What the user touched stays as they left it.
- **The search among the events** (`search.rs`, `hub/search.rs`) goes on while it is open, whether a view is or not: it is asked of the store again whenever an event changed, and each second while events
  wait for the index. A series is one row in what is to come and one in what is over (`Store::search_events`). Its last searches are apart from those of the mail (`recent_event_searches`).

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
  both are typed errors and nothing is changed. The directory, or one above it, may be a link (a home on
  another disk): it is resolved once when the store opens, and the database, its side files and the
  store's other files are opened below the resolved one, because SQLite refuses a link anywhere in a path. Errors
  and `Store::path` keep naming the directory as it was given. Each file is checked and tightened through the
  one descriptor it was opened with (`fstat`, `fchmod`), never by path twice; a side file that is
  not a plain file or is someone else's is refused too. On Windows and macOS the folder is the system's
  own place for it, and Windows has rights for the user and the system alone in place of modes (§9.17). Logs never carry the database's path. The
  connection runs in WAL mode with `synchronous=NORMAL`: a power cut may lose the last transactions, which is
  right only for what the server can be asked for again (a sync's pages, its answers) and for small choices of
  how things are shown. These run with `FULL` and are on the disk when they are answered: what the user did
  (every step, Undo, a time to snooze to or that has come), the work handed out to be sent (so that after a
  power cut it is asked about, not repeated), what is being written, answers to invitations and
  automatic replies that are not on the server yet, and the account writes that go with a keyring write (adding,
  confirming, marking or unmarking a removal, deleting), so that one cannot be undone and the other
  kept. Where a file system allows no WAL, everything runs with `EXTRA`. SQLite is the one we build in, and at least
  3.53, or the store does not open; foreign keys on, a 5 s busy timeout,
  SQLite's defensive mode and an untrusted schema. The schema version is `PRAGMA user_version`
  and `PRAGMA application_id` marks the file as ours ("myML"); each migration runs in its own
  transaction with the version it sets. A file that is not SQLite or is damaged, another
  program's database, or one from a newer my-mail is refused with a typed error carrying its
  path and is never changed; the interface offers to move a damaged or foreign file aside, and
  the store never deletes anything by itself. Read-only and full disks are typed errors too. A full quota is one: SQLite names only a full disk so, so after a write that failed the store tries whether anything more can be written there (`error.rs`).
  Accounts are keyed by a random id of ours (a GUID that keys everything the database keeps about
  the account) and are unique by directory and user (`tid`, `oid`), which is how "already added"
  is recognised. The keyring entry is filed under that identity (`<oid>.<tid>`), not under our
  id, so it is found again after the account is added anew or the database is replaced. An
  account's kind (work or personal) follows from its `tid` and the schema refuses a row that
  says otherwise. A removal waits in the row (`removal_pending`) until it is final, so a crash in
  the undo window leaves the account hidden and the core finishes the removal at the next start
  (§5, "Accounts in the core"). A mail server says no name with a sign-in: an account without one takes, once, the name its newest
  sent mail from its own address carries (`is_named`, `Store::name_account_from_sent`), each time its mail is up to date until then. Mail
  in other folders is not asked: anybody can write from this address. What the user typed stays, an empty name too.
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
  design's), `folder_pane_shown`, `reading_pane_shown`, `density` (`comfortable`, `compact`), `previews`, `conversations`,
  and more like them; those of the calendar are an object of their own under `calendar`, in words too (`"work_from": "08:00"`).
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
    by conversation, by correspondent, by subject; a partial index of unread messages
    (`WHERE is_read = 0`, which also counts "Other · 3" without a scan) and one of flagged messages
    across folders (`WHERE flag = 1`, the Flagged favourite, by the day it is due, what has none last). The tests check every query's plan
    (`EXPLAIN QUERY PLAN`): no window sorts in a temporary B-tree, keys turn into index seeks, and
    the count of a whole list reads one index in order.
- **Sync state.** `folder_list_sync` (per account) and `message_sync` (per folder; `mailbox_sync`, per account, where a mailbox has one cursor, a pass of which deletes nothing) keep the delta
  cursor (opaque text, `next` while a round is in progress, `done` when it ended), the time the last
  round ended, and whether a **full pass** is open. A page is applied in one transaction with the
  cursor it ends at, so a crash between pages resumes at the next page. A full pass (the first
  sync, and every start-over after Graph says the delta link expired) stamps every row it sees
  with the pass number (`sync_mark`, from a global counter in `sync_passes`); when its last page
  arrives, the rows of that folder (or account) the pass did not see are deleted. So a start-over
  keeps our ids (and with them the interface's rows and, from M4, the changes waiting to go out),
  and nothing disappears in the middle of a pass. A stopped pass resumes after a restart: the pass
  stays open in the table. A row the user is changing is neither overwritten nor deleted by a pass: the
  server's side goes to its shadow (§5, "Changes on their way").
- **What the user changed** (migration 5, 2026-12-22; how it works is in §5): `message_shadows`, `message_changes`
  and `message_arrivals` for messages, `message_deletions`, `folder_changes`, `categories` (wanted beside
  known) and `sender_rules` for the rest; `action_steps` and `step_changes` are what each step did, for Undo,
  "Try again" and the failures; `read_marks`, `snoozes` (by Graph id, so a row that comes back is still
  snoozed), `snoozed_folders`, `recent_folders`. `messages` got the days of its flag and `message_categories`,
  which nothing had asked for before, so the migration opens a full pass in every folder that was synced.
  Migration 22 added how often a message in doubt was looked for in vain (`looks`: after ten times what the user did to it is given up and told;
  a server that fails to say gives no answer, and that never counts), where the server last had what it says it moved (`came_from`), and which
  was the newest row when one got its id (`named_after`): of two rows with the same facts, the older one can be the same mail when it got its id
  later (`ids.rs`).
  Migration 12 added what a deletion for good rests on (`bin`, `was_bin`, `seen_in`, `seen_bin`) and
  `folders.made_here`; deletions waiting from before it are called off, because nobody had noted it.
  Migration 29 (2026-12-25) added the place stamps and the ways; what could not be deleted before it is not tried again.
- **A page of the folder a message was moved out of** (`overlay::stays`). When it still names the message there, the page can be older than the move, or the server said that it
  moved it and did not. The server is asked at once, and until it answers the message is shown where the user put it; when it was not moved, it goes back then and the user is told. A
  yes to deleting it for good, given before that page, no longer counts for it.
- **Rules for new mail** (migration 28, 2026-12-24; §9.11): `rules` has what the user wants beside what the server said last, `rule_accounts` what is known of an account's rules as a whole,
  `rule_mail` the messages that wait for the rules here, `rule_marks` those that had their turn, `rule_steps` which steps the rules did.
- **A folder that is gone while others are in it** (`folders.leaving`). The server says that a folder is gone, in the list or as the answer to a change. Another device may have taken
  folders out of it before, which only a round of the list that begins afterwards is sure to say. So it stays with what is in it until that round has ended, which the engine
  asks for at once; what is still in it then goes with it. A folder with none in it goes at once.
- **A move that takes several steps** (migration 25, `actions/begun.rs`; IMAP without `MOVE`: a copy, a mark, a removal). What the adapter notes before it begins one is
  kept with the message (`message_shadows.begun`, `Store::begin_moves` and `begun_moves`), on the disk before the first step, and goes with the first certain word on that
  move. While it is there the message is asked about, also when the user has taken the move back. A message that was sent on from a folder where it
  was awaited (`message_arrivals.overtaken`) is no failure of the move that brought it there.
- **Labels** (migration 26, `actions/labels.rs`, `actions/relabel.rs`). At Gmail a message is in several places at once, and its categories are labels.
  `messages.places` and `message_shadows.places` keep the set (inbox, sent, drafts, junk, bin, snoozed); elsewhere they are NULL. The one folder that
  shows a message follows from it: bin, junk, drafts, inbox, snoozed, sent, and the archive for what is in none. What the user wants stays a folder,
  and `Places::of_move` says what a move into it puts on and takes off. That a message was sent, or is a draft, is no matter of where it lies: sent mail that is
  archived is shown in Sent, and what was received cannot be moved there. A page can say of a message only what was put on and taken off
  (`MailboxChange::Marked`), or what it has at least (`Listed`); where that is not enough, the server is asked. A label is one thing: when the list says it has another
  name, or is gone, that is so on every message and in what waits (at Outlook a category on a message is only a name). Of categories, what was
  put on and taken off is sent; only a server that takes the whole list is asked for the message first. The places from before the migration are not known,
  so such a mailbox is read once more, and what is here stays meanwhile.
- **A label's own list** (migration 35, `labels.rs`). `ListScope::Label` shows the messages with one category of an account, from all of its folders but the bin and junk mail,
  with paging, sorting, filters and conversations as in a folder. `labels` gives a category a number that stays when it gets another name, or is deleted and that is undone, so
  an open list stays open; triggers keep it, and whatever writes `categories` needs to know nothing of it. `labels.shown` is the setting "Labels in the folder list": it is
  this computer's, and a new label is shown. A category on a message has the account and the date of the message, so a label's newest are read along an index
  (`message_categories_by_label`) however many there are. Making `Travel/Norway` makes `Travel` too, where that is missing and categories are labels.
- **Gmail's labels with an app password** (`provider/src/imap/labelled.rs`, `relabel.rs`; `imap/src/gmail.rs`; Gmail's IMAP extension `X-GM-EXT-1`). Such an account is followed
  as one mailbox (`SyncScope::Mailbox`, `Tags::Labels`), as with the API, and not folder by folder:
  - **Every message is in exactly one of All Mail, Spam and the bin**, and is read only there; its id is its number in that folder. The other folders show it once more and are never
    opened for reading. One cursor holds the positions of the three (`gl1.…`).
  - **Its labels (`X-GM-LABELS`) say where it is**: the Inbox, Sent, Drafts and our "Snoozed" are places, the user's own are categories. A message whose labels Gmail didn't say is
    asked for again, never taken for one without any. The list of folders has only the six places and "Snoozed", and Gmail is asked how many of All Mail are in no other place; labels made or deleted here are folders made or deleted there.
    IMAP doesn't tell their colours: those are the user's, on this computer, and a new list doesn't take them away.
  - **A move is a change of labels.** Only into Spam and the bin, and out of them, is a message moved (`MOVE`), and gets another id. A label is put on before another is taken off.
    Nothing is ever expunged in All Mail, where what that does is a setting of the user's. Deleting for good goes through the bin. That is
    written down before the first step (`message_deletions.begun`, with `X-GM-MSGID`, which is the same in every folder), so whatever ends it in between, my-mail's own end too,
    it goes on in the bin. A page that says that the message left its folder doesn't end such a deletion, and it is reported as done only when the message is in none of the three.
  - **Google promises no change number for a label**, so beside `CONDSTORE` the labels of the newest 500 messages are compared once an hour, and after a start.
  - **It needs `MOVE`, `UIDPLUS` and the six folders.** The user can hide each of them from IMAP. Then nobody could say where a message is, and the account is followed folder by
    folder, as at any mail server. Every round of the folder list decides anew (`ImapMailbox::follow`), and the engine reads its scope from the mailbox after each piece of work.
  - **An account from before** turns over at its first round: the folders of labels go from the list, the mailbox is read once, and what waits under an id of such a folder
    is asked for and gets its id of now. The adapter says which folder became which label (`FolderChange::BecameLabel`), and in the same transaction a change that waited on a copy in
    such a folder is said in the new words, for the message in All Mail; it is unsure until the server was asked where that is. Rules of this computer name the label from then on. A
    deletion for good under such a folder's id isn't carried out: the user is told that the message was elsewhere, as nobody saw what else it is in.
  - **"Snoozed" is ours only when my-mail made it or mail sleeps in it** (`snoozed_folders`, `folders.made_here`); a label of the user's with that name is a label like any other. Names
    that begin with a backslash are Gmail's own and never a label of the user's.
  - **An import still makes folders** there, which are labels at Gmail; the labels of old mail beyond that one are named as a loss, as before.
- **From an app password to one's own Google client** (`own_client.rs`; "Set it up…", DESIGN §3.36). The mailbox stays the same, and everything has another name: at IMAP a mail is a row for each
  folder it is in, or, where its labels are followed there (below), one row under IMAP's id; at Gmail's API it is one row with places and labels. `Store::own_client_needs` says which folders and messages have to be named; the old way in is asked for them
  (`X-GM-MSGID` and `X-GM-THRID`, which the API writes in hexadecimal), and `Store::use_own_client` changes everything in one transaction, or nothing.

  | | |
  | --- | --- |
  | Rows of one mail | become one, with all places and labels, or stay the one they are; the one the lists show it by keeps its number, and a text or files that only another had go over to it |
  | Folders of the user's | become labels: a move into one that waits becomes "put the label on, take the Inbox off", in the steps too, so Undo goes on working |
  | A change that was under way | stays unsure: the new server is asked about the message before anything of it is sent |
  | Snoozes, deletions for good, drafts, answers | go on under the new ids |
  | Categories that were IMAP keywords | are put on as labels, as Gmail doesn't show keywords |
  | Rules that run here | name the folders of now; a move into a folder that is a label gives the label and moves to All Mail. A mail has its turn once: who had it is marked under the new id, who waits goes on waiting |
  | Lost | the place of a label's folder among the favourites, and that its row was collapsed |
  | `NotYet` | A mail that may have left, a folder, category or draft that is being made, a message that was being changed and isn't where it was, and "Mark all as read" of a label's folder not yet read to its end are for the old way in to finish. Nothing changes, and it is tried again. |

  The account manager does it (`accounts/manager/own_client.rs`), in this order:
  1. The five steps and the sign-in at Google. It has to be the same mailbox, or nothing is changed.
  2. While the account goes on working, IMAP is asked for the names (`ImapMailbox::at_gmail`) and the API for its labels. Which label is the Snoozed one is known by the folder's name.
  3. The account's work ends, and only what came in since is asked for.
  4. The new sign-in goes into the keyring, after a note in the database that it has to go again; then the transaction. It takes that note away and leaves one for the app password. So
     whoever is stopped anywhere has one way in that works, and the next start removes the other.

  With `NotYet` the account works on for 5 seconds and it is tried again, up to 6 times; then the user is told and can try again. "Cancel" counts until the transaction. An account that
  has servers of its own for calendars or contacts loses them with that, so the user is asked before the steps, by the names of the servers (`Leaving`). What is there is compared with that
  answer once more under the lock of the writes, right before the change: with a server that came since, nothing is changed and the user is asked again, with the sign-in kept. A change that
  hasn't reached those servers is a `NotYet` of the store, so none is lost, and the card names the server it hasn't reached; stars that only this computer kept go with the contacts,
  and the question says how many (`Leaving::stars`).

  Afterwards the lists are read from their start; they name what is here already, so no message is loaded again. The way back, to an app password, is not built.
- **Chosen folders** (`actions/chosen_folders.rs`, for saving mail to files). Whoever chooses the inbox means all that is in it, also what the lists show
  elsewhere, but nothing that is in the bin or in junk mail. Each message is there once, and the counts follow the same rule (`Store::count_in_folders`).
- **The top of a mailbox** is what the Inbox lies in: a folder at Microsoft, nothing at the others (`NewParent::Top`).
- **Snoozed mail at Gmail** (`provider/src/gmail/snoozed.rs`). Gmail's API has no label for its own snoozes, so the first snooze makes one of ours, called "Snoozed". Snoozing puts it on and takes
  INBOX off in one request, waking does the reverse. **It is ours by its id alone, which the store keeps with the folder** (`Client::learn_folders`): a label of that name without
  that note is the user's, stays a category and is left alone, and ours is then called "Snoozed (my-mail)", "Snoozed (my-mail 2)" and so on; in my-mail its folder is always "Snoozed". Another
  computer's my-mail, or a new installation, therefore makes its own. When the answer to its making is lost, the new label of that name is ours; only when my-mail is killed
  at that moment does an empty label stay behind. When somebody deletes the label at Gmail, nothing would bring its messages back any more: they are woken at once and put into the Inbox, there too
  (`labels::keep_messages`); those in the bin stay there. Only this label's end does that, never that of another folder or one that Gmail refused to make.
- **What the text says of a meeting** (`Store::mark_meeting`) stays with the message: Gmail's list does not know it, so a page that says nothing of it takes nothing away.
- **Counts.** A folder's counts are counted here (from `messages`) once its messages are synced
  (a round has ended and no full pass is open); before, the server's counts from the folder list
  are shown (`FolderCounts::from_server`), but never less than what is kept here, so that the header
  does not contradict the list. Both count what the list shows, through the same query. The collapsed account shows its Inbox's unread count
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
- **Bodies and the pictures inside them** as files next to it (`bodies/<2 hex>/<SHA-256>`, 0600), by
  content hash (`crates/store/src/bodies.rs`, `contents.rs`). Rows say which message uses which file:
  - what is read is checked against its hash; a damaged or missing file counts as not kept. That is why the
    files are not synced to the disk one by one: a power cut costs a download, never a wrong body;
  - a file is placed before its row is committed and removed after its row is gone, so a crash leaves
    at most a file without a row, which the clean-up (at the start and every 6 h) finds;
  - triggers note the files nobody uses any more, so whatever deletes a message, a folder or an account
    deletes its bodies too;
  - `messages.body_revision` counts the server's news that can mean another body (any of a draft; another
    subject, preview or attachment of the rest), and a body is current only with the revision it was asked for at;
  - kept for as long as the user chose (`keep_offline`, 3 months at first), for all accounts, and with no limit of size: a hidden one would
    make "Everything" untrue. Older mail that was read stays a week after it was used. `crates/store/src/space.rs` counts the room
    each account takes, frees it, and says what is to be fetched ahead (§9.11);
  - the files of a message (its attachments) are kept the same way once they were fetched ahead (migration 8).
- **The text of encrypted mail** (`crates/store/src/opened_texts.rs`; migration 51; DESIGN §3.41) is kept only while the user wants encrypted mail to be
  found by its text, for each message that is opened from then on, with the name of the key that opened it. The index and the lines that a search shows
  have these words from there alone: while it is off there is nothing to index. A text goes with its message's body, with its key and with its
  account. Switching it off deletes the texts and their entries in one step, then works the index through until no deleted word is left in its pages
  (FTS5 only marks them), and empties the database's log; until that is done the rule says `leaving`, and the next start goes on. When another program
  reads from the log all the while, that is an error and it stays `leaving`. While texts are kept, SQLite writes zeros over what it deletes
  (`secure_delete`), and the indexer empties the log each time it has tidied the index, so that the words of a removed key or account leave it too.
  A text that comes while its key is being removed is looked at once more after it was written (`Opens::has_key`), and goes.
- **Mail being written** (`crates/store/src/writing.rs`, `draft_files.rs`; migration 9): `drafts`, `draft_files`, `outbox`,
  `signatures` and `signature_choices`. This is the first copy of the user's own words and not a cache, so every
  one of these writes is flushed to the disk (`synchronous=FULL`) before it counts. Each of them also writes zeros over what it
  replaces (`secure_delete`): a mail can be encrypted later, and then no earlier version of it may be left here. All other writes clean
  only the pages they write anyway (`FAST`). The core
  writes the fields as JSON, the text as the HTML that is sent, and the outbox's state as a word; the store
  does not interpret them. `revision` and `saved_revision` say whether the server has the newest text. The copies of attached files
  are in `drafts/` (0700, files 0600), flushed before their row is written and removed after it is gone;
  what no row has is removed at the start. A draft the server has as it is goes a week after its last change.
  Signatures belong to the user, with their pictures inside; which one an account starts with belongs to the account.
  `withheld/` (0700, `withheld.rs`) has one empty file whose name lists the messages that must not be sent although the outbox still says so
  (`none`, or `12.attachment`: the draft and the reason; `12.without_files` and `12.f34`: none of its files, or not that one, is to go). It is made before the first message is sent and renamed when something changes.
- **Keys** (`crates/store/src/keys/`, `KeyStore`): the user's own keys and what is known of others', in `keys/` (0700) beside the
  mail's database. `keys.db` is a database of its own with a thread of its own, flushed before a change counts; `keys.copy.db` has the
  same own keys, withdrawals and choices once more. The two are joined record by record at every start, so an older file, or one of
  another computer, takes nothing away: only the user's own removal does, and what was removed is wiped from both. A damaged file is made
  anew from what can be read and is kept (`keys.damaged-1.db`) until the user lets it go. Private keys are sealed under their
  passphrase; that is in the credential store or asked for, never here.
  A file that can't be read in full is never deleted, only put aside. Removing my-mail with everything takes this folder only if the user was
  told of the keys, or if it is certain that there are none (`has_own_keys`).
  A backup (`crates/core/src/keys/backup.rs`) is written beside its place, read again and opened, and only then renamed, so an older one
  goes only for a good one. Where nothing may be made beside it, it is written directly into an empty file, never over an older backup.
  What a killed my-mail left there (`.my-mail-key-….part`) goes at the next backup into that folder, unless it is locked.
  Where files can't be locked (a folder of the document portal), it stays: it is under the passphrase, and another my-mail could be
  writing it.
- **Others' keys that come by themselves** (with a mail, unasked) are used without a word only when they are the first of their address.
  Whoever can write in somebody's name could otherwise put his own key in the place of the right one, and a mail would be encrypted for
  him: so where another key was there before, the user is asked first (`crates/core/src/keys/choose.rs`). A key the user looked for,
  brought from a file or compared is not asked about. A few are kept for each address and a certain number of all
  (`crates/store/src/keys/limits.rs`). A new one pushes out the one that wasn't seen for longest, never the first of an address and none of
  somebody who is always written to encrypted; those that weren't seen for a year go. Our own key goes along (`Autocrypt`) only where the account's choice says so.
- **Whether a certificate was withdrawn** is asked at the address the certificate names, which is plain HTTP nearly everywhere: the answer
  is signed, so it is the one exception to "no plain HTTP". The address comes from a stranger, so this computer and its link-local
  neighbours are never asked, also not by a redirect; servers of the company's network are, as companies keep their lists there.
  **What comes is no answer until it was checked** (`Judge::sift`): anybody on the way can give another file, or an old one that was right once. A
  list or an answer is taken only if it is by whoever may say it of that certificate and isn't older than the one that is here; otherwise the
  look-up failed, and it is said so. The files are in memory until my-mail ends. **That a certificate was taken back for good is written down**, of
  those above it too (`KeyStore::withdraw_key`, `KeySource::Authority`), and counts from then on for what is read and for whom one writes to; no list that comes
  later takes it away. One that is only held back (`certificateHold`) is not written down, as its issuer can allow it again, and one that was only
  retired still counts for what it signed before. Only where its issuer says that somebody else
  may have **the key** (`keyCompromise`, of an authority also `cACompromise`) is every other certificate with that key lost too. For any other
  reason, or none, the very certificate counts alone (`WhyWithdrawn::Other`): one that was renewed with the same key is as good as before. A list
  that has only what is new since another one (a delta list) says nothing, as who isn't in it may be in that one.
- **Whom the user trusts to vouch** (his own companies) counts for the mail that is read as for the mail that is written. An open message is judged
  again when that changes, or when something was looked up (`Opens::say_again`), without opening it once more.
- **An answer to a signed or encrypted message takes its people and its subject from inside** (`People`, `SubjectInside`, RFC 9788; the subject by the rule of §9.8,
  so not that of a signature nobody can vouch for): `Reply-To`, To and Cc as the
  sender protected them, also where he names nobody. A server can write itself into those outside, and an answer would take the decrypted text there.
  If the message names another sender inside, or its own bytes name another than the server shows, the answer goes to the one who is shown, alone,
  and nothing of an encrypted text is quoted, signed or not: whoever sent it on would get it back readable. A signed message of which only the text is
  here is fetched as it came before it is answered; where that fails, or nothing can look into it, the answer goes to its sender alone, also for a message
  in a file. Gmail's and IMAP's lists say that a message is signed, Microsoft's never does: there its files are asked for before it is answered, and
  they say it. Where nothing inside says who has to do with it, or only a part is signed (a mailing list put its own words around), what stands outside
  counts, as for any mail.
- **The agenda** (`crates/store/src/agenda.rs`): one whole reading for each account with its span and time, replaced in one
  transaction, and how the series in it repeat (§9.9).
- **Search:** a local **SQLite FTS5** index, in the same database, over subject, people, body text
  and attachment names; for mail not cached locally the server's `$search` (KQL) fills in. One
  search box, both sources. FTS5 keeps one store and one transaction per change (§6.1).
- **One way to compare addresses** (`address_key` in `crates/mail-model`), for the store, notifications, the agenda, meetings, who a
  message is from and which account is here already: small letters, and the domain as it is sent (`münchen.example` is
  `xn--mnchen-3ya.example`). A letter that only looks like another (the Kelvin sign, the theta of formulas, wide or circled letters) and a
  character nobody sees make another address. A key is its own key, as what is kept by it is looked for by it. The servers' own forms go
  through it too: Microsoft's rules for Focused and Other, guests, free times, contacts, Google's and Outlook files' people. It is never shown or sent: what is shown is what was written. In queries it is the SQL function `address_key()`, never in
  the schema. **Rows of before 2026-12-25 need no migration:** their `address_key` has only its ASCII letters made small, which is the same for every
  ASCII address; for the others, small tables are compared through the function, and where an index is used the address is looked for in
  each way it can have been written (`address_spellings`: each letter beyond ASCII small or capital, for up to five of them; all or none
  for more). `picture_senders` keeps the address as written, as its list shows it.
- A per-account "keep mail offline for N months" setting bounds disk use.

### 6.1 Search

`crates/search` (`my-mail-search`, 2026-12-22) owns the language of the search box, the local index and
the server's query. It has no network, no thread and no state: the store calls it on its own thread and
inside its own transactions; `crates/store/src/search/` is that side (below), and `crates/core/src/search/` what the
interface talks to (§9.10).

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
| `prefix='1 2 3'` (migration 34, 2026-12-24; `'1 2'` before) | Without it the first letters typed are the slowest searches. Three letters begin nearly as many words as two do, and had to be gathered from all of them. |
| Not `trigram` | It would find the middle of a word, for several times the size, and nothing under three characters. Attachment names, where people remember the middle, are indexed with their parts set apart too (`Invoice2026_finalVersion.pdf`: `2026`, `version`). |
| Positions are kept (`detail=full`) | Phrases need them, and every search in Chinese or Japanese is a phrase. Without them the index would be half as large. |
| Newest first; `search_best` ranks by `bm25` with the subject and the sender weighing most | Mail is looked for by when. Ranking has to read every match. |
| "Best match first" is weighed side by side from many matches on (`spans`, `weigh`, `best_of`) | Reading every match can't be saved, but it can be divided: each connection weighs a span of the index, and the best of all are the same ones in the same order (a property test compares them with SQLite's own `ORDER BY … LIMIT`). |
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

**In the store** (migrations 10 and 11, 2026-12-22).

| Decision | Why |
| --- | --- |
| Triggers note a message in `search_queue`, in the transaction of the change; `Store::index_waiting` indexes the queue in pieces, and before each piece of mail the events that changed (`events.to_index`) | A sync does not wait for the index, a crash forgets nothing, and mail from before the index gets in the same way (the migration queues all of it). |
| What leaves (a deletion, a removed account) is out of the index in the same transaction; moves and flags are conditions on `messages` | A search never finds what is gone, and most changes cost the index nothing. |
| While a text is not here the preview is indexed in its place | It is what the list shows of the message: not finding a word that stands there looks broken. |
| `news` counts what happened to a queued message, and a piece takes out only what it read | What changes while it is being indexed is indexed again. |
| `search_prints` keeps a hash of what was indexed | The sync writes recipients and categories again with every change. Without it, reading a message would index it again. |
| A piece: at most 200 messages or 64 KB of text, the newest first; files are read and HTML made plain on the blocking pool | The store's thread serves lists in between. |
| A text that is no longer kept leaves the index | "Keep 3 months" says what is on this computer, the index included. |
| Searches run on a second connection, only for reading, with a thread of its own (`reader.rs`) | The slowest take hundreds of milliseconds; in WAL mode the lists and the sync do not wait for them. A search whose future is dropped is interrupted. |
| What the calendar shows is read on a third, with its own thread (`Store::views`) | A view waits neither for a slow search nor for a page of a calendar that is written or an account that is removed. |
| Work that can be divided gets more connections and threads for as long as it takes (`Beside`), all reading one state of the database | How much a word counts depends on all documents, so parts that saw different ones could not be compared. If somebody writes in the moment they begin, they begin again; if that keeps happening, one connection does it alone. |
| Filters (`is:unread`, `is:flagged`, `in:`, `has:attachment`) are sets of ids read from an index of `messages` (`d.message_id IN (SELECT id …)`), not a look at the row of each match | See "The ten seconds" below. `account:`, `larger:` and `smaller:` still look each match up: no small index has them. |
| `Store::written` changes after every write | The index and open results follow the mail without every writer telling them. |
| At most 10 000 results (`MAX_FOUND`) | Nobody reads further, and "more than 10,000" says as much. |

Measured once on the owner's Fedora machine on 2026-12-22, **far from quiet** (load 110 on 24 threads, ten builds beside it; a quiet run is still to be
made), `cargo bench -p my-mail-store --bench search`: 100 000 made-up messages with HTML texts, medians in milliseconds, each with
all ids (up to 10 000) and the first 20 rows with their snippets.

| Typed | ms |
| --- | --- |
| one letter, two letters | 10 to 28, 12 to 16 |
| three letters | 46, 113, 129 |
| four letters | 16 to 38 |
| two common words | 34 |
| a word and `is:unread` | 59 (one run took 10 s: see below) |
| a sender; people for a word | 3; 2 to 6 |
| best match, a very common word and another | 448, 73 (ids only) |

The target, first results within 50 ms on a quiet machine, holds here for all but three letters of common words and a
word with `is:unread`. Both are mended since 2026-12-24 (migration 34).

**The index of migration 34.** The prefix index of an FTS5 table that keeps no text can't be changed or built anew. So the migration empties the index and queues
every message again; what waited already goes on waiting. Opening the database takes no longer for it: the index fills while my-mail runs, the newest mail first, and
meanwhile a search finds what is in it so far, as after the first sync.

Measured on 2026-12-24 with 200 000 made-up messages, medians in milliseconds, both at a load of about 50 on 24 threads, so far from quiet:

| Typed | before | since 33 |
| --- | --- | --- |
| one letter, two letters | 4 to 5 | 4 to 5 |
| three letters | 48, 79, 299 | 4, 5, 5 |
| four letters | 20 to 24 | 12 to 30 |
| best match, a very common word; a less common one | 478; 62 | 218; 39 |
| a piece of the index | 42 | 53 |

The aim, the first results of 200 000 messages within 100 ms, is met for everything but the best match of a very common word. Its weighing
runs on several threads side by side; what that gives on a quiet machine is not measured yet.

**The ten seconds** (found and mended the same day). The run above looked up every match in `messages` by its key. A row there is about a
kilobyte and the matches are scattered, so a common word with a rare condition, which never fills the 10 000, reads the whole table.
In memory that is 0.1 s; from the disk it is seconds. It waited for no lock: searches have a connection of their own in WAL mode, and nothing
wrote while the words were typed. Tried with SQLite 3.54 on a copy of the schema with 100 000 made-up messages, the most common word and
`is:unread`, on the same loaded machine, three times each:

| | The file not in memory | in memory |
| --- | --- | --- |
| each match looked up | 6.7 to 8.8 s, 330 to 390 MB read | 0.11 to 0.25 s (3.9 s at first) |
| the unread as a set | 1.3 to 2.2 s, 67 to 72 MB read | 0.14 to 0.16 s |

A rare word with a filter that is true of most mail pays for the set: 47 ms instead of 5 to 7 with everything in one folder. That is taken for
never reading the table.

Measured again in the night to 2026-12-23 (load 35 to 45, still not quiet). The benchmark with the sets: a word and `is:unread` takes 12 to 15 ms with
the first screen, the slowest of two times 15 runs 187 ms. Both queries on the database that the benchmark writes (463 MB), five times each,
medians:

| | not in memory, before | after | in memory, before | after |
| --- | --- | --- | --- | --- |
| the most common word (9845 found) | 11.1 s | 0.77 s | 199 ms | 71 ms |
| a word in a few of a hundred (992 found) | 1.67 s | 0.56 s | 25 ms | 12 ms |

While the index is filled the list waits for a piece. Of 10 000 messages, at a load of 110 to 130, 95 of 100 windows came within:

| A piece | 95 of 100 | slowest | messages a second |
| --- | --- | --- | --- |
| 256 KB, on the disk | 227 | 965 | 530 |
| **64 KB**, on the disk | 100 | 1103 | 110 |
| 32 KB, on the disk | 104 | 1318 | 160 |
| 64 KB, in memory (`tmpfs`) | 34 | 90 | 750 |

The pauses of a second are the disk's, when SQLite moves the log into the database (a checkpoint waits for `fsync`) while other
builds write: in memory there are none. Any write of the store can meet one, as lists are read on the thread that writes.

**The server's query** (`Kql`) is written from Microsoft's documentation and has not been run against a
mailbox yet; nor has the request it goes into (`GraphClient::search_messages`: `$search` on `/me/messages` or one
folder's, no `$orderby` or `$filter`, which Graph refuses beside it, 100 a page, immutable ids). `AND`, `OR` and `NOT` are always written, because a space means
*and* in SharePoint's KQL and *or* in Exchange's. Only the properties Graph lists for messages are used.
What cannot be said is reported with its reason (`Unexpressed`): the folder and the account are chosen by
asking the right mailbox and folder (`AskThere`); read, flagged and category are checked on the messages
that come back (`admits`), and dates too, which are asked for a day wider because the documentation does not say in
which zone a mailbox's day begins (`FilterResults`); addresses and words with punctuation match whole
words only (`WholeWords`). A search returns at most 1000 messages, by the time they were sent.

### 6.2 Bringing mail in

Old mail comes in from files (`crates/import` reads them) into a mail account. The decisions are in `crates/core/src/import`, without a file, a
server or a clock: `step.rs` (what a message does after each answer), `wait.rs` (when an import waits, for what, how long), `choice.rs` (what comes
in, and the folders' names at the server). How far it is, is in the store (`crates/store/src/imports`; `exports.rs` for mail that is saved as files).

- **Never sent twice, never lost untold.** A message is `asked` on the disk before a byte of it goes out. An answer that never comes, a crash or a
  power cut leaves it so, and it is looked for at the server: at once after a restart, then after 10 seconds, 1 minute and 5 minutes, and once more at the
  end. **It is not sent again when it isn't seen**: a server can still be taking it in long after my-mail was paused or closed, and then it would be in
  twice. What the server never shows ends as not certain; only what went with its folder goes again. A message that was written down and had not left
  yet when my-mail was cut off is among those: nobody can tell the two apart. After twenty in a row the import waits (`Refusing`). A server
  can take one message in twice by itself: more than one of a message whose answer never came is told. **None of them is taken out**: no server says which one my-mail put there, and the user can have marked, moved or answered either.
  A refusal, or a full mailbox, leaves no doubt (`doubt` and `holds` beside `tries`). Every message ends as in, there before, failed with its reason,
  or **not certain**: the server has one with its number and other bytes (`Unsure`), it didn't answer and
  doesn't show it (`NotShown`), or nobody could look (`NotLooked`). That one is never sent again, never taken out, and
  counted apart. **One with the same bytes for the same folder is not sent either** once the first ended that way (`AskedImport::Unsure`), as it could
  then be there twice: it has the outcome of the first, for the same reason, and both are in when the first is found.
- **"Missing" is said after a last look.** Right before the result is written, whatever may have arrived all the same is looked for again. When a
  stopped import can't have that look, it says "not certain" and not "it isn't there".
- **"Stop here" always comes to an end.** A server that is busy or away is waited for, as the number that is told would be wrong without it. What only the
  user could give is not (a sign-in, a permission, an organisation that forbids it): nobody asks whoever stopped an import. It ends then, and every
  message whose answer never came is told as not certain (`NotLooked`). An event or contact a server was asked for is told so as well, and its change stays with the account
  as any that waits (`leave_import_things`): the user may have changed what it makes by now.
- **Two imports into one folder** don't take each other's messages for their own: ids another import holds are left out of every search, and a message
  another one brought in meanwhile is asked for at the server and then not sent.
- **Taking an import out again** takes only what the server's own answer to this import named (`APPENDUID`, or the id Gmail's API gives), by that id, and
  by IMAP only while the folder is numbered as it was then (`UIDVALIDITY`) and the bytes are the same. What was found by looking is there, and is
  never ours: the user can have the very same message. It stays, and is counted beforehand (`named`, `unnamed`); what the
  user moved is counted apart from it. **Gmail's answer alone names nothing**: Google does not say what it does with a message that is there already, and
  were there one for both, the id would be the user's own. So an id counts only when Gmail also says that the message is new: by the API, the history
  after the moment before has it under `messagesAdded`; by IMAP, its `X-GM-MSGID` is in All Mail under a number not given out before, and the bin and
  spam are as they were. What can't be asked (a folder hidden from IMAP, a history that is silent) is no. **What the user did something with since is
  theirs** and stays (`changed`): a flag, an answer, a forward, a category it was not given, the inbox. An answer is `\Answered`; Gmail has no such mark,
  so there it is a mail in Sent of the same conversation since the day before the import. This is looked at again right before a message goes. A server without `UIDPLUS` names
  nothing, so nothing can be taken out there; the page knows it before the import begins (`can_take_out`). A folder that was only found stays too.
- **The store lets a message begin**, not its caller: only while the import runs, its account stays, its folder is ready, and none with the same bytes is
  on its way there. "There before" needs the number and the date to agree: a number alone is a stranger's word.
- **A refusal is about the message or about everything.** What is about the account holds the import and costs the message nothing. Twenty refusals in a
  row are taken for the server's fault: those messages wait again, and so does the import.
- **Removing the account suspends it** and changes nothing it keeps, so Undo has nothing to put back, also when my-mail ended in between. When the
  removal is final, the import is dropped at once and its rows are deleted in short steps.
- **The dialog** (`hub.rs`) looks through the files in a task of its own (`look.rs`) and puts what it finds into the store in portions, as an import
  that is `new`: it ends with the dialog, or at the next start. "Bring in" writes the choice, the record of the files and what the source lacks in one
  transaction; from then on the import lasts. The core gives the interface numbers, kinds and names (`view.rs`), never sentences, but for the kinds of
  what is missing (`losses.rs`): the saved list needs their words, so they are written there once.
- **What an account takes** is asked through `Takers`, what opens files through `look::Files`.
- **The password of a file** is in memory alone. After a restart the import waits until it is given again.
- **One import runs at a time**, the oldest first, in one task (`run.rs`); one that waits for the user holds nobody up. The task can be cut off
  between any two steps at the server: what it was about to do is in the store first, so the next run finds the folder it had made and looks for the
  message whose answer it never got. A test ends my-mail at each of these steps, before the server acted and after it.
- **What comes in is looked at again** (`check.rs`): each message once, by its id or by its number and bytes, and each folder is counted. What
  is gone, changed or can't be found for certain goes into the list of what is missing; nothing is sent twice for it. "Not found" is never "there",
  also when the user removed the folder: then all that was in it is told as missing.
- **The same files**: before an import goes on in another run, the size, the time of the last change, the first and the last megabyte and 16 places between them have
  to be as they were. A copy the user chose again may have another time.
- The provider's side is behind `Way` (`way.rs`), over `Putting` of `crates/provider`. **Microsoft** takes old mail at its mail server alone, which needs
  a permission of its own (`Permission::OldMail`). "Bring in" asks for it in the browser: the import sends the account manager
  `Input::AllowImport` and hears how the sign-in ended; for the contacts of a Microsoft account (`Permission::Contacts`) it is the same. When the user goes back, the question ends too. A permission that is taken back while an import
  runs makes that import wait for it, and it goes on by itself once it is given again; the mail and the other permissions stay as they are.
- Messages are read into files of their own before they are sent (`prepare.rs`): in `imports` beside the database, twice as many as are sent at once and 512 MB, for the user alone.
- **An event or a contact is taken out by what was kept of it when it came in** (`import_made`): the deletion carries that, and right before it the provider
  holds the server's version against it. Where that is lost it stays and is counted (`unnamed`), never compared with what is stored now, which can be the
  user's own change. The same for one whose answer was lost and that had to be asked for again (`import_calls.is_again`): the server's second answer says
  what is there now, not what was written.
- What came in can be taken out again for 30 days; the results of the last 100 imports stay.

**Events and contacts** (`things.rs` in the core, `imports/things.rs` in the store) come with the mail or alone, into a calendar and a group of contacts made
for them.

- **Each is a waiting change like the user's own**, sent by the engine of calendars or contacts, eight at a time. The change and how far the thing is are
  written in one transaction, and so is what became of it, so a cut anywhere brings nothing twice: the engines already ask again without doubling. Such
  changes are marked (`WaitingItem::is_import`): they stand in no list of waiting changes, and one that stops asks the user nothing, it is told
  in the result.
- **Nobody is invited.** Every call says `Telling::Nobody`. Where a server would write to the guests all the same (`can_be_quiet`), meetings come in without them and
  their names stand in the description; the page says so before it begins.
- **A series comes in by steps**: itself, then each time that was called off or is different, where the server wants those one by one. The time of the
  import, not of the run, goes into what is read, so every run makes the same steps of a file.
- **What an account takes** is behind `Homes` (`homes.rs`). An account without calendars, or without contacts, gets the rest, and what it has no place for is told as
  not brought in. Events, contacts and mail don't hold each other up: what has to wait is tried again at the end, and then the import waits. Without mail no
  permission for old mail is asked for.
- **Nothing hangs.** When nothing at all happens for a minute, the account is asked whether it is there and its calendars are read again; after four of those the import waits with
  a reason. After eight in a row that the server did not make, the calendar is looked for: when it is gone, somebody deleted it, and the rest does not come
  in; otherwise the import waits for the user.
- **Taking them out** deletes each only in the version the server gave when it came in: what somebody changed since stays and is counted. The calendar goes when the server
  says that nothing is in it, the group when nobody is; both stay otherwise. They also stay when the user has anything on its way there or out of
  it, whatever became of it so far (it can still be undone, waits, moves, was refused, asks something), or when an event got there since the server was
  asked: the store looks at that in the transaction that stores the deletion (`is_in_use`, and for a group its members), and refuses whatever comes later. Why it stayed is
  kept (`import_targets.is_in_use`, migration 52) and said in the import's row; one that somebody deleted meanwhile counts as gone. The user can delete the calendar themselves, and is asked then.

### 6.3 Files of other programs

#### Outlook files

`crates/pst` reads Outlook's data files (`.pst`) after Microsoft's open descriptions. It runs in the helper `my-mail-pst` (`crates/pst-helper`), a program
without rights that is handed the one open file and can only read it, compute and answer; my-mail checks every answer. Nothing is ever written into the file.
How much may come out in all is counted on both sides, and my-mail ends the program that goes beyond it. An appointment or a contact, which goes into my-mail's
memory, has at most 64 MB on both sides (`MAX_ITEM_BYTES`).

- A message comes out as it travelled where Outlook kept that, otherwise it is made again; what is lost is named.
- **An appointment comes out as iCalendar, a contact or a list of contacts as vCard** (`Pst::write_item`), so they go on as any other calendar or address
  file, read by `crates/ical` as a stranger's. Tasks, notes and journals are only counted: my-mail has no place for them.
- **Time zones.** A series goes by the clock of the zone it was made in, so that ten o'clock stays ten o'clock when summer begins. The zone gets its IANA name when it is one
  that is known by its name, unless the file gives other rules for it; then those rules are written with it. The helper cannot
  read the system's zones, so it only writes names and rules, and never converts by them. A single appointment is in UTC, with its zone beside it.
- **A series** is one packed value with its rule, the days left out and those that are different; a different day has its text and files in a hidden message
  inside. What iCalendar cannot say (repetitions by the Hijri calendar or the moon) comes in as its first time alone, and that is told.
- **Names stay the same**: a meeting keeps the one everybody in it has; whatever has none gets one made of its place in the file, so reading
  the file again gives the same.

#### Calendars and contacts in files

`crates/import/src/items` reads `.ics` and `.vcf`, alone or in a folder such as an unpacked Google Takeout: `find` gives a shelf for each calendar and each file of
contacts, a shelf gives its items one by one. A file is gone through once in pieces and only the places of its items are kept, so its size does not matter.

- **A file is a stranger's, and may be made to use up the computer.** All files of a source together have at most four million events and contacts, and what
  is beyond is counted. An event and what stands around it are put together only up to the 64 MB that `crates/ical` reads, each time zone once. Only the
  file that is being read is open, and it is opened again only if its size and time are the same. One that goes or changes during the first look is left out and
  counted as unreadable; later, when the numbers of the items count on it, the import waits for the user.
- **What is made of one event has limits too** (`provider/src/calendar/bringing.rs`): the description names 300 people and 100 links and ends with at most
  64 KB of them, a hundred missing files are named, the rest are counted. Nothing is gone through once for each part of something else, so an event with a
  million guests takes seconds; one whose changed times and lines multiply to hours is named as too large (`items/gate.rs`).
- **Packed files are not unpacked** (`archive.rs`): a `.zip` or `.tgz` is recognised and refused with the words to unpack it first. Links inside a folder are
  never followed.

- **One gate for every event**, also those out of a `.pst` (`Item::event`). A meeting is the user's own only when its organiser has one of the user's
  addresses; whoever can't be proven to be the user is somebody else, so that no guest ever hears of a change made here. No reminder is left that sends mail
  or was due before now, and the server is told that it has nobody to tell.
- A contact that is in several files comes in once, from the smaller one: Google writes a file for each group and one with everybody.
- What doesn't come out whole is named with the item (`ItemLoss`, whose sentences are in `items/words.rs`), what is left out with the shelf (tasks, journals, anything else).

**Saving them** (`items/save.rs`, `crates/ical/src/gather.rs`): one `.ics` for each calendar, one `.vcf` for contacts.

- Events and contacts are written as they are handed over, so what an `.ics` or `.vcf` of a server says and my-mail has no place for is not lost.
  Microsoft's and Google's events are no iCalendar and are made into it first (`Calendars::read_whole`).
- Every zone is described once, before the events. Two events can mean different zones by one name: the second zone gets another name, and
  so does one that isn't described, as nobody knows which it is.
- A file ends in `.part` until it is on the disk, was read again and counted. Its name is taken with an empty file that the finished one replaces, so none of
  the user's files is ever written over, on any system and disk. One that is cut off is begun again.

## 7. Showing mail safely

- Plain text is shown as text.
- HTML is **sanitised in Rust** (`crates/sanitize`, with our allow-lists) before the interface sees
  it; how, and what is decided there, is in §7.1.
- It is rendered by **Qt WebEngine** in a dedicated profile: JavaScript off, plugins off, no local
  file access, a strict Content-Security-Policy, and no way to the network at all: the pictures the
  user allowed for this message or sender are fetched by my-mail (§7.2).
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
  `QT_QPA_PLATFORMTHEME=generic` for Qt (§9), and `QV4_GC_TIMELIMIT=0` for QML's garbage collector: step by step, as is Qt's default since
  6.8, Qt 6.12.1 now and then took the functions and properties from objects that were still there (seen with many tests side by side,
  2026-12-26). It records the user's own values first (`LaunchEnvironment`). Links and files are opened through the freedesktop OpenURI portal over
  D-Bus, so no process inherits anything; a command the application ever has to spawn calls
  `LaunchEnvironment::restore_for` on it, so a browser or viewer it opens does not run with
  Qt's generic theme. Nothing is spawned today.
- **Nobody has Qt load a library.** Qt takes `-platformpluginpath`, `-qmljsdebugger` and others from every program's command line, and folders of
  plugins and QML modules from the environment. A web page can open a `mailto:` link, and whoever writes a desktop file or a shortcut chooses the words
  behind the program. So Qt is told the program's name and nothing else (`engine_policy::new_application`; our own arguments are read before that,
  `cli.rs`), and `main` takes the variables that name folders of libraries out of the environment (`LIBRARY_VARIABLES`) and gives them back to what it
  starts. **What this can't stop:** somebody who can already run programs as the user, through the loader's own variables. On macOS the hardened
  runtime would refuse those, which needs a paid certificate.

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
`https:` (which my-mail fetches itself, §7.2), and treat every navigation as a request to open the link in the browser. The page's policy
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
| Rules for `prefers-color-scheme` are removed | A message with colours of its own is always laid out as for a light theme; the dark theme darkens what is drawn (`forceDarkMode`), not the page (DESIGN §3.1). |
| Allowed pictures load over HTTPS only; `http:` addresses are asked for over HTTPS | Everyone on the way could see what is read and change it. Browsers do the same with pictures in secure pages. A server without HTTPS shows nothing. |
| Pictures on the user's own machine or network (`localhost`, private addresses, `.local`…) never load | A message must not send requests to the user's router. Behind a proxy of the system the proxy finds the address of a name, so there only the address as it is written can be checked; what is left is that the proxy tries to reach it, over HTTPS and with a certificate for that name. The same goes for the servers a domain names. |
| Tracking pixels (at most 1 × 1, or hidden) are counted as remote content and never load, even when pictures are allowed. Size and visibility are read from attributes, `style`, rules for one name, class or id, and hidden elements around the picture; backgrounds of 1 × 1 boxes count too | They show nothing; their only use is to report the reader. Not recognised: pixels sized by longer selectors or `@media`, pixels stretched to a visible size, and hidden pictures in a message that has a rule to show something (`display: block`), since they can be its variant for narrow windows. |
| No picture and no `display` in `:hover`, `:visited`, `:active` and `:focus` rules, no rules for print (`screen` becomes `all`), no `<details>` | They would load a picture when the reader does something, and tell the sender. A message is printed as it is shown. Remaining: a rule for another width can show a picture when the window is resized or the paper is narrower; messages that adapt to their width need these. |
| No rules that ask for the height or orientation of the window | The view is as high as the message, so such a rule could change what it asks about, back and forth. |
| `srcset` and `<picture>` are reduced to one address | Fewer requests; the same picture. |
| `cid:` becomes `my-mail-cid:` | A scheme that only our handler answers; `cid:` is left to nobody. |
| `data:` only for PNG, JPEG, GIF and WebP whose bytes are of that format, up to 2 MiB and with the pixels every picture may have (next row) | An SVG is a document. Larger pictures belong in an attached part. |
| A picture has at most 64 million pixels (`Picture::read`), one that moves a third of them, and all pictures of a message together 128 million (`PictureRoom`): first those inside the HTML, then its parts, then remote ones. What has no room is left out; a part is then listed as a file. The messages of a conversation share twice that among the views there are at one time (§9.5) | A few kilobytes can claim gigabytes: one `data:` PNG of 120 KB took 2.5 GB in the page's process. Measured in Qt WebEngine: four pictures of 62 million pixels took 1.2 GB, and an animated one about twice a still one of its size. Ten photographs of 12 million pixels fit. |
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
them). What is left is counted: the tree builder has 40 million steps for all rounds together (`Limits::max_work`; only our own stored drafts have no limit); a thread
of 1500 replies takes about a twentieth of them in each of its two or three rounds. A message that needs more is shown as text, which is
taken from its tokens without building a tree. ammonia puts text together in quadratic time when it
comes in many pieces (a message full of `&` or of short lines), so it is shown the text in one piece.
Ordinary mail takes milliseconds and the slowest messages made to be slow one to two seconds, with
about 110 MB at most: one more reason for `spawn_blocking`. `cargo bench -p my-mail-sanitize` has the
numbers.

**Plain-text bodies** do not come here: they are shown as text by the interface, without the web view. Except those that are too much for
that (or that hold characters that draw, which belong on paper; `plain::is_light`: over 500 KB, 10,000 lines, 500 quotes, or a line over 20 KB). Qt lays text out on the interface's thread, and a word of
a megabyte takes it 15 seconds, for everybody, with a screen reader or without (measured 2026-12-23). They become a page with the same lines, quotes and
links, sanitised like any other, which the engine lays out in its own process.

### 7.2 The message view

`MailBodyView` (`app/qml/Controls/`) shows one sanitised page in Qt WebEngine. What it shows and may ask
for is decided in Rust, in plain modules with tests of their own; C++ (`app/shims/mail_view.cpp`) only
carries the engine's questions there and the answers back.

| Part | What it does |
| --- | --- |
| `bridge/mail_page.rs` | The messages that can be shown (`publish` gives a name for QML, and dropping it takes the page away), their loads, `judge` (may this request go on?) and `answer` (what with?). |
| `bridge/mail_body.rs`, `mail_view.rs` | The state of one view (`MailBody` in QML): empty, loading, shown or failed, the reason in words, which address the engine may go to, which links are reported. |
| `bridge/mail_engine.rs`, `shims/mail_view.*`, `shims/mail_sandbox*` | The profile, the interceptor, the scheme handler, the settings; the sandbox check, one file for each system. |
| `crates/pictures` | Fetches remote pictures: HTTPS only, public addresses only (checked after the name is resolved and at each redirect), no cookies, no referrer, a neutral `User-Agent`, 20 MiB, 30 s, 8 at once; the bytes must be a PNG, JPEG, GIF, WebP or BMP of at most 64 megapixels. |

**One load, one address.** Each time a page is shown it gets an address of its own
(`my-mail-message://l7/`) that is answered once. The engine names the page that asks with every request,
so an inline part (`my-mail-cid:`) is only ever looked up in the message on that page, and a page that has been
left gets nothing. Nothing is cached, so the same Content-ID in the next message is asked for again.

| Decision | Why |
| --- | --- |
| Our own scheme, not `loadHtml` | `loadHtml` turns the page into a `data:` address, which ends at 2 MB (mail reaches 8 MiB) and has no origin to tell loads apart by. A scheme also carries response headers: the CSP again, with `sandbox` (no scripts, no forms, no `<meta refresh>`), `no-referrer`, `nosniff`, no DNS prefetch. |
| **The engine has no network.** It runs with `--host-resolver-rules="MAP * ~NOTFOUND"`; an allowed picture's request is redirected to an address of ours and answered with bytes that `crates/pictures` fetched | An interceptor is not enough: `<link rel="preconnect">` opens a connection without asking it (measured), for a host name and for an IP address. It also keeps cookies, `User-Agent`, TLS and the check for private addresses in our hands, and every picture is checked before Chromium decodes it. |
| Everything is refused in two places at least: by the sanitiser, and by the engine's settings, the page's policy, the interceptor and the navigation handler | Neither depends on the other. The tests show the hostile corpus unsanitised too. |
| `main` sets the engine's environment before any thread starts (`web_engine.rs`) and removes `QTWEBENGINE_DISABLE_SANDBOX` and `QTWEBENGINE_REMOTE_DEBUGGING`; an engine whose environment is not ours is not started | Chromium takes its switches from there, the user's as well. `LaunchEnvironment` gives the user's values back to what my-mail starts. |
| Without a sandbox no HTML is shown, and the view says why | Chromium's sandbox needs unprivileged user namespaces, which some systems forbid. It would end the application; so it is tried first in a short-lived child. On Windows the child is our own program with the token and the job the engine uses, suspended, and what Windows then says of its rights counts; on macOS it is a system tool under Seatbelt that must fail to read a file. The answer is never "yes" because of the system's name. |
| The engine starts with the first HTML message; the library is linked | Linking costs 11 MB and 10 to 20 ms at the start; the engine's processes come later, and only for who needs them. |
| As high as the message up to `maximumHeight` (the window's height), then it scrolls inside | Every 1000 px of view cost about 7 MB of memory at 900 px wide (measured offscreen), and textures end at 16 384 px. In a view no higher than the window, Tab and find bring what they reach on screen by themselves. At either end, and when the message fits, the wheel goes on to the pane (the shim decides it, the engine would keep it); `scrollPage` lets the pane's keys do the same. `scrollTo` goes to a place, for a screen reader: the engine only moves by a distance and answers later, so one move is made at a time and checked when it has ended. |
| The engine is asked for the height with a view of one pixel, and nudged by a pixel when pictures have come | It never says less than its view's height, and tells a new size only with a new size of the view. |
| While the engine's view changes its size, the page is held on screen as a picture until the engine has drawn it again | For some frames the engine's view is empty, which is a hole in the window (measured on Wayland). Whether it is drawn is seen in the pixels: a page has a solid ground. |
| The page is covered with its ground until the engine has left the page before and drawn this one | No flash of white, and never the previous message under this one's header. |
| Links are reported, not followed: a click, the middle button, `target=_blank`, Enter. Only `http`, `https` and `mailto` | The reading pane opens them through the portal by its own rules. |
| A link is reported encoded (`QUrl::toEncoded`), and `ChosenLink::find` compares addresses by what they mean, not by how they are written. The question shows, and the browser gets, the address the sanitiser checked | Qt's text for an address has letters for `xn--` and a space for `%20`. Compared as text, a link that says apple.com and goes to a look-alike host lost its warning, and honest links were asked about. |
| A host in a link's words is read across a space or a line's end beside its full stop and with `·` or `•` for it (`apple .com`, `apple·com`, `apple • com`), when the ending can hardly be a word: `.com`, `.org`, `.co.uk`, a country's; not `.NET`, not the start of a sentence | They read as the address and gave no warning. Not read: a name broken up between its letters (`a p p l e . c o m`, `apple.c om`), or written out ("apple dot com"). Honest words look like that too often, and pointing at the link still shows where it goes. |
| An address the message does not have is always asked about, with what its links to the same host claim | It can only come from a spelling nobody foresaw. Refusing it would break honest links; opening it would trust it. |
| No core dumps (`core_dumps.rs`), for the engine's processes too | A dump holds open messages and tokens. The limit is 1 byte: at 0 Linux still runs a crash reporter that dumps are piped to. Not `PR_SET_DUMPABLE`: portals could not read who calls them, and Chromium could not make its sandbox. |
| `unknownUrlSchemePolicy` lets a user's click through, and the navigation is then refused | With unknown schemes disallowed the engine drops a click on `mailto:` and tells nobody. |
| The words of a search are marked with the CSS Custom Highlight API by two scripts of ours (`mail_marks_read.js`, `mail_marks_show.js`) in the isolated world | JavaScript stays off for the page, and its policy still forbids scripts; the isolated world is the engine's own way in and sees the page only from outside. A highlight adds no element and no attribute, so no rule of a message can tell (elements around the words would change `:first-child`, `+` and flex rows). Members are taken from where they are defined, since a message's `name="…"` can take their place. Only numbers and colours go into a script. Without a search none runs. The engine's own find marks one text, in its own colours. |
| Only a plain message stands on the theme's ground, every other one on white paper (`Report::wants_paper`), decided by the sanitiser from the markup alone, so showing pictures never changes it. See "What a plain message is" below | On the theme's ground a message could imitate one of our bars, "Show pictures" for example. |
| A marked word is written in the page's text colour (`textSoft`, on paper `paperText`), on `selection` or `paperSelection`; on darkened paper in `textSoft` on `paperDarkSelection`, which is translucent because the engine lightens a dark band; not on paper that is printed | White words on a message's dark button would not read on the light band. |
| At most the first million characters of a message are searched, fewer when Unicode takes them apart (`U+FDFA` is 18 letters; half a million Cyrillic ones), and 10,000 places marked (`SearchMarks`) | They are read and searched on Qt's thread: a million `U+FDFA` held it for 1.6 s. |
| A pointer that comes into the view is told to the engine as a move as well (`Climber`) | The engine only listens to moves: straight from the scroll bar onto a link, it saw nothing until the next one. |
| Esc never reaches the engine, and keys it has no use for go to the items around the view | The engine keeps Esc even when it does nothing with it, and hands other keys only to its direct parent. |
| Pages are drawn with the graphics card only where every card has a driver of Mesa's (`amdgpu`, `i915`, `nouveau`, `radeon`, `xe`); with any other, NVIDIA's own above all, without (`--disable-gpu`, `web_engine.rs`; decided on 2026-12-23) | Qt WebEngine can stop the whole application for good when a view is drawn while another begins. See "The freeze" below. |
| When the page's process ends, the view says so and offers "Try again" | It never reloads on its own: a message that crashes it would do it again. |

**What a plain message is** (`plain.rs`, `css/plain.rs`; decided on 2026-12-23). Until then boxes were recognised, and three
security reviews each drew our bar out of something that was not: 300 quote bars, lines in the cells of a table, letters without
any width between two lines. Now it is the other way round: everything a message uses has to be on a short list of what cannot
draw, and whatever is not on it, known or unknown, makes the message white. In doubt that is right: paper is never wrong, only less dark.

- *Elements*: text and its emphasis, headings, paragraphs, lists, links, quotes, `pre`, tables of plain cells. Not on it: pictures of
  any kind, `hr`, `mark`, captions and columns.
- *Attributes*: names, languages, alignment, `font` with a size or a face, `border=0`, cell spacing up to 40 px, `width=100%` of a table.
- *Styles*: fonts, weight, slant, a size from 9 to 48 px (at most 2.6 times larger or 0.6 times smaller through elements in each
  other), a line height from 1 to 3, alignment, list marks, underlines and lines through text in its own colour, margins, paddings and
  indents from 0 to 200 px (hanging up to 48 px), `pre-wrap`. In a sheet, sizes are absolute, since nobody works out what a rule is for.
- *Everything else is white*: borders, backgrounds, colours, widths and heights, overflow, floats, `display`, `nowrap`, letter and word
  spacing, `!important`, computed values, `position` and every other property we remove, unless only Word or another engine reads it.
- *Quotes get a line of ours*, one for each level, 2 px wide with 10 px beside it, in `borderStrong`, as in plain text. The sender's
  line only says that it is a quote; it is not written. All of them are on one side (the right one when the whole message is written from the
  right), and none stands in a table, so no two can be the sides of a box.
- *Habits of mail programs are left out instead of listed*: `border:none`, `letter-spacing:normal` and what else Chrome copies along, black
  text (`#222`, Yahoo's `#26282a`), the colours Outlook and Gmail give links, Outlook's line above an answered message (known by what
  follows: a name in bold with a colon), `line-height:107%` (written as 1.07). Gmail's way to indent, a `blockquote` with `border:none`, becomes a `div`.
- It is one or the other: a message is written as a plain one until something is not on the list, and then once more, as it was sent.

Measured on one made-up answer each from Outlook, the new Outlook, Outlook on the web, Gmail, Apple Mail, Thunderbird and Yahoo
(`tests/corpus/mail`): all seven stay on the theme's ground. A logo in the signature, a photo, a table with lines or a newsletter
makes a message white. The samples were written after what these programs send, not taken from real mail; real ones may show more habits.

`what_is_drawn_with_never_stays_in_a_plain_message` looks for anything that draws in whatever is called plain (so do all other tests and
the fuzzer), and `a_plain_message_draws_neither_an_area_nor_a_frame` has Chrome draw 300 messages put together from the ends of the list
and looks at the pixels: no filled area of 60 × 8, no closed frame of 100 × 12.

- *Characters that draw make it white too* (`Drawing` in `text.rs`; the fourth review drew a rounded frame with `╭─╮`): box drawing and
  blocks, coloured and large squares, Braille patterns, the pictures of old computers, private use (whatever a font has there), letters
  in boxes, lines over and through letters, more than three marks on one letter, tiles, staves, the signs of the I Ching, upright bars
  other than `|`. Geometric shapes (`▪`, `●`) are fine alone, as in front of an item, and not two in a row.

It leaves open: lines of underlined spaces, `_` or `—`, which only have the text's own colour, and words with a link and no box at all.
`|` and `_` close no frame, whatever the font, even with lines as close as the list allows (drawn by Chrome in six fonts and four sizes,
2026-12-23). A message without markup goes the same way when it holds such characters: it becomes a page, on paper.

**The freeze** (measured on 2026-12-23, Qt WebEngine 6.140.1; its development branch has the same code). Without buffers that Qt
and the engine can share (GBM, which Qt never uses with NVIDIA's own driver), the thread that draws the window takes the lock of all
views (`Compositor::Observer::compositor`), asks the engine's graphics thread for a copy of the page and waits for it
(`Buffer::skImage`). When a view begins just then, that thread first waits for the same lock (`Compositor::bind`). The stacks of three
frozen runs show exactly these two waits. Qt's own `qml` program does it as well.

- Six views that begin anew all the time: with NVIDIA's driver frozen in 5 of 5 runs, on average after 7 seconds; without the card
  in none of 25 runs of a minute; with an AMD card and Mesa in none of 3. Without the card or with shared buffers nobody waits
  with the lock held, so this is no matter of luck.
- Drawing everything without the card would be simpler, but costs those it is no use to. A long message on a screen with scale 2
  (AMD, a pane of 850 × 820) then scrolls at 30 pictures a second instead of 60 and takes 78 % of a processor core instead of
  12 %; at scale 1 it stays at 60. The first page is there no later (0.3 against 0.5 s), memory differs by 15 to 60 MB either way.
- Not cures: one view after the other (any page that is drawn meanwhile is enough), `QSG_RENDER_LOOP=basic` (froze
  too), `QTWEBENGINE_FORCE_USE_GBM=1` with NVIDIA (Qt: "for debugging purposes only", pictures can be wrong). Drawing the window with
  Vulkan and `--disable-gpu-compositing` did not freeze in one run each, which proves nothing.
  my-mail unsets `QTWEBENGINE_FORCE_USE_GBM`, which would undo the choice.
- The sandbox is the same either way (looked at in the running processes): Qt runs the engine's graphics thread in our process, there
  never is a process for it, and the process that reads a message has no card, no network and no privileges in both cases.
  `/sys` says the driver in Flatpak too; where it says nothing, the card is not used.
- `tests/many_views.rs` runs such views on a real display. It can only fail on a computer with NVIDIA's driver, so the choice of the
  driver has a test of its own. No report of it was found at Qt (QTBUG-146858 may be it); when Qt has mended it, the rule can go.

**Screen readers** (2026-12-23, Qt WebEngine 6.140.1; its development branch has the same code). The engine describes a page to a
screen reader only once it is told that one has started (`AccessibilityActivationObserver`): when it begins itself while one runs, as
ours does with the first HTML message, it never hears that, and every message is empty. So `mailEngineProfile` tells it with Qt's own
call (`QAccessible::setActive`), only when a screen reader runs. Nothing is forced on: without one no page is described and nothing
is paid for it. No switch, door or setting changes. What a screen reader presses is a click, which is reported and goes nowhere. The
page is named "Message text"; what the sanitiser takes out is not in it.

Qt gives the words of a page a name but no text to walk through (AT-SPI's `Text`), and a screen reader walks by line, word and letter,
and reads on by itself, only in the object that has the keyboard. So while one runs (`QAccessible::isActive`, told by an
`ActivationObserver`) the pane has one more item, `ReadingAloud.qml`: a read-only text edit, drawn in no colour, with everything the
pane shows as plain text, from the sender's line of the first message to the end of the last. The keyboard is on it wherever it would be
on the pane itself, and its keys go to the pane, so for the eyes nothing differs. It is the last thing in the document, so reading on
ends with it; it is one pixel high, so a review of the screen finds the message itself. What it reads comes on screen, about: a row is
scrolled as far as its text was read. Links and headings are only words in it; the real ones stay where they were, and
`Tab` goes from link to link. Orca's own keys for them (`K`, `H`) stop at the first one: outside a browser it moves on only from what has
the keyboard.

The text is made in Rust (`reading_aloud.rs`), an HTML body's by `Sanitized::read_aloud`: one more walk of the sanitiser's writer. It
has a line for each block, marks for the items of lists, `, ` between cells and what pictures say of themselves.
When something changes elsewhere, only that is replaced and the reader stays where it is; another message, or a body that
was waited for, is another object with the keyboard, which is read from its start.

*It costs the window nothing.* A message made to be slow takes up to a second to read, so that happens on a thread of its own
(`read-aloud`), and an answer for a body that is not shown any more is dropped; until it comes the text says "Getting this message…". All of it is at most
200 KB and 10,000 lines, and says so when that cuts it short. A line over 2,000 characters is parted at a space, a word over 200 anywhere:
Qt lays a paragraph out whole at every change. Without a screen reader there is neither item, text nor thread. (Qt says that one runs for any program that
asks for the accessibility tree, a test tool too.)

*A message cannot speak for my-mail.* What it says stands between "Message text begins, amber." and "Message text ends, amber."
The word is chosen by chance from forty, one that is in nothing of what is shown. A sender could list the others and so choose it. So when
several of them are there, or the message speaks of a "message text" or its end, the mark is six digits by chance instead ("4 8 2 9 1 7", from the
system's random numbers), which nobody can know. A line that speaks of the "message text" begins with "The message says:". Compared is what is
heard: consonants without what stands between them, those that sound alike as one, across lines and elements, and a letter of another alphabet as any (`massage tekst`,
"Message" and "text" on two lines). It is a rough ear: it can take an ordinary sentence for such words, which costs nothing but the number.
Names and titles that others wrote stay on their line.

*The ear gets what the eye gets* (`css/sight.rs`). Not read: what is hidden, cut off, smaller than 3 px, or in the colour of what is behind it (a contrast under
1.1). Rules are applied by their weight, with names, classes and ids alone or inside each other. Read although the sender keeps it from
screen readers: `aria-hidden`. Not known without laying the page out, and so read in doubt: what a rule hides through `:first-child`, an attribute, a neighbour (`+`,
`~`) or the width of the page; text on a picture, a gradient or a half transparent colour; an inline element with a height of nothing.

Directly after `Tab` to a link in a page the arrow keys have nothing to walk through and Orca says "blank"; `Escape` and `Enter` go back to the text.
`tests/read_aloud.rs` reads the messages on a real display, with the screen reader there before the engine and after it, and walks through
their text, one of 100 KB too.
Heard with Orca 51 on KWin (2026-12-23), on X11 and on Wayland: by line, and with "Say All"; by word on X11.

The engine never shows anything of its own: no menu, tooltip, dialog, error page or scroll bar. The menu key
and the right button are reported (`contextMenuRequested`) for a menu of ours, and `printToPdf` gives the
bytes to print. A message is printed as it is shown, so for paper it is shown with `paper`.

**In Flatpak** (measured 2026-12-23 on the 6.12 runtime) Chromium cannot make its own sandbox inside
Flatpak's, so the runtime's WebEngine is patched to ask Flatpak's portal (`org.freedesktop.portal.Flatpak`) for one.
The process that reads a message then runs in a second Flatpak instance (`sandbox=true`) with its own mount and process
namespaces: no session bus, no display, no GPU, and not my-mail's data folder; Chromium's system call filter comes on top
of Flatpak's. Two things differ from outside Flatpak: it shares the app's user namespace, and its network
namespace, so there only the system call filter keeps it from opening a socket. The runtime brings the engine, so neither a
base app nor `QTWEBENGINEPROCESS_PATH` nor a further QML directory is needed. Our fonts are installed under
`/app/share/fonts`, since the page's process finds fonts through fontconfig only.

`app/tests/mail_view.rs` runs the view in the real engine, in the sandbox: the hostile messages with and
without the sanitiser against a server that must see no connection, allowed pictures, parts of other messages,
links, keys, the wheel, find, the marks of a search, copy, PDF, and a page process that is killed. That no file is opened and
that the page's process is locked in is asked of each system in its own way (`app/tests/watched`, `app/tests/page_process`).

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
| HTML of other programs is read with its style sheet, as on the screen of a computer (`Screen::COMPUTER`: a window 1100 to 1920 pixels wide): every selector the sanitiser lets through, and `@media` | Outlook writes margins and colours as classes (`p.MsoNormal`); without them an opened draft gets blank lines between its lines and shows what was hidden. The sheet is the sanitiser's, so its rules are allow-listed. |
| What is hidden (`display`, `visibility`, the attribute `hidden`) is not read. Where it can't be told, because it depends on the screen or takes more than 5 million steps (`sheet.rs`), it is left out and `is_cut` says so (2026-12-24) | A stranger's hidden text would go out under the user's name. Newsletters keep their text: their questions about width ask for telephones and tablets, up to 1024 pixels, and have a plain answer. |
| What is there and not seen (no size, cut off, in the colour of what is behind it) is not read either: `sight.rs` asks `my_mail_sanitize::shown`, the check behind `read_aloud`, for each element. In a quote such text and the words of its pictures are left out of the plain text and of what the editor gets, the HTML stays as it was sent; in a draft, text in the colour behind it stays and gets a colour that is seen. A paste is not looked at. It counts as unseen only when that is certain: selectors that are not understood and rules for some screens can only show text (2026-12-24) | It would go out as readable words under the user's name. A draft may be the user's own, written on a dark ground. Of a paste the ground does not come along, nor colours and sizes. Where it takes too long to tell, the text is left out and `is_cut` says so. |
| Text is left out only when it is certain that nobody sees it; in every doubt it stays, in the plain text, the quote in the editor, drafts, new mails and copied events. The ground behind a text is certain only while the boxes around it hold the text: a column's colour, a shadow inside a box, a picture, `background-clip`, a text that may stand outside its box (floats, low boxes and lines, `text-indent`, `nowrap`; it may lie on any ground of the message then) or something that may lie over what follows it (`Rules::look_over`) make it unknown, unless every ground it can stand on has the same colour. `<font size>`, `<h1>` and `<big>` have sizes of their own; the words of a picture stay when the picture is seen. White is also known as `hsl()`, `rgb()` with percentages and from 98 % opacity. A declaration counts only when all of its value is what the property may have (`css/grammar.rs`): what every browser refuses says nothing and the one before it goes on, what is not certain makes the property unknown. A word that may be longer than its box stands on an unknown ground, and what is `visibility: hidden` paints none (2026-12-25) | Words the reader saw and the answer loses are the worse fault. Compared with what Chrome draws for random messages. Known limits, all on the side of keeping: `:first-child`, `[class]`, `calc()`, gradients and `text-shadow` can hide text that is read all the same. |
| An event copied to a calendar without formatting takes `Sanitized::text_that_is_seen` (2026-12-24) | Guests would read it. The index of the search and the previews in lists and notifications keep `plain_text`: they stay on this computer, and many senders write a hidden first line for just that place. So does the import of a `.pst`, which loses nothing of the user's own mail. |
| 11 pt is not written on text | It is the message's own size, which Outlook repeats on every paragraph. |
| Of what a part is missing (`Content::missing`: the text of a copied draft, the quote) stays noted in the draft, also when it is changed, saved and opened again (2026-12-24) | What is missing does not come back. A quote nobody changed goes out as it was read, not as the editor has it; only a message over the sanitiser's own limits (8 MB, 100,000 elements) is shorter there too, and the plain text beside the HTML has the editor's limit of lines. Of a paste only the bridge knows (`Paste::Part`), as long as the mail is open: the original is still where it was copied. `Missing::quote` is about the editor, `Missing::sent_quote` about what goes out: only the second is said beside a quote that is folded. |
| What a view says of it has one place, `app/src/bridge/part_missing.rs` | The same sentence for a quote, a copied draft, an automatic reply and a paste (DESIGN §6). |
| Arial, 11 pt, on each part; no colour | Without a font Outlook shows Times New Roman. Black on white is left out so that dark mode works for the reader. Black on a highlight stays. |
| A link has no colour or underline of its own | Qt writes its theme's link colour into every link, and the reader's program has its own. A colour the user gave to a link is lost with it: the two cannot be told apart. |
| Fonts other than monospaced are dropped | The editor offers none. |
| A word over 1000 characters gets places where a line may end (`U+2060 U+200B`) while it is in an editor (`long_words.rs`) | Qt lays such a word out in the square of its length, at every key: 400 KB took 2.4 s, now under 0.1 s (2026-12-23). Nobody sees them; everything an editor gives out, to a mail, a draft or the clipboard, is without them, and the same two signs in a text itself stay. |
| Pasted HTML loses sizes, fonts, colours and pictures | As drawn (DESIGN §3.2). The colours of a page belong to it: white text from a dark one would be unseen. |
| Links go to `http`, `https` and `mailto` only | The same as in shown mail (§7.1): others would be removed at the other end. |
| Content-IDs are random | A file or computer name in one would leave with the message. |

**The quote** is the sanitised original as it was, not what the editor could hold of it. The sanitiser is told what its result is for
(`Purpose`): only for the viewer is a plain message written in the viewer's own form (§7.2); drafts, quotes and pasted text (`Policy::for_writing`)
keep their sender's lines and margins, and are the same however often they are saved and opened. It is changed
only when the user asks to (`Quote::to_fragment`, `Quote::edited`). Its style sheet goes into the
message's `<head>` with `.mail-original` in front of every selector, since Gmail and Outlook do not read
the `:where()` of the viewer's page. Rules that match nothing in the quote and `url()` are left out, and
the rest is written in `<style>` elements of at most 8192 bytes: Gmail drops a longer one, and one with a
picture in it. What a rule hides is marked `display:none` on the element too, for programs that read no
sheet; what only some screens hide is not, for the answer may be read on a telephone, where the other of two blocks is shown. Pictures inside the HTML (`data:`), which Gmail and Outlook do not show, become parts of the message.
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
   becomes unknown, one that was held goes out. Who marks the moment from which nobody knows (the end of a message over
   SMTP), and finds no mark, uses `restored_unsent`: that attempt did not leave, and the message goes by itself.

A message whose file cannot be uploaded fails before any attempt (`OutboxItem::fail`). Eight attempts
without a word to the user, then it is failed; being offline or signed out costs none, nor does a server that ends the
conversation before it has the message (`Wait::Reached`), nor an attempt that was not made (`Outcome::NotMade`). A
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
- **One pane at a time** (DESIGN §3.44, 2026-12-25). In mail `Room` (`app/src/bridge/reading_room.rs`, behind `MainView`) knows whether a
  message is open, because what is open counts as read. Everywhere else a list and its page are two halves of one view, and nothing outside asks
  which one shows: `Controls/PaneSteps.qml` keeps that, with where the keyboard came from, and draws nothing. A view binds the
  visibility of its halves to it, and its arrow, `Esc` and `Alt+Left` to `back()`. The settings, the signatures and the agenda use it;
  calendar, contacts and rules take the same. The buttons of a card that is too high stay in sight through `Controls/CardFoot.qml`.
- **What a start does not need is built later** (2026-12-26). Settings, the sign-in card, the first-start page, the contact form and "Manage
  categories" are in a `Loader` that is active from the first time they are wanted, and stay then. `Main.qml` reaches them through
  `theSettings()` and `theSignIn()`; the properties `settingsDialog` and `signInDialog` are `null` before.
- **No icon is looked for on the disk** (2026-12-26). Every icon is in the program, but Qt Quick's `IconImage` asks the icon theme too, and
  one without a picture at that moment searched every folder of every theme: 2.7 of the 4 seconds of a start. `useNoIconTheme`
  (`app/shims/desktop.cpp`) gives Qt a place with nothing in it.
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
Undo; a sign-in started over the accounts). The hub also holds the user's settings, and is how
one object calls another (`Folders` opens a list in `Messages`, which tells `MailStatus` its counts
and `Commands` whether there are tabs): the call is queued on the other's `qt_thread()`, never made
inside the first. Everything the views show is computed by plain Rust next to each object
(`sign_in_view.rs`, `accounts_view.rs`, `toast_view.rs`, `session_view.rs`, `folders_view.rs`,
`messages_view.rs`, `reading_view.rs`, `mail_status_view.rs`, `commands_view.rs`) and unit-tested there without Qt.
Shared by the mail objects are `mail_data.rs` (what the core told about accounts and folders),
`message_text.rs` (a row's words; the reading pane's are in `reading_text.rs`), `when.rs` (times and date sections in the system's conventions)
and `list_rows.rs` (the rows of a windowed list and their edits).

**Shortcuts** (2026-12-15). Each `Shortcut` belongs to one place and is enabled only while that
place is in use; `tst_Main` (`test_no_two_enabled_shortcuts_share_a_key`) fails when two enabled
shortcuts share a key in any screen. The main screen's keys come from the core's command list (the
palette's source, §9.3 `Commands`), so a key's meaning is decided once, in Rust; they are off while
Settings or the sign-in card is open over it. Outside it only Settings' own `Ctrl+,` (close) and the
toast's `Ctrl+Z` and, where there are no panes, `F6` are written in QML; the main window's own
`Ctrl+Z` (its undo history) takes over the toast's when it exists.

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
sign-in, and first start shows then.With `accounts` the window
shows the main screen (`MainScreen`, §9.3), and Settings or the sign-in card over it when asked.
After Undo the window stays on `accounts` until the core answers it
(every Undo is answered, §5: the list with the account back, the list again, or `AccountsProblem`),
so first start never flashes in between.

State 3 ("Getting your mail…") is not on screen. The core sends the list with the new
account before `SignedIn`, so the window has already switched to `accounts` (first start) or the
sign-in dialog closes on `finished` (Settings) by the time state 3 would show. The main screen itself
says "Getting your mail…" and shows the folders and messages as they come, which is sooner than
waiting on the card for them; the card is built and tested (`tst_SignInCard`).

**`Session.focusMoved(item, kind)`** (invokable): the window reports every move of the keyboard
focus (the item's `objectName` and type, never its text) and `Session` logs it at debug level
(`focus moved item=accountList kind=…`). It decides nothing; it makes a keyboard path readable in
the log, and the end-to-end tests (`app/tests/accounts.rs`, `mail.rs`) wait on it instead of on timers.

**`Session.system`** (constant: `linux`, `windows` or `macos`) is what QML asks where a system draws or does something in another way (§9.17), and
`Session.shownKeys(keys)` writes keys as that system does: `Ctrl+Shift+M`, or `⇧⌘M`. `Session.placeAction(place, key, modifiers)` says what a pressed key does
in the `calendar`, among the `contacts` or on the `rules` (empty for none of their keys), and `Session.placeKey(place, action)` which key is shown for it: both
read the core's `PLACE_KEYS`, a Mac's own keys with them, so no view names a key of its place itself. `Session.contrastTheme` with `contrastWindow`, `contrastWindowText`,
`contrastHighlight`, `contrastHighlightText`, `contrastHotlight` and `contrastGrayText` is a contrast theme of Windows; `Theme` then draws with these alone.

**`WindowChrome`** (`QObject`, one in each `OwnWindow`): the system's part of a window that draws its own title bar.

| Member | Kind | Meaning |
| --- | --- | --- |
| `dress(window, own)` | invokable | The window shows, or its state is another: the system does its part, or takes it back with the desktop's title bar. |
| `dressed()` | signal | It did. |
| `corners` | `bool` property | The system cuts round corners. |
| `buttonsEnd` | `real` property | Where the Mac's own buttons end; 0 elsewhere. |
| `fitting(window, wanted)` | invokable | The size a window opens with: the `wanted` one, or as much of it as its screen has room for beside the taskbar and the like. |
| `placeMaximise(place, scale)` | invokable | Where the maximise button is; an empty place where there is none. |
| `maximiseHovered`, `maximisePressed`, `maximiseClicked()` | `bool` properties, signal | The pointer there, which Windows tells of itself. |
| `showMenu()`, `titleDoubleClicked()` | invokable | Windows' menu of the window; what a double click does on a Mac. |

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
| `consentLink` | `QString` | The page where an administrator approves `clientId` for the whole organisation. |
| `consentLead`, `consentAsks`, `consentIdLabel`, `consentClose` | `QString`, constant | The message's fixed parts, so the card draws the same words with the page and the id in `mono`: lead, `consentLink`, asks, id label with `clientId`, close, a line each, are `consentMessage` (the words are written once, in Rust; `tst_SignInCard` checks shown = copied). |
| `finished(accountId)` | signal | The sign-in shown is over, decided by the core's states: signed in (the account), "Go to it" (the account already here), or back to `first-start` from any other state (empty). The sign-in dialog closes on it; with an account, the window (`Main.qml`, its only handler) makes it the current row of Settings → Accounts when that is open, and after Add an account in the folder pane opens its Inbox (`Folders.showAccount`). |
| `start()` | invokable | Sign in with my-mail's registration: Add a Microsoft account (first start), Settings → Add an account, Add another account, Add it again (12). Shows `waiting` without links before it returns, so a view that opens the sign-in dialog right after never shows first start's words in it. Names no account (an earlier sign-in's account is cleared). |
| `signInAgain(accountId)` | invokable | "Sign in again" for that account (a row of Settings → Accounts): `SignInAgain`, `waiting` at once, and the account is remembered with the start, so states 11 and 12 name it, also after "Try again". An id not in the core's last list starts nothing. |
| `allowImport(accountId, what)` | invokable | Asks in the browser for a permission an import waits for, `old-mail`, `calendars` or `contacts` (`PermissionCommand::Allow`, §9.16): `waiting` at once. When it was given before, no browser opens and `finished` follows. |
| `startWith(clientId, tenant)` | invokable | Sign in with the organisation's own registration. Both values are checked again in Rust; unchecked values start nothing. |
| `clientIdProblem(text) → QString` | invokable | "" when `text` (trimmed) is a GUID, else "This doesn't look like an ID: it has the form xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx" (the core's `check_registration`). |
| `tenantProblem(text) → QString` | invokable | "" for a GUID or a domain name, else the same sentence. |
| `cancel()` | invokable | Back and Cancel: `CancelSignIn` (stops the loopback listener, drops a sign-in held for a locked keyring, disarms the offline retry); the core answers `first-start`. Closing the sign-in dialog calls it; the core ignores it when nothing waits. After `signed-in` the first card is there before the call returns, which the dialog uses before it opens for the next account. |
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
| `askRemoval(row)` | invokable | What "Remove" calls: sends `DescribeRemoval`. When nothing would be lost, the account is removed as soon as the answer is there. One at a time: until it is answered, another call does nothing. |
| `removalAsked(title, text)` | signal | Something would be lost: the view opens the confirmation dialog with these words. See "Asking before an account is removed", below. |
| `answerRemoval(remove)` | invokable | "Remove anyway" (`true`), or Cancel, `Esc` and leaving the page (`false`). `false` before the core's answer withdraws the removal; `true` without a question does nothing. |
| `removalWithdrawn()` | signal | The account the open question is about is gone: the dialog closes. |
| `accountRemoved(row)` | signal | The row went as the user asked, at once, and `RemoveAccount` was sent; the view moves the focus. The core's `AccountRemoved` raises the removal toast on `Toasts`. The data is deleted only when that toast goes without Undo (DESIGN §3.10). |
| `announcement(text)` | signal | Words for screen readers; the view calls `Accessible.announce`. |

**`Toasts`** (QObject). The one toast showing (DESIGN §3.8).

| Member | Kind | Meaning |
| --- | --- | --- |
| `message`, `actionText` | `QString` | The words; `actionText` empty for a toast without an action. |
| `secondActionText` | `QString` | The button before it ("Always for this sender"), which `actSecond()` presses; empty for none. |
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

The reading pane says its questions, failures and an answer's Undo here too (`hub::tell`, §9.8); its action sends the command that came with it
or copies a text, and without the action nothing happens.

Settings → Accounts opens the card for an account over itself: "Add an account" calls `AddAccount.open()` and shows
the address, a row's "Sign in again" or "Enter password" calls `SignIn.signInAgain(accountId)` first, so the dialog
opens on what was started. The dialog never shows first start's welcome.

**`AddAccount`** (QObject; 2026-12-24, DESIGN §3.32 to §3.35). One card at a time: the address, every provider but
Microsoft, a new password, changed servers. `adding_view.rs` decides which card comes, `adding_card.rs` holds the words;
`AddingCard` draws the parts. `AccountCard` shows `SignIn`'s card instead while `SignIn.state` is not `first-start`.
A yes that can't be taken back ("Trust it", "Use …", "Ask", "Change anyway", and "Use …" of `BesideCard`) counts only once its question has stood
there for longer than the system's double click, a second at least (`consent.rs`): the second press of a double click, or a key that is held,
was meant for the question before. One that comes too soon does nothing and begins the wait again. The answer names the server or the fingerprint
that was on the card.

| Member | Kind | Meaning |
| --- | --- | --- |
| `state` | `QString` | The card: `address`, `looking`, `how-gmail`, `password`, `own-client`, `paste-client`, `client-ready`, `browser`, `browser-failed`, `confirm`, `not-found`, `inside-network`, `by-hand`, `checking`, `trust-program`, `already-here`, `new-password`, `added`, … It changes last, after the parts. |
| `sign`, `title`, `text`, `note`, `busyText`, `copyText`, `details` | `QString` | The parts; an empty one is not drawn. `sign`: `warning`, `lock`, `negative`, `info`, `offline`, `ok`. Paragraphs of `text` are lines. |
| `words` | list | `text` once more, word by word, where names in it stand out: `{text, strong, after}`, `after` being what follows without a space. Else empty. |
| `account` | `var` | `{name, line, initials}` of the account that is here already. |
| `steps` | list | `{text, more, opens, words: [{text, strong}]}`; `openStep(index)` opens its page. |
| `lines` | list | `{label, before, strong, state, word}`: a server, a thing checked, a line of a table. |
| `choices`, `choice` | list, `int` | `{title, text}`; `choose(index)`. In `not-found` each has the button of the same number. |
| `buttons`, `links`, `hasPrimary` | lists, `bool` | `{action, text}`; the first button is the primary one where `hasPrimary`. |
| `fieldLabel`, `fieldHint`, `fieldProblem` | `QString` | The password field, there when it has a label. |
| `form` | `var` | `{incoming, outgoing, same, passwordHint}`, each server with its values and a problem for each field. Never a password. |
| `wrongField` | `QString` | What gets the focus: `address`, `password`, `client-id`, `client-secret`, `incoming.host`, … It is emptied while the core looks, so the same mistake twice is told twice. |
| `address`, `addressLabel`, `addressProblem`, `kinds`, `canGoBack` | | The first card, and whether there is one before this. |
| `open()`, `start(address)`, `chooseKind(kind, address)`, `press(action, password)`, `useServers(incoming, outgoing, same)`, `useClient(id, secret)`, `useFile(url)`, `back()`, `cancel()`, `copy()`, `copyDetails()` | invokables | A password goes through once, into `TypedPassword`, and is kept nowhere in the interface but in its field. |
| `changeServersOf(accountId)` | invokable | "Server settings" over the list; `opened` follows. |
| `signInWord(accountId)` | invokable | "Enter password" or "Sign in again". |
| `finished(accountId)` | signal | It is over; empty: without an account. |
| `opened()` | signal | The core shows a card for an account that is here: the window opens the dialog, over Settings if that is open. |
| `announcement(text)` | signal | Words for screen readers. |

**`AccountPage`** (QObject): a mail account's own page. `shown`, `title`, `line`, `works` (`{text, works}`), `problem`,
`details`, and what it says is always what the core has, never what was just clicked:

- `notice` (`{title, text, action, button}`; an empty title: none): what the user has to look at, "Which folder is which?" while the
  folders are only guessed.
- `question` (`{title, text, act}`; an empty text: none): what the notice's "Set it up…" asks first. The yes is `press("own-client-anyway")`, which agrees to
  the servers named there and to no others.
- `rows` (`{action, title, line, warning, control, button, value, checked, choices}`). `control` is `button` (without a word of it the row only
  tells), `text` (the name, `value`), `check` (`value` beside the box) or `choice` (a menu of `choices`, of which `value` holds: who sends the invitations); `warning` shows `line` as one.
- `labels` (`{name, depth, label, colour, shown, marks, spokenName}`) and `labelsEmpty`: what "Choose…" of "Labels in the folder list" lists, there only
  for an account with labels. `findLabels(text)` filters, `toggleLabel(row)` shows one in the folder pane or hides it, `showLabels(shown)` all that
  are listed; each holds at once.
- `contactsOffered` and `contactsShown`: the switch "Contacts", there as soon as my-mail may read them (`setContactsShown(shown)`).
- `open(accountId)`, `press(action)`, `rename(name)`, `check(action, checked)`, `choose(action, index)`, `close()`; `wanted(accountId)`: the page is asked for from
  outside Settings, by the toast about a calendar and contacts.

It closes itself when the account goes. Opening it ends "Not now" of the question for the contacts' permission. "my-mail found out that this server keeps none" is said only once the store knows it.

**`BesideCard`** (QObject; DESIGN §3.35): the cards about the calendar and the contacts beside a mail server, opened by their rows on the
page. `shown`, `state`, `sign`, `title`, `text`, `words`, `note`, `busyText`, `details`, `lines`, `buttons`, `links`, `fieldLabel`,
`fieldProblem` and `canGoBack` are those of `AddAccount`; `user` is what stands beside the password; `form` is `{label, hasBoth, address,
user, problem, contactsProblem}`, there when servers are typed (it has a label). `press(action)`, `signIn(user, password)`,
`connectTo(address, user, password)`, `connectApart(…)` with a server of their own for the contacts, `back()`, `close()`, after which
what is being tried goes on, `copyDetails()`. `beside_view.rs` decides which card there is; one server that serves both has one card. Its
fields are empty for each new question, and a password is kept nowhere.

**`FolderRoles`** (QObject): "Which folder is which?". `shown`, `busy`, `canConfirm`, `problem`, `rows` (`{label,
choices, choice, problem}`); `open(accountId)`, `choose(row, choice)`, `confirm()`, `close()`, which answers nothing.

The view keeps the time (it pauses on hover, focus and an inactive window, and restarts from the
full `toastDuration`/`toastInfoDuration` × `textScale`) and reports `expire()`; the core decides
what the outcome means. After Undo, the window waits for the core's answer (above): any list
ends the wait (the account back, or the list again when it was already visible or is unknown),
and so does `AccountsProblem` for the Undo, which shows "Couldn't bring back <address>. It stays
removed."

**`Settings`** (QObject).

| Member | Kind | Meaning |
| --- | --- | --- |
| `sections` | `QStringList` | The titles of the sections, in order (DESIGN §3.9). The palette finds them and their settings: `SettingPlace::id` is the section, or the section and the row ("Mail/keep"). |
| `section` | `int` | The section shown; kept between openings while my-mail runs. |
| `showSection(index)` | invokable | Shows that section (out of range does nothing). |

**Asking before an account is removed** (the owner's decision, 2026-12-22). The core's
part is `DescribeRemoval` and `Removal`; the bridge's is `accounts_view::Removal`. What only this computer has of an account is lost with it, so the interface asks first:

1. "Remove" sends `Command::DescribeRemoval{account}` instead of `RemoveAccount`. It changes nothing.
2. The core answers once with `Event::Removal(RemovalFacts)`: the `account`, `changes` (what the user did that
   the server does not have yet: steps, counted like `WaitingChanges` but only of this account, "Mark all as read"
   where mail is still to come in, answers to invitations, automatic replies not saved, and one for each
   draft the server does not have as it is here), `unsent`
   (the mails in the Outbox, those that failed or may have been sent included), `event_drafts` (events that were written and neither
   saved nor sent) and `snoozed`. When the database cannot say, it
   answers `Accounts` and `AccountsProblem{action: Remove}`, like a removal that failed; for an account that
   is not in the list (any more), only `Accounts`.
   *Drafts.* One counts when it was never saved there, when words or files are still to come (also while they are
   being saved: until the server has confirmed them), or when it was thrown away and the server still has it. One
   in the Outbox counts once, as unsent. In an open window it counts from the first word, before it is written
   down; but not at all when there is another account, since it goes on there when this one leaves. The writing hub
   looks this up, because it alone knows the windows, and hands it to the manager, which does not wait for it.
   The sentence stays true with drafts in it: "3 changes that haven't reached the server would be lost"
   (all its forms: DESIGN §3.10, `accounts_view::removal_question`).
3. `loses_nothing()`: send `RemoveAccount` at once, as before. Otherwise the approved confirmation dialog shows the
   numbers that are not 0, with "Remove anyway", which sends `RemoveAccount`, and "Cancel", which sends nothing.
   The numbers are those of the moment of the question; changes go on being sent while the dialog is open.

The bridge keeps the account's id, never its row, from the first key to the answer, so a list that changes meanwhile
cannot send another account away. An answer nobody waits for any more (the user left the page, closed Settings or
started a sign-in) is dropped; nothing on screen says that it is awaited, because it is looked up on this
computer, offline too. An account that disappears ends the removal, and closes its question.

**Everything kept only here, and whether the question counts it** (decided 2026-12-23). The rule: what the user wrote
or did and would lose is counted; what the server has, or what can be read or worked out again, is not; nor is how
the user likes to see things, which takes a moment to set again and would make the question appear at every removal,
until nobody reads it. The test `losses::tests::somebody_decided_about_every_table` (store) fails when a table is not in this list.

| Table | Counted | Why |
| --- | --- | --- |
| `message_changes`, `message_deletions`, `folder_changes`, `categories`, `sender_rules`, `action_steps` | `changes` | Steps on their way to the server, one for each thing the user did. Categories and rules without a step are on the server. |
| `read_marks` | `changes` | "Mark all as read" waits for mail that is still to come in; nobody else knows that wish. |
| `meeting_answers` | `changes` | An answer, its comment and the time it proposes, until the server has confirmed it; also when it was sent and nobody knows whether it arrived. |
| `meetings_by_mail` | no | What came by mail about a meeting: its text while no calendar has it, who may send for its organiser, and the user's answer. The mails and the sent answer say it too. |
| `meeting_takes` | no | What a mail about a meeting writes into a calendar, or the answer to one that Google takes, beside its row in `item_changes`: which meeting and version, and with an answer the mail about it, prepared, which goes into the outbox in the transaction that stores what the server said. The change it belongs to is counted. |
| `meeting_replies` | no | What the user answered to an invitation by mail, with the time stamp of the mail; never the meeting's name, only its hash. The mail in Sent says it too, and one on its way is counted with the outbox. |
| `item_changes` with `change_kept`, `change_own`, `item_change_links` | `changes` | What the user did in calendars and address books, one for each step. A move to another account counts at both. |
| `handed_out` | no | What was ever asked of a server about a meeting or a contact and has no certain end, so that nobody is invited twice. The change it was for is counted above, or was let go. |
| `event_drafts`, `event_files` | `event_drafts` | An event that is being written is on this computer alone. The files attached to it are copies that belong to it, or to the change it is sent with, which is counted above. |
| `item_notices` | no | What is still to be said or done after a change, as mail to guests: seconds, except offline. |
| `notice_mails` | no | Which mails in the outbox answer which of these questions. While one of them waits the question is not asked; taken back, it is asked again; sent, it is over. |
| `rules` | `changes`, those a server is to have and has not as they are here | A new rule, or a change to one, that was not sent yet. Rules that run on this computer, and those that are off at Google, are gone with the account they are for: they would sort nothing without it. |
| `automatic_replies` | `changes`, when there is `unsaved` | What the user wrote and has not saved, or what could not be saved. `known` is the server's; `turned_off` only serves the Undo of "Turn off", which the user did on purpose. |
| `drafts`, `draft_files`, `draft_answers` | `changes`, one for each draft that differs from the server's | See *Drafts* above. The files under `drafts/` are copies that belong to them. |
| `drafts_to_list` | no | Which drafts' rows in Drafts are to be written again; the drafts themselves are counted above. |
| `outbox`, `parcels` | `unsent`; `changes` for one that was sent and whose copy is only here | Mail that would never be sent, and what it was sealed as; one that may have been sent is counted too. A copy is only here while it is looked for, on its way to Sent or missing there (`CopyState::is_only_here`, which every new state has to answer). |
| `parcel_ids` | no | Which mail of ours an answer from somebody in Bcc belongs to. The answers go with the account. |
| `draft_copies` | no | Which versions of a draft are on the server. |
| `account_sending` | no | What was learned about the outgoing server. It is asked again. |
| `snoozes` | `snoozed` | Only my-mail knows when a message comes back. Counted when the server has it in the Snoozed folder, and not when it waits to be deleted for good; before that the snooze is a step, and when that is lost the message is where it was. |
| `snoozed_folders` | no | Which folder is the Snoozed one; found again by its name. |
| `accounts`, `account_addresses` | no | From the sign-in. The name, colour, place and "Focused/Other" (`sorts_focused`) of an account are how it is shown; who tells people of a meeting (`telling`, "Always do this") is asked again. The keyring's token is replaced by signing in. |
| `folders`, `messages`, `recipients`, `message_categories`, `message_shadows`, `message_arrivals`, `message_refs`, `thread_ids`, `missing_messages` | no | The server's mail, or what it said last; conversations are made anew from the headers. |
| `folder_list_sync`, `folder_numberings`, `message_sync`, `mailbox_sync`, `mailbox_missing`, `sync_passes` | no | How far the reading is. |
| `rule_accounts` | no | When the rules were read, and whether the user saw Microsoft's warning. It is asked again. |
| `rule_mail`, `rule_marks`, `rule_steps` | no | Which new messages wait for the rules on this computer, which had their turn, and which steps the rules did. |
| `sending_pace` | no | Whose turn it is to be sent, and how much at once. |
| `contents`, `loose_contents`, `message_bodies`, `message_attachments`, `message_sources`, `space_freed` | no | Text and files kept for offline (with `bodies/`): the server has them. |
| `opened_messages`, `chosen_keys` | no | What opening encrypted mail told: the subject inside, and which key opens it. Opening it again tells it again. |
| `imports`, `import_folders`, `import_items`, `import_there`, `import_losses`, `import_hours`, `import_shelves`, `import_things`, `import_targets`, `import_calls`, `import_made`, `exports`, `export_files`, `export_items`, `export_shelves`, `export_losses` | no | How far mail, calendars and contacts from and to files are. No work is lost: the files are not touched, what is in goes with the account. The question names a running one by its file. While the removal can be undone they keep their state and nothing begins. |
| `agendas`, `agenda_events`, `agenda_series` | no | The server's calendar. |
| `calendars`, `calendar_windows`, `events`, `event_texts`, `event_left_out`, `occurrences`, `event_index` | no | The server's calendars, and what is worked out from them. The colour, the shape and "hidden" of a calendar on this computer are how it is shown. |
| `contact_places`, `contacts`, `contact_texts`, `contact_addresses`, `contact_groups`, `contact_group_says`, `group_members`, `group_members_sought`, `contact_deletions`, `contact_index` | no | The server's address books, and what is worked out from them. Stars that a server doesn't know are how contacts are shown here; before another contacts server is taken the user is told how many there are (`Losses.stars`). |
| `contacts_apart` | no | Which contacts the user said are different people: how they are shown. |
| `contact_accounts` | no | Whether an account's contacts are shown, and whether the user wants to be asked for them later: how my-mail shows them. |
| `reminder_marks` | no | Which reminders were put off or are done, each for the time it was shown for: an event that is moved is reminded of anew. `minutes` says up to which of an event's reminders. |
| `opened_texts` | no | The text of encrypted messages that were opened, for searching, while the user wants that. Opening them again keeps it again. |
| `opened_text_rule` | no | Whether it is kept: "Find encrypted mail by its text", which is off at first. A choice about this computer, and no account's. |
| `search_documents`, `search_index`, `search_categories`, `search_prints`, `search_queue` | no | Made from the mail. |
| `step_changes` | no | What Undo and "Try again" go by. What was done is on the server; what was not is counted above. |
| `account_servers` | no | Which mail servers the account has. They are found or typed again when it is added again. |
| `account_dav_servers`, `account_dav_hosts` | no | Where its calendars and contacts are, and the further hosts the user agreed to. Found or typed again as well. |
| `account_dav_declined` | no | That the user wants no calendar or no contacts beside the mail ("Don't use it"). Asked again. |
| `account_capabilities`, `account_permissions` | no | What the servers announced or the user permitted; asked again. |
| `confirmed_folders` | no | Which folder is which, where the server doesn't say. my-mail asks again. |
| `favourite_folders`, `collapsed_accounts`, `collapsed_folders`, `recent_folders`, `labels` | no | How the folder pane looks. |
| `picture_senders` | no | Whose pictures are always shown. Without it they are blocked again, which is the safe side, and one click allows them. |
| `signature_choices` | no | Which signature an account starts with. The signatures stay. |
| `work_times` | no | When the user works, as Microsoft or Google says it. Asked again. |
| `signatures`, `recent_searches`, `recent_event_searches` | no | They belong to no account and stay. |
| `entries_to_remove` | no | Which entries of the keyring no account uses any more. What hangs on an account goes with it unless somebody still needs it, and this is still needed: the keyring deletes by it, also after the account is gone, and without it a password nobody uses would stay there for ever. A row goes when the keyring has deleted its entry. |

`settings.json`, `state.json` and the personal dictionary belong to no account and stay too.

*Snoozed mail stays in the Snoozed folder; a removal does not move it back to the Inbox.* A removal only touches this
computer: it works offline and with a sign-in that has run out, often the reason for removing the account,
and Undo brings everything back. Moving mail on the server would do none of that, would change the mailbox on the user's
other devices, and would leave half of it moved when the connection drops. So the question says how many there are, and the user
can unsnooze them first. After adding the account again they are ordinary mail in that folder.

`RemoveAccount` itself asks nothing and is unchanged. While its Undo is offered the account's engine is stopped and
its mailbox closed: nothing of it is sent, neither changes nor mail, and `WaitingChanges` leaves it out. All of it stays
in the database, so after Undo it goes on where it was. When the toast has gone without Undo, the row goes
and all of that with it; nothing is sent.

**The tests' identity platform.** Builds with the app's `test-endpoints` feature (turned on only
by the app's own dev-dependency on itself, so only for `cargo test`) read
`MY_MAIL_TEST_IDENTITY_PLATFORM` and accept plain `http` on a loopback address for it (auth's and
graph's features of the same name); it is their Microsoft Graph too, under `/v1.0`. No shipped
build has the code. A value that is set but not usable
stops the app with an error before anything starts: a test never falls back to Microsoft.
`MY_MAIL_TEST_PICTURE_SERVER` (`name@127.0.0.1:port@certificate file`) does the same for remote pictures: the
fetcher then knows that one name, trusts that one certificate and may connect to that one loopback address; every other
rule for pictures stays, and any other private address is refused as always.
`MY_MAIL_TEST_GOOGLE` (the addresses of tokens, mail, calendar and contacts) and `MY_MAIL_TEST_DAV` (`name server of:stands,… certificate file`) send what is
meant for Google and for `CardDAV` and `CalDAV` servers to made-up ones on this computer; an address that is not a loopback one is refused, and the app does not start.
`MY_MAIL_TEST_SYSTEM` (`windows` or `macos`) has a test build draw its windows and write its keys as there (§9.17); it does nothing else.

**Logging.** `MY_MAIL_DEBUG=1` turns on debug lines for my-mail's own code only (every `my_mail*`
target) and keeps every other library at warnings, so their debug output (request headers and
bodies) never reaches the log. Nothing secret is logged at any level: the end-to-end test checks
every app's log for tokens, the authorisation code, ID tokens (`eyJ`) and the people's names and
addresses.

### 9.3 The main window's contract (folders, list, status, commands)

Written on 2026-12-22 from the approved drawings (DESIGN §3.1, §3.6, §3.7), and built the same day.
The stand-ins in `app/qml/tests/mock/` have exactly this: `tests/qml.rs` compares these tables with
them, with the roles the bridge gives and with the views' rows (`the_main_window_s_contract_is_kept`),
and the stand-ins with the real objects (`the_stand_ins_match_the_real_objects`). The views' tests
(`tst_FolderPane`, `tst_MessageList`, `tst_StatusBar`, `tst_MainScreen`) define the behaviour the bridge
keeps.

Everything here is on Qt's thread and answers at once from what the bridge holds. What needs the core
is a `MailCommand`, and its events change the models later; no invokable waits. Invokables given a
row that does not exist do nothing.

**`Folders`** (`QAbstractListModel`): the folder pane's rows in order: the favourites, then each account
with its folders, without what is collapsed, and under them, at an account with labels, those that are to be shown.
It is built from `MailEvent::Folders`, `Favourites`, `Sync`, the categories and the accounts list. Changes are replayed as inserts, removals and changes, never as a reset,
so the keys and the scroll position stay.

| Role | Type | Meaning |
| --- | --- | --- |
| `kind` | `QString` | `favourite`, `account`, `folder`, `heading` (over an account's labels; the keys pass over it), `label`, or `loading` (the three bars of an account whose folders are not here yet; the keys pass over it). |
| `name` | `QString` | The folder's name as the server gives it, or the account's. Of a nested label only what is behind the one it is in. |
| `colour` | `QString` | The colour of a label's dot; empty without one. |
| `provider` | `QString` | An account's "Microsoft 365" or "Outlook.com". |
| `depth` | `int` | A folder's or a label's level: 0 at the top. |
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
| `openRow(row)` | invokable | Opens a favourite or a folder: `OpenList` with its scope, the filter back to All. The Outbox, a favourite while messages wait in it (§9.7), is shown in the list's place instead. |
| `setExpanded(row, expanded)` | invokable | Opens or closes an account or a folder with subfolders. |
| `favouriteAction(row)` | invokable, `QString` | What the menu offers: `add`, `remove`, or empty when it can be neither (All inboxes, Flagged and Drafts are always there). |
| `setFavourite(row, favourite)` | invokable | Adds the folder to the favourites or removes it. |
| `showAccount(accountId)` | invokable | An account was added: its Inbox opens as soon as its folders are here, unless the user opens something else first. |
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
| `checked` | `bool` | It is one of the messages being selected (`Actions.selecting`, §9.6). |
| `category`, `categoryColour` | `QString` | Its first category and that one's colour in `Theme`; empty for none. |
| `categoryOthers` | `int` | How many categories it has besides. |
| `dueText` | `QString` | "Due Fri", "Overdue": only in Flagged. |
| `overdue` | `bool` | Its date is gone by. |
| `hereText` | `QString` | "On this computer" for a draft that the server does not have yet (§9.4), else empty. |
| `locked` | `bool` | Something of it is signed or encrypted (DESIGN §3.39). |
| `sealed` | `bool` | It is encrypted, its subject too, and was not opened yet: `subject` and `preview` are our own words. |
| `moreText` | `QString` | "Show 29 more" under the last message shown of a long conversation (DESIGN §3.25), else empty. |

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
| `sort` | `QString` property | `date`, `from` or `subject`. |
| `peopleText` | `QString` property | The sort `from` in words: "From", or "To" in Sent Items and Drafts, where the rows show whom the mail is to and the store sorts by that name. |
| `reversed` | `bool` property | Not the sort's first direction (oldest first, Z to A). |
| `orderText`, `reversedText` | `QString` properties | The two directions in words: "Newest first" and "Oldest first", "Soonest first" and "Latest first" (Flagged, Snoozed), "A to Z" and "Z to A". |
| `conversations`, `canGroup` | `bool` properties | The setting, and whether this list can be grouped (`ListView::groups_conversations`; never in a Snoozed folder, where each message comes back by itself). |
| `signInText`, `signInAccount`, `serversAccount` | `QString` properties | The bar over the list, empty for none; the account its button signs in, or the one whose servers it opens (a server that leads into this network, DESIGN §3.34). With neither there is no button. |
| `showRows(first, last)` | invokable | The rows on screen. |
| `selectRow(row)` | invokable | Selects it. |
| `clickRow(row)` | invokable | Selects it, and opens a draft that only this computer has in the writing window. |
| `openDraft(row)` | invokable, `bool` | Goes on writing the message of this row; false when it is no draft. Enter and a double click ask first. |
| `setExpanded(row, expanded)` | invokable | Opens or closes a conversation: its messages are inserted under it or removed. A selection inside moves to the conversation. |
| `showMore(row)` | invokable | Shows the rest of the conversation that ends in this row (`moreText`). |
| `conversationRow(row)` | invokable, `int` | The conversation a `child` row is in. |
| `setFilter(name)`, `setFocus(name)`, `sortBy(name)`, `setReversed(reversed)`, `setConversations(on)` | invokables | Another list of the same folder (`OpenList`). |
| `runEmptyAction()` | invokable | "Show all", or the way to Other. |
| `revealRequested(row)` | signal | Bring the row on screen; -1: another list, start at its top. |
| `announcement(text)` | signal | Words for screen readers. |

**The window onto the list** (`messages_view.rs`, `list_rows.rs`). 100 rows are read when a list opens.
At least 60 rows beyond the screen are held on each side and about 200 are kept; what is further away is
counted only. A step of up to 400 rows is read on from the row at the end of what is held; anything
further is a jump and is read by its offset, from the nearer end. One window is asked for at a time, and
only the answer to the last request counts: an answer for another list (`ListId`), or one that a change
has overtaken, is dropped. After a failed read nothing is asked again until the user scrolls or the list
changes.

When `ListChanged` names changes, what is held is read again with room for as many rows as can have come
or gone, and the two readings are compared: what stayed keeps its place, and the rest is inserted,
removed or changed in ranges, never as a reset. A row is known by its conversation, or by its message.
So the selection and what is on screen stay where they are; at the very top, new mail is shown as it
comes. When the selected message goes, the row that takes its place is selected; when a conversation
closes, or the message selected in it goes, the conversation is.

An expanded conversation is read whole, and again when the core names it, when a message shown in it
changed, or when its count is another. Scrolled far away it is folded, and opens again when it is near.

`Folders` opens the first account's Inbox when the app starts (the next account's while the first has no
folders yet), and an Inbox again when the open folder is gone. Focused and Other appear once an Inbox is
read completely; until then its list is whole.

**`MailStatus`** (QObject): the status bar, from every account's `MailEvent::Sync`, and while the calendar is shown also from
the core's `Status`, `Changes`, `Calendars` and `Shown` (`calendar_standing.rs`, 2026-12-25; DESIGN §3.30). `News::of` takes from an event only what the bar needs, on the
dispatcher's side; `None` is an event the bar isn't handed. The most pressing state of mail and calendars is shown, of two alike the calendar's.
While my-mail reads what would come along with an event that is moved, `text` says so while the calendar is shown (`mail_status::show_checking`, from `CalendarQuestion`).

| Member | Kind | Meaning |
| --- | --- | --- |
| `state` | `QString` property | `synced`, `syncing`, `offline`, `keyring` (locked, or none), `slow`, `needs-sign-in`, `problem` (mail could not be read or saved) or `first-load`: the dot's colour. Several accounts share the bar: offline first, then the keyring, which counts for all of them, then what needs the user, then what is slow, then what goes on. |
| `text` | `QString` property | What it says; empty before the core has answered (no dot then). |
| `folderText` | `QString` property | "Inbox · 214 messages, 7 unread"; empty during the first load. With one pane at a time "Inbox · 7 unread", and "1 of 214" while a message is open. While the calendar is shown, in any view: "Today · 5 meetings, next in 12 min", or "Nothing this week" when that is what the view has. Among the contacts: "All contacts · 214". |
| `waitingText` | `QString` property | "3 changes waiting", while they cannot be sent; `text` says "Syncing 3 changes…" when they are. In the calendar also "1 change waiting · 1 change not saved": those of its changes that can't be sent now, and those a server didn't take. Also what has waited for more than a day, though everything is up to date. |
| `waitingTip` | `QString` property | For those: "Rowing club: waiting since yesterday, 09:41. my-mail goes on trying.", under the pointer or with the focus on it. |
| `outboxText` | `QString` property | "2 messages waiting to send · 2 need you", empty for none: a link to the outbox (§9.7). |
| `ageText` | `QString` property | "my-mail is 3 months old", once a month from three months after the release on (DESIGN §3.47); else empty. A click opens Settings → About. |
| `importText` | `QString` property | "Bringing in mail · 38%", while mail comes in from files (§9.16); else empty. A click opens Settings → Import and export. |
| `ageSeen()` | invokable | It was clicked: it goes until next month. |
| `hint` | `QString` property | "Esc goes back to Inbox" while the results of a search are shown, else empty; empty too while one of them is open in their place. |
| `signInAccount` | `QString` property | The account the "Sign in" link signs in; empty for no link. |
| `announcement(text)` | signal | A state worth saying aloud, at most once in 10 s for the same one. |

**`Commands`** (`QAbstractListModel`): the core's command list (§9.1), one row for each key of each
command that exists. A command of a later milestone is not in it, and its button in the window is
disabled.

| Role | Type | Meaning |
| --- | --- | --- |
| `commandId` | `QString` | The `id()` of the core's `CommandId` (§9.6), and `select-messages`, which has no key and so no row. |
| `keys` | `QString` | One key sequence, as DESIGN §4.1 writes it. |
| `ready` | `bool` | It can run now (`availability`, §9.6). |

| Member | Kind | Meaning |
| --- | --- | --- |
| `available` | `QStringList` property | The commands that exist. |
| `keysOf(commandId)` | invokable, `QString` | Its first key, for tooltips and screen readers; empty for none. |
| `run(commandId)` | invokable | Does it, from a key, a button or later the palette. |
| `requested(commandId)` | signal | The effect is the window's: `toggle-folders`, `next-pane`, `previous-pane`, `main-menu`, `open-settings`, `automatic-replies`, `about`, `add-account`, `show-mail`, `show-calendar`, `show-contacts`, `new-event`, `new-contact`, `search`, and what opens a panel of `ActionsHost`: `move`, `go-to-folder`, `categories`, `manage-categories`, `flag-date`, `snooze`, `snooze-date`, `command-palette`, `shortcuts`. |

**`MainView`** (QObject): how the window is laid out, kept between runs with the settings.

| Member | Kind | Meaning |
| --- | --- | --- |
| `folderPaneWidth`, `listPaneWidth` | `int` properties | The widths the user chose, 0 for the design's own; the view fits them to the window. A width counts at once; while more changes are on their way to the core, its older answers are passed over. |
| `folderPaneShown` | `bool` property | Shown in a window wide enough for it. |
| `readingPaneShown` | `bool` property | The reading pane is not hidden; where there is room for one pane only it is not there all the same. |
| `messageOpened` | `bool` property | Without the pane beside the list, a message stands in the list's place: one was opened with a click or `Enter` (`Messages.clickRow`, `Search.clickRow`, `Outbox.openRow`), answered, or named by a notification. Until then what the list has selected is only chosen: it is not read, and does not count as read. |
| `previews` | `bool` property | Rows show previews. |
| `setFolderPaneWidth(width)`, `setListPaneWidth(width)`, `setFolderPaneShown(shown)`, `setReadingPaneShown(shown)`, `setPreviews(shown)` | invokables | |
| `setOnePane(onePane, onMessage)` | invokable | The window has room for one pane only, or for more again. The message stays when the keyboard is on it, or was before a menu, a card or a dialog over it took it. |
| `backToList()` | invokable | From the message in the list's place. |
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
| `SwapFavourites{one, other}` | Two favourites change places. Answered with `Favourites`. |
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
(`FolderPaneWidth`, `ListPaneWidth`, `FolderPaneShown`, `ReadingPaneShown`, `Density`, `Previews`, `Conversations`) and
is answered with `Event::Settings(Settings)` when something changed; `Command::QuerySettings` asks
for them again. A width of `None` is the design's.

**A draft that is only on this computer** is a row of Drafts like the others (§5). What is different:

| What | Contract |
| --- | --- |
| The row | `MessageSummary::draft_here()` is `Some(DraftId)`: show "On this computer". It is `None` once the server has the draft; the row then comes as *changed*, with the same `MessageId`. A search result has the same method on its `message`. |
| Its values | `to` (only what is an address), `subject`, `preview`, `received_at` (the last change here), `importance`, `has_attachments`; `conversation` is that of the message it answers. Always read, never flagged, no categories. |
| Counts | In the folder's and the favourite's `total`, whether or not the folder has been read in full. |
| Opening it | `WritingCommand::Open { start: Start::Draft(id) }`, never `Start::Message` and never the reading pane: both answer that there is no such message. |
| Throwing it away | `WritingCommand::DiscardDraft { draft }`, then `UndoDiscard { draft, compose: None }`, with the toast of the writing window. The row goes at once and Undo brings the same one back. |
| Actions | `SelectionFacts::drafts_here` lists the chosen ones; every other number is of the other messages. Offer read, flag, category, move, snooze, junk and archive only while `messages > 0`. A command on a mixed selection leaves them out; Delete sends the command for the messages and one `DiscardDraft` for each of `drafts_here`. |

### 9.5 The reading pane's contract

Written on 2026-12-22 from the approved board (M3Reading; DESIGN §3.1), before the bridge. The stand-in
`app/qml/tests/mock/Reading.qml` has exactly this, `tests/qml.rs` (`the_reading_pane_s_contract_is_kept`)
compares these tables with it and with the views that draw them, and `tst_Reading` defines the behaviour
the bridge keeps. The object is `app/src/bridge/reading.rs`, what it shows is worked out in `reading_view.rs`
(plain Rust, tested without Qt), its words are in `reading_text.rs`, and the lists inside a row are objects of
`reading_part.rs`; `the_stand_ins_match_the_real_objects` holds them to the stand-in.

`ReadingPane` takes `reading` (below), `commands` (§9.3) and `htmlView`, the component that shows a page. The
model answers at once from what it holds, as in §9.3; invokables given a row, person or attachment that does
not exist do nothing. Everything a message says is untrusted: the core removes control characters and
bidirectional overrides from the lines it composes, and the views draw all of it as plain text.

**`Reading`** (`QAbstractListModel`): what the pane shows, one row for each message, newest first. A single
message is one row. Another message or conversation is other rows, never the same rows with other data; a
body that arrives, an answer or a download changes the row it belongs to.

| Role | Type | Meaning |
| --- | --- | --- |
| `moreText` | `QString` | Not empty: this row is no message but the line in place of folded ones (§9.11), "Show 29 more messages, 24 November to 13 December"; its other roles are empty. |
| `heading` | `QString` | The date heading above this row of a long conversation that is all shown, as in the list (DESIGN §3.25); else empty. |
| `open` | `bool` | Shown whole; otherwise it is the folded line. A single message is always open. |
| `unread` | `bool` | |
| `sender`, `address` | `QString` | The name and the address of the sender; either may be empty. |
| `initials` | `QString` | For the avatar. |
| `summary` | `QString` | The line under the sender: "to you, Mara Lindqvist · Today 09:42". |
| `time`, `preview` | `QString` | For the folded line. |
| `spokenName` | `QString` | The folded line's sentence for screen readers. |
| `nameMismatch` | `bool` | The name contains an address that is not the sender's: the warning shows. |
| `people` | list model | The rows of Details, below. |
| `invitation` | list model | None, or one row: the invitation. |
| `invitationsText` | `QString` | "3 invitations came in this mail. They are below, as files." when there are several (`SeveralInvitations`), which have no card; empty otherwise. |
| `picturesBlocked` | `bool` | The message has remote pictures that were not loaded: the bar shows. |
| `picturesMissing` | `QString` | Pictures left out for lack of room; empty while any are blocked. `askable`: they come when asked for, `full`: the message has too many itself, `files`: and those are among its files. |
| `picturesFrom` | `QString` | Who "Always for …" names; empty when it is not offered, because the sender may not be who the message says (§9.8). |
| `attachments` | list model | The files, without the pictures shown inside the body. |
| `bodyState` | `QString` | `loading`, `text`, `html`, `offline` (not downloaded yet, no connection), `error`, `gone` (moved or deleted elsewhere) or `closed` (it stays encrypted; `protection` says why). |
| `bodyText` | `QString` | The plain text, for `text`. |
| `quotes`, `links` | list models | The quoted parts and the links of `bodyText`. |
| `page` | `QString` | The handle of the sanitised page, for `html`: only the page's view can turn it into content (§7.2). |
| `paper` | `bool` | The page has colours of its own and stands on white paper; otherwise it takes the theme's. |
| `darkened` | `bool` | Whether such a page is wanted dark: the setting, or what the user chose for this message (`setDarkened(row, on)`). Only the dark theme does it. |
| `errorReason`, `errorDetails` | `QString` | The sentence, and the technical text behind "Details" (empty: no Details). Neither has an address, a subject or a token in it. |
| `picturesNever` | `bool` | It came encrypted and has remote pictures, which never load: the bar says so, without a button. |
| `protection` | `QVariantMap` | What of it is signed or encrypted, below. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `state` | `QString` property | `none` (nothing selected), `several`, `message` or `conversation`. |
| `folderText` | `QString` property | Under "Select a message to read it": "214 messages, 7 unread". |
| `countText` | `QString` property | "3 messages selected" for `several`, "3 messages" for a conversation, from ten on "34 messages · 2 unread · Jonas, Mara, Priya and 5 more", otherwise empty. |
| `orderText` | `QString` property | "Oldest first" or "Newest first", what `turnRound` brings, from ten messages on; else empty. |
| `missingText` | `QString` property | Offline: how many of the folded ones are not on this computer, else empty. |
| `subject` | `QString` property | |
| `unread`, `flagged` | `bool` properties | Of what is selected: which of Mark as read or unread, and Flag or Clear flag, the buttons offer. |
| `onlyOnServer` | `bool` property | A search result that is still fetched, or could not be: the page is shown, and the buttons are off. |
| `fileName`, `fileText` | `QString` properties | In the window of a message that is a file: its name, and "This message is a file: … It is in none of your accounts."; else empty. |
| `zoom` | `real` property | The body's size, 1.0 for none. |
| `allowedSenders` | `QStringList` property | The names of the senders shown here whose pictures always load: "Block pictures from …" in the More menu. |
| `readAloud` | `bool` property | A screen reader runs: the pane has the text it reads (§7.2). |
| `beginAloud()` | invokable, `QString` | All that is shown as one text, to be read from its start. |
| `readAt(position)` | invokable, `QPointF` | The screen reader is there: in this row (x, -1 for none), and how far into it (y, 0 to 1). |
| `setOpen(row, open)` | invokable | Folds or unfolds a message of a conversation. |
| `setDarkened(row, on)` | invokable | Shows a message with colours of its own darkened, or as it was sent, while my-mail runs; a new value of the setting ends that. |
| `showMore(row)` | invokable | Unfolds up to 100 of the messages a line stands for. Their rows come in its place. |
| `turnRound()` | invokable | The oldest at the top, or the newest again, from the top of the pane. It is of this showing: the next conversation begins with its newest. |
| `tryAgain(row)` | invokable | Asks for the body again. |
| `showPictures(row)`, `alwaysShowPictures(row)` | invokables | For this message; for its sender from now on. |
| `blockPictures(index)` | invokable | Takes `allowedSenders[index]` off the list. |
| `accountOf(row)` | invokable, string | The account of a message, for the small card of somebody in it (§9.15). |
| `copyAddress(row, person)` | invokable | Puts the address of a `people` row on the clipboard. |
| `copyErrorDetails(row)` | invokable | Puts `errorDetails` on the clipboard. |
| `openAttachment(row, attachment)` | invokable | Downloads when needed and opens it through the portal. A program is refused, whatever the view asks. |
| `saveAttachment(row, attachment)`, `saveAllAttachments(row)` | invokables | Through the portal's file chooser. |
| `tryAttachmentAgain(row, attachment)` | invokable | Does again what failed, opening or saving. |
| `answerInvitation(row, answer)` | invokable | `accepted`, `tentative` or `declined`. |
| `proposeTime(row)` | invokable | Gives the meeting to `MeetingProposal` (§9.6), then asks the window for `propose-time`. |
| `settleAnswer(goes)` | invokable | What the user says to `answerAsked`: the answer goes readable, or nothing is sent. |
| `removeFromCalendar(row)` | invokable | For a cancelled meeting. |
| `sendAnswerAgain(row)` | invokable | Sends the mail with the answer once more, which was not sent. |
| `takeIntoCalendar(row)` | invokable | What the card's own button says (`offer`): what the mail says goes into the calendar. |
| `tryCalendarAgain(row)` | invokable | Writes the answer into the calendar once more, which didn't take it. |
| `showInCalendar(row)` | invokable | Shows the meeting where the calendar has it. |
| `actOnProtection(row, part, action)` | invokable | A button of `protection`, of the message (`part` empty) or of one of its frames. An action the message doesn't offer does no harm: the core asks for a passphrase or a key only where it is wanted. |
| `unlockKey(row, part, passphrase, kept)` | invokable | The passphrase of the key a notice asks for, `kept` until my-mail closes. The Rust side wipes its copy. Then the message opens by itself. |
| `tryKey(row, part, choice)` | invokable | Tries the key at this place of the notice's `choices`, that one only. |
| `openLink(row, url)` | invokable | The core checks the link and opens it, or asks first when its words name another address. |
| `pointAtLink(url)` | invokable | The link under the pointer or the keyboard, for the status bar; empty when there is none any more. |
| `aloudChanged(at, removed, text)` | signal | `removed` characters of that text at `at` are now `text`. |
| `aloudAnew()` | signal | It is another text: a new object takes `beginAloud()`. |
| `revealRequested(row)` | signal | Bring the message on screen; -1: something else is shown, start at its top. |
| `announcement(text)` | signal | Words for screen readers. |
| `answerAsked(words)` | signal | An answer given in this object would go readable to somebody marked "Always encrypt" (DESIGN §3.40). `ReadingPane` asks, in its window; one question at a time. |
| `keyHelpRequested(what, address, name)` | signal | The main window's part of a button: `settings` (Encryption), `find` (a key for this person, §9.18), `person` (this one in "People's keys"), or `bring-in` and `key` (a step of `KeyPage` or `PeopleKeys` is about to open there). Only the reading pane's object says it, also for windows of their own. |

**`protection`** (a role of `Reading`; DESIGN §3.39). One value, as nothing in it is long; written in `protection_text.rs`. **Every list is
always there** and the views count it and look its rows up by place, so that a field keeps the keyboard and what was typed in it while the
words around it change.

| Key | Meaning |
| --- | --- |
| `marks` | At most two: `icon`, `tone` (empty, `warning` or `negative`), `text`, `spoken`. |
| `title`, `lines`, `foot`, `links` | The panel of the marks. A line has `icon`, `tone`, `text` and `actions`, none or one; `links` is none or one action, "Priya's certificate". |
| `otherSender` | "Inside, this message names another sender: …", or empty. |
| `notices` | None or one: `icon`, `tone`, `title`, `text`, `actions`; `asks` for a passphrase, with `busy`, `problem` and `piece` (the purpose of its `SecretField`, §9.18); `choices` of keys (`name`, `note`, `groups` of the fingerprint), of which `chosen` is tried next. |
| `frames` | The protected parts of a message that isn't protected as a whole: `part` (its number, for the invokables), `heading`, `text` with `quotes` and `links` as for `bodyText`, `actions`, `notices`. Their files stand among `attachments`. |

An action is `{ action, text, tip }`. The view does `explain` itself: it opens the panel.

**`people`** (a role of `Reading`): From, To, Cc, the date. A message to very many people has the first 100 and
a last row "… more" without an address.

| Role | Type | Meaning |
| --- | --- | --- |
| `label` | `QString` | "From", "To", "Cc", "Date"; empty when it is the same as the row above. |
| `who` | `QString` | The name and the address, or the date in full. |
| `address` | `QString` | What Copy copies; empty for no Copy. |

**`attachments`** (a role of `Reading`):

| Role | Type | Meaning |
| --- | --- | --- |
| `name` | `QString` | The file's name, one line. |
| `note` | `QString` | Under it: the size, "Downloading… 4.1 of 12 MB", "Couldn't download.", "3 KB · my-mail doesn't open programs". |
| `status` | `QString` | `ready`, `downloading`, `failed`, `program` (it can be saved, never opened) or `link` (a file in the cloud: it opens in the browser, there is nothing to save, and `note` names the host it leads to). When the files could not be listed, one `failed` row says so. |
| `progress` | `real` | 0 to 1 while `downloading`. |

**`invitation`** (a role of `Reading`):

| Role | Type | Meaning |
| --- | --- | --- |
| `title`, `when` | `QString` | The meeting, and its time and place as shown. |
| `month`, `day`, `weekday` | `QString` | The date tile: "DEC", "17", "Thu". |
| `availability` | `QString` | `free`, `conflict`, or empty when it is not known. |
| `availabilityText` | `QString` | "You are free then", "Conflicts with …". |
| `canAnswer` | `bool` | False for one's own meeting and one that needs no answer. |
| `answer`, `answerText` | `QString` | The answer given (as in `answerInvitation`; empty for none), and its words: "You accepted", with the time that was proposed. For a time somebody else proposes only the words. |
| `canPropose` | `bool` | Another time can be proposed: "Propose a new time" is offered. |
| `cancelled` | `bool` | |
| `canRemove` | `bool` | The cancelled meeting is still in the calendar: "Remove from calendar" is offered. |
| `differences` | `QString` | What the calendar has where a mail says something else, a line each: "instead of Thursday 17 December, 14:00–15:00", "Room 2 instead of Room 4". |
| `doubt`, `doubtText` | `QString` | `warning` when something speaks against the sender, `info` when nobody can tell who it is or when there is something to know about the answer; empty for neither. And its words, from the core's `Invitation::notes`. |
| `canSendAgain` | `bool` | The mail with the answer was not sent, as `answerText` says: "Send again" is offered (`sendAnswerAgain(row)`). |
| `stays` | `QString` | The answer holds although something else of the meeting changed: its words. |
| `guest`, `guestText` | `QString` | What a guest answered to the user's own meeting: `accepted`, `tentative` or `declined`, and the words. |
| `calendarDone`, `calendarFailed` | `QString` | What was asked of the calendar is there, or could not be written: its words. |
| `timeChanged` | `QString` | The answer was not sent, because the time changed meanwhile, and is asked for again: its words. |
| `offer`, `show` | `QString` | The words of the button that changes the calendar (`takeIntoCalendar`), and of the one that shows it (`showInCalendar`); empty without them. |
| `canTryCalendar` | `bool` | The organiser gets the answer, and the calendar didn't take it: "Try again" is offered (`tryCalendarAgain`). |
| `calendarRefused` | `bool` | The same, whether or not it can be tried again. |

**`quotes`** (a role of `Reading`), in UTF-16 positions of `bodyText`, whole lines, in order:

| Role | Type | Meaning |
| --- | --- | --- |
| `start`, `length` | `int` | |
| `depth` | `int` | 1 for a quote, 2 for one inside it, and so on; the core stops at 5. |

**`links`** (a role of `Reading`), in UTF-16 positions of `bodyText`, in order; the core gives at most 200:

| Role | Type | Meaning |
| --- | --- | --- |
| `start`, `length` | `int` | |
| `url` | `QString` | |

**The page's view** (`htmlView`, in the application `Component { MailBodyView {} }`, §7.2): an item with the
properties `page`, `paper` and `zoom` as above, whose `implicitHeight` is the height of its page, and the signals
`linkActivated(url)` and `linkPointed(url)`, handed on to `openLink` and `pointAtLink`. The pane scrolls, the
page does not, but for a page higher than the window: it says `scrolls`, and the pane's keys scroll it with
`scrollPage(distance)` (false at its end) once it fills the pane, so the message is read as one. While its
`bodyState` is `failed`, what it says stands on the pane and not on paper. For the views that come and go (below) it
has `place` (how far it is scrolled in itself), `inUse` (the keyboard or a selection is in it), `starved` with `feed()`,
and `close()`, which gives its room back before it is destroyed.

**`BodyText`** (`app/src/bridge/body_text.rs`, `app/shims/body_text.cpp`): a QML singleton with one
invokable, `style`, that gives the document of a plain-text body its line height, quote indents, the colours
of quotes and links, and each paragraph its own direction. QML cannot do this without turning the text into
markup, which is never done with a message's words. `styleTitle` gives the subject its lines, at least so
high: it is a `TextEdit` too (`ReadingSubject`), because only that says where a word stands, which the marks of a
search need. `tests/body_text.rs` runs the real one; the QML tests
have a stand-in that records what it was asked.

**Slots.** `ReadingPane.replySlot` (a component, empty until M5) is the reply written above the messages: as
wide as they are and as high as its `implicitHeight`; while it has the focus the pane leaves its keys alone.
`ReadingPane.menuSlot` holds menus a window of its own brings (the main window's are in `ActionsHost`);
`ReadingPane.toolbar.buttonOf(command)` is the button to open one under.

**The views of a long conversation.** Every unread message of a conversation is open, up to 100, and each HTML
one would have a live view: a process of its own with all it shows. So there are only those on screen and the
four nearest (`viewsAhead`), less than a screen away; one goes when it is two screens away or when nearer ones take its
place. `ReadingPane` decides it with every quarter of a screen and whenever the messages are placed
(`buildViews`), `ReadingHtml` (`live`) builds and lets go.

- *What stays.* The place keeps the height the page had, and the next view goes on where this one was scrolled to.
  Zoom, "Show once" and the marks of a search are the core's and come back with it. A view with the keyboard or with
  selected text is not let go. A view that comes back loads its page as the first time, with bars in its
  place if it is reached before it is drawn.
- *No jumps.* The message at the top edge is held where it is while others above it change their height; when
  it is not drawn yet, the one after it is. After End, the end stays the end until something else is scrolled to.
- *Pictures.* Messages of one line stand on a screen by the dozen, so the views there are share 256 million pixels
  (`SharedRoom`, one for each showing): two messages as full as one may be. A message whose own pictures do not fit is
  shown without them (its policy leaves out `data:`, its parts are refused), a remote picture is left out. That view is
  `starved`: the views that are not on screen are let go for it, and it is loaded again once (`feed`). What still lacks
  pictures says so in the bar (`picturesMissing`); its "Show them" lets go of the other views until this one is
  drawn (`favour`), and they come back without what has no room now. A message that has too many itself (`PictureRoom`, 1000 remote
  ones) says it without a button. The view tells `Reading` by the name of its page (`hub::pictures_missing`), which keeps it while the view is gone, and
  the core what never came to the page (`HtmlBody.parts_left_out`, `Report.data_left_out`). Honest mail does not come near it.
- *Remote pictures are asked for once in a showing* (`Kept`), whatever comes of it: up to 64 MB of them are kept, one that is not
  there is remembered as missing, and one that is on its way when its view goes comes all the same, for the view that is back.
  Otherwise the sender would be told of the scrolling, and offline they would be lost. What is beyond the 64 MB is shown
  once; a view that comes back without it has the bar and its button too, and only that fetches it again.
- *Measured* on 2026-12-23 (debug build, X11 in KWin, 1400 × 900; all processes together, proportional set size,
  of which my-mail alone is about 300 MB):

  | Conversation | Before | After |
  | --- | --- | --- |
  | 12 messages of 45 KB with 128 million pixels each | peak 6.3 GB, 12 views | peak 1.5 GB, 4 or 5 views |
  | 100 ordinary HTML messages | 1.5 GB, 100 views | peak 0.65 GB, 4 to 6 views (their processes end a moment later) |
  | 150 turns of the wheel through the 100, time of a frame | median 24 ms, 95 % under 100 ms, longest 172 ms | median 16 ms, 95 % under 19 ms, longest 24 ms |

### 9.6 Actions, undo and the palette (M4)

Written on 2026-12-22 from the approved boards (M4Actions, M4Pickers, M4Palette) before the code; the types
are in `crates/core/src/mail/actions.rs` (what is sent and told), `crates/core/src/commands.rs` (the command list, what
can run, the menus), `crates/core/src/palette.rs` (ranking) and `crates/core/src/times.rs` (the times snooze and flag offer), re-exported by the core. How the
queue under it works is in §5, "Changes on their way". Everything is
`Command::Mail(MailCommand::Do(ActionCommand))` and `Event::Mail(MailEvent::Did(ActionEvent))`.

**Which messages.** The interface never sends 100 000 ids. A `Selection` is one of:

| Selection | Meaning |
| --- | --- |
| `Messages(ids)` | Exactly these messages, wherever they are. |
| `Rows{list, rows, messages, up_to}` | In the open list: `rows` are rows, named by their message; in a list of conversations each stands for the messages its row counts (its folder, the list's filter and tab). `messages` are single messages picked inside expanded conversations. |
| `AllBut{list, rows, messages, up_to}` | Everything the open list holds ("Select all 214", `Ctrl+A`), without these rows and messages. |

`up_to` is the `SelectionFacts::up_to` last heard (`None` before): messages that came in after it are not
touched, so mail the user has not seen is never archived or deleted by a selection made before it came. A list that is not the open one selects nothing.

| Command | Meaning |
| --- | --- |
| `DescribeSelection{request, selection}` | Answered with `Selection`. Ask when the selection changes, and again after `ListChanged` while several are selected. |
| `NameMessages{request, selection}` | Answered with `MessagesNamed { request, messages }`, to drag them out of my-mail (`ReadingCommand::DragOut`): none when they are more than 100, when one is only on this computer, or when the list is not open. |
| `Act{selection, action}` | Does a `MailAction` (below): at once here, then on the server. Answered with `Done`, `Ask` or `Failed`, or nothing when it changes nothing. |
| `Undo{step}` | Takes back the step, or with `None` the newest one (`Ctrl+Z`). Answered with `Undone`; nothing happens when the step is not in the history any more. |
| `TryAgain{failure}` | Does again what a `Failed` could not. |
| `Answer{question, yes}` | The answer to an `Ask`. Without one nothing is deleted. A newer `Ask` replaces it. |
| `AlwaysForSender{step}` | The toast's "Always for this sender", after a move to Focused or Other. It joins that step: its Undo takes both back. |
| `MarkAllRead{scope}` | A folder or a favourite. |
| `MarkAccountRead{account}` | Every folder of an account, in one step. |
| `EmptyFolder{folder}` | Asks first in Deleted Items and Junk Email (and folders in Deleted Items); elsewhere it moves everything to Deleted Items, with Undo. |
| `CreateFolder{request, account, parent, name, then_move}` | `parent` `None` is the top. `then_move`: a selection to move into it in the same step ("Create and move"). Answered with `FolderAnswer`. |
| `RenameFolder{request, folder, name}` | Answered with `FolderAnswer`. |
| `MoveFolder{request, folder, parent}` | Answered with `FolderAnswer`. |
| `DeleteFolder{folder}` | To Deleted Items, with Undo; inside Deleted Items it asks and deletes for good. |
| `CreateCategory{request, account, name, colour, add_to}` | `add_to`: a selection that gets it in the same step ("Create and add"). Answered with `CategoryAnswer`. |
| `RecolourCategory{account, name, colour}`, `DeleteCategory{account, name}` | Answered with `Categories`; both can be undone. |

| `MailAction` | Meaning |
| --- | --- |
| `Read(bool)` | |
| `Flag(FlagChange)` | `Set` (no date; `Insert`), `Until(FlagDates)`, `Clear`, `Complete`. |
| `Categories{add, remove}` | Names; only these change, the others stay as they are. |
| `MoveTo(FolderId)` | A folder of the message's own account; messages of another account are left alone and counted in `Failed`. |
| `Archive`, `Delete` | To the Archive folder (made when the mailbox has none) and Deleted Items. `Delete` inside Deleted Items is `DeleteForever`. |
| `DeleteForever` | Asks first. |
| `Junk`, `NotJunk` | Moves to Junk Email and back to the Inbox; nothing is reported to Microsoft. |
| `Focus(Classification)` | Move to Focused or Other. |
| `Snooze(Timestamp)`, `Unsnooze` | Also changes the time of a snoozed message. |

| Event | Meaning |
| --- | --- |
| `Selection(SelectionAnswer)` | `request` and `SelectionFacts`: `messages`, `unread`, `flagged`; `folder` and `account` when all are in one; `subject`, `flag_dates` and `snoozed_until` when it is one message; `categories` with how many have each; `focused`, `other`; `snoozed`; `up_to`. |
| `Done(ActionDone)` | `step`, what it was (`ActionKind`, with a folder's name, a time or categories), `messages`, `subject` when it was one. `toast` is false for reading and flagging a single message. `undo` is false for what cannot be taken back. `always_for`: the toast offers "Always for this sender". |
| `Undone(ActionUndone)` | `kind`, `messages`, `back_in`: the folder they are back in when it is one ("12 messages are back in Inbox"). |
| `Failed(ActionFailed)` | `failure`, `kind`, `failed` of `messages`, `subject` when it was one, `back_in`, `reason` (`FailureReason`), `try_again`, `details`. The messages are back as the server has them. |
| `NotDone{details}` | The mail database refused (disk full): nothing was changed. |
| `Ask(Question)` | `question`, `kind` (`Messages`, `Empty{folder}`, `Folder{folder}`), `messages`: exactly that many are deleted when the answer is yes, whatever came in meanwhile. |
| `FolderAnswer{request, result}` | `Ok(FolderId)`, or a `FolderProblem`: `NameTaken`, `NoName`, `NameTooLong`, `Standard` (a folder of the mailbox's own), `InsideItself`, `Gone`, `Storage{details}`. The field stays open with it. |
| `CategoryAnswer{request, result}` | `Ok(())`, or `NameTaken`, `NoName`, `NameTooLong`, `Gone`, `Storage{details}`. |
| `Categories(AccountCategories)` | An account's list: `name`, `colour` (`None` or 0 to 24, Outlook's presets), `messages` that have it here. Sent at the start and when it changes. |
| `Waiting(WaitingChanges)` | For all accounts together: `changes` not on the server yet ("3 changes waiting"), counted as the user made them. |
| `WaitsLong(Vec<LongWait>)` | What has waited for more than a day, by accounts: `account`, `changes` (in mail, calendars and contacts; without what can still be undone, needs the user or is of an import) and `since`. Looked at once a minute and with every change; told when it is another. |
| `History(UndoHistory)` | The newest step that can be undone (`step`, `kind`, `messages`), or none ("Nothing to undo yet"). |

- **What rows and folders say besides.** `MessageSummary` has `categories`, `flag_dates`, `snoozed_until`
  (in the Snoozed folder) and `woken_at` (it came back; `listed_at()` is the time it stands at in the list).
  `AccountFolders::snoozed` is the account's Snoozed folder, and `recent` the folders last moved to.
- **The history** has 20 steps of this run, single and bulk. Undo changes only what still is as the step
  left it: a message that was moved elsewhere since stays there, and a created folder stays when it may
  have been there before or something is in it. A step whose undo fails is `Failed` like
  any other.
- **Failures come once per step**, when nothing of it is on its way any more, so "2 of 12" is the final
  number. No connection, throttling and a sign-in that has to be renewed are not failures: the change
  waits.
- **A snoozed message that comes back** is told of by a notification like new mail (§9.9).

**The commands** (`commands`). `COMMANDS` is the one list of them: `id` (`CommandId`, whose `id()` is the text used
as `commandId` in §9.3), `name`, `keys` (the first is shown), `group`, `on` (messages, folder, window), `icon`, and `words`,
other words that find it ("trash" for Delete).

- `availability(id, &Situation)` is `Ok`, or an `Unavailable` whose `Display` is the reason as drawn ("Select a message
  first"). Menus leave such commands out; the palette shows them last, grey, with the reason. `Situation` is plain
  data the bridge fills from the events above: the selection's facts, the folder in focus or open, the list,
  whether it has tabs, whether there is something to undo, whether every account waits for a sign-in.
- `label(id, &Situation)` is its name now: "Archive 12 messages", "Clear flag", "Empty Junk Email…".
- `message_menu`, `more_menu`, `several_actions` and `folder_menu` are the lines of DESIGN §3.12, in groups, each with
  text, keys, icon and whether it is `destructive`. Their `offered` says which commands the interface has, so
  nothing dead is listed. `main_menu` is the window's own menu (DESIGN §3.1): there an entry that can't be used now
  stays, and rests (`available`).
- `shortcuts()` is the shortcut list (DESIGN §3.14), `message_window_shortcuts()` that of the window of a single message, and
  `find_shortcuts(groups, text)` searches either. `PLACE_KEYS` has the keys of the calendar, the contacts and the rules, which are no commands, and
  `with_first(groups, place)` puts those of the place that is shown first. `in_message_window(id)` says which commands that window has; `Palette::in_message_window()`
  is the palette there.

**The palette** (`palette`) is plain Rust without a task or I/O, called on Qt's thread while the user types.
`Places::new(accounts, trees, settings)` takes the accounts' names, the trees of `Folders` and the settings that can be
gone to. `Palette::new(situation, places, recents, offered)`; `search(query, limit)` answers `Vec<Hit>`, best first: `target`
(`Command`, `GoToFolder`, `MoveToFolder`, `GoToLabel`, `MoveToLabel`, `EmptyFolder`, `GoToAccount`, `Setting`, or `SearchMail` when nothing matches),
`heading` ("Recent", "For this message"), `name`, `marks` (byte ranges of the name; Qt counts UTF-16), `also` (the
other word that matched), `place`, `keys`, `icon`, `unavailable`. Every word typed has to be found; the start of the name
counts more than the start of a word, that more than another word, then the middle of a word (from three
letters) and the place; what was used lately wins among equals. `Recents::used(target)` remembers. The folder picker is
`Places::pick(account, without, query, limit)`: "Recent" and the tree, or the matches; the labels after them are `pick_labels`.

**Labels** (DESIGN §3.36). Whether an account has categories or labels is `AccountCategories::tags`, told with them from the start and again when it
changes; nothing goes by the kind of the account. `label_tree::nest` makes the tree from the names: "Travel/Norway" lies in "Travel" when that is there, and
otherwise keeps its whole name one level up. `MailAction::MoveToLabel` puts the label on and takes the Inbox, Snoozed, Spam and the bin off as one step, called
`ActionKind::Label` when something left one of them, with their names for the toast, and `Categories` when nothing did. A message of an account without
labels is refused (`OtherAccount`). `ActionDone`, `ActionUndone` and `ActionFailed` say the account, so a toast
finds the word. In a label's own list only the bin, spam and taking off that label take a message out, so only then the next one is selected.

**The folder pane's menus.** `pane_menu(&PaneRow, offered)` has the lines of every row: All inboxes, Flagged and Drafts, a
favourite, a folder, an account, and the space under them. A `PaneLine` that is not `available` is shown and rests;
the lines that are the pane's own (`pane::OPEN`, `MOVE_UP`…) are no commands. `takes_drop` says whether what is dragged can
go to a folder. The words of the questions, of a drag and of the 25 colours are in `words.rs`.

**The times** (`times`): `snooze_choices(now, &zone)` gives Later today (13:00, or 18:00 from noon on), Tomorrow, This weekend
and Next week at 08:00, `flag_choices(today)` Today, Tomorrow, This week (Friday) and Next week (Monday), each
moment once and only what makes sense. `at(day, hour, minute, now, &zone)` is the moment picked, `None` for one gone
by; `local`, `today`, `month`, `plus_months`, `parse_time` and `USUAL_TIMES` are the calendar's arithmetic.

**The interface's objects** (`app/src/bridge/`), all singletons, each a thin QObject over a tested `*_view.rs`. What they share is
one plain value on Qt's thread, `acting.rs`: the selection and what is known of it, the folder in focus, the
history, the categories, what was used last. The events change it, and `Commands`, `Actions` and `CategoryPicker` are written again
from it. A command from a key, a menu, a button or the palette ends in one place, `commands.rs`. When a search result is read,
it is what commands act on until the search is over.

**`Actions`** (`QObject`): the selection, the menus, the question and the folder's name.

| Member | Kind | Meaning |
| --- | --- | --- |
| `selecting`, `everything` | `bool` properties | The boxes show; all of the list is selected. |
| `count` | `int` property | How many messages are being selected; 0 when the boxes do not show. |
| `selectedText`, `selectAllText` | `QString` properties | "12 selected", "Select all 214"; the second is empty when all are. |
| `severalText`, `severalNote`, `severalActions` | `QString`s and an array | The reading pane for several: `command`, `text`, `keys`, `icon` of each button. |
| `asking`, `questionTitle`, `questionText`, `questionAction` | `bool` and `QString` properties | The question before something final. |
| `editRow`, `editText`, `editProblem` | `int` and `QString` properties | The row of `Folders` whose name is typed (-1: none), what stands there first, why the last one was refused. |
| `notes`, `removeCategory(name)` | an object, invokable | Over the message that is read: `junk`, `flag` ("Flagged · due Friday 18 December"), `snooze` ("Back in Inbox tomorrow at 08:00"), `categories` (`name`, `colour`) and `labels`: they are called labels. |
| `dragText` | `QString` property | The label of a drag no folder takes. |
| `messageEntries()`, `mainEntries()`, `moreEntries()`, `folderEntries(row)`, `quickActions(row)` | invokables, arrays | Lines: `group`, `command`, `text`, `keys`, `icon`, `destructive`, `available`, `on`. Row -1 is the space under the folders. |
| `runOnRow(command, row)`, `runOnFolder(command, row)` | invokables | To this row, whatever is selected. |
| `setSelecting(on)`, `toggleRow(row)`, `extendTo(row)`, `selectAll()`, `clearSelection()` | invokables | |
| `answer(yes)` | invokable | |
| `acceptEdit(name)`, `cancelEdit()` | invokables | |
| `dragFiles` | `QStringList` property | The addresses of the files of what is dragged (`drag_out.rs`), empty until every one of them is there. |
| `endDrag(went)` | invokable | `out`: another program took the files, which then stay for a day; `outside`: they were let go outside before they were there, and a failure is said; empty: anything else. |
| `beginDrag()`, `canDrop(row)`, `dropText(row)`, `dropMarks(row)`, `dropOn(row)` | invokables | Rows of `Folders`. |
| `accountRequested(command, accountId)` | signal | `automatic-replies`, `sign-in-again` or `account-settings`: the window does it. |
| `takenBack()` | signal | An action was undone or refused: a list that had become empty takes the keyboard again with its rows. |

**`FolderPicker`** (`QAbstractListModel`; roles `heading`, `name`, `marks`, `place`, `depth`, `spokenName`, `label`, `colour`): "Move to…" (`open("move")`),
"Go to folder…" (`open("go-to")`), both with an account's labels after its folders ("Move to…" only when what is selected is of one account), and "Choose a folder" for a rule (`open("choose")`: the folders of the rule's account, and what is chosen goes to
`RuleEditor`, no message moves); `page` is the list, the new folder or where it goes. `choose(row)`, `create(name)` and `finished()`.

**`CategoryPicker`** (`QAbstractListModel`; roles `name`, `colour`, `box`, `countText`, `marks`, `messagesText`, `spokenName`, `note`): the categories of the selection
(`open()`, `toggle(row)`) and of the mailbox (`manage()`, `recolour(row, colour)`, `deleteCategory(row)`). `labels` says that they are called labels, `outlook` that they are the categories Outlook shows too. A new label can go
into another one: `newPlace` is where it goes, `places` (rows as `AccountPage.labels`) and `placesEmpty` are the choice, `findPlace(text)` and `choosePlace(row)` make it.

**`TimeChoices`** (`QObject`): `open("flag")` or `open("snooze")`; the short choices, then the month and the time (`page`).

**`MeetingProposal`** (`QObject`): "Propose a new time" (DESIGN §3.13). It has `TimeChoices`' month and time (`monthTitle` to `ready`), `answer` (`tentative`
or `declined`, `setAnswer(answer)`), `note` (`setNote(note)`), and `availability` with `availabilityText` as on the invitation, for the chosen time. The calendar is
asked once for each month (`ReadingCommand::QueryCalendar`, from now on; `Availability::among` finds what overlaps), not for each day the keyboard passes. A
`Reading` opens it with the meeting; `confirm()` gives what was chosen back to the `Reading` in front, which sends it as an answer with 10 s of Undo, then `finished()`.
In the calendar (2026-12-25) `EventDetails` opens it, or `CalendarQuestion` after a drop that the core answered with `CalendarEvent::CanPropose`. `requested()` then says
that it is ready, and the panel of its `owner` opens: `calendar`, or the event's window by its name (`event-2`); empty for a message. `row` is the piece of the calendar it
stands at, -1 for the chosen one. What else is then comes from `CalendarCommand::QueryBusy`, answered with `Busy`; what was chosen goes as `Act::Answer` through
`CalendarQuestion`, with its questions, its toast and its Undo.

**`MessageSource`** (`QObject`): "View source" and "Save as file…" of the message that is read. `state` (`loading`, `shown`, `failed`, or empty
while no source is open), `text` (plain text, never markup), `note` (when it is only the beginning), `problem`, `tryAgain()`, `close()`. The source is asked for
with `ReadingCommand::QuerySource`, which reads at most 256 KiB and ends the download there; what could not be seen in it (control characters,
characters without width, those that turn the order of text around, bytes that are no UTF-8) is U+FFFD. It is neither stored nor logged, and closing drops it. A file goes
through the portal's file chooser and `SaveMessage { message, to }`, whole or not at all, like an attachment (§9.8). `MessageSaved` and `Source` answer.

**Messages dragged out of the window** (2026-12-25, DESIGN §3.43) are files for any other program. From the start of a drag the core fetches them into the
private folder for copies (`ReadingCommand::DragOut`, answered with `DragOut`, ended with `EndDragOut { taken }`), four at a time, all or none, under the names saved
mail has (§9.16). Once all are there the drag becomes the system's own (`Drag.startDrag` of Qt Quick, copying only), inside of the window too, as another window may lie
over ours; until then it stays my-mail's and nothing leaves. So nobody gets a part of them without being told. Over our own folders (`FilesDrop`) they stay
messages, and move. The other way, for the keyboard, is "Save as file…".

**`CommandPalette`** (`QAbstractListModel`; roles `heading`, `icon`, `name`, `marks`, `detail`, `keys`, `available`, `spokenName`): `search(text)`, `moveMark(step)`, `run(row)`,
`back()`. `settingRequested(setting)`: the settings are to be shown there.

**`Shortcuts`** (`QObject`): §9.13.

`marks` are `start+length` pairs in UTF-16 units.

### 9.7 Writing and sending (M5)

Written on 2026-12-22 from the approved boards (M5Compose, M5Sending; DESIGN §3.2, §3.8, §3.9). The
stand-ins in `app/qml/tests/mock/` have exactly this, `tests/qml.rs`
(`the_writing_contract_is_kept`) compares these tables with them and with the views that draw the rows, and
`tst_Compose`, `tst_Outbox` and `tst_SettingsWriting` define the behaviour the bridge keeps;
`the_stand_ins_match_the_real_objects` compares the stand-ins with the real objects too.

**The bridge.** The objects of a draft hold nothing of their own: all of them, and `Compose`, read one
value on Qt's thread, the desk (`app/src/bridge/writing_desk.rs`). It knows every mail that is written, what
the core said of it, what the user changed that the core has not answered yet (that counts at once: an answer
to an older state never undoes it), and where it is shown. Two rules keep what is written: a mail that is
about to leave the screen is asked for its texts first (`settleWanted`), and everything that depends on them
comes after. A reply is written above what is read and stays with that: while another message is read it is
hidden, not closed, unless nothing was written in it. The main window is closed only when the replies in it
are kept (`leave`, `left`); windows of their own stay open, and quitting keeps them all without asking.

`Compose`, `Outbox` and `Writing` are singletons. The others are QML elements, one set for each open draft,
bound to it by their `draftId`; the views take a set as `ComposeParts`:

```qml
Component {
    id: parts
    ComposeParts {
        id: set
        required property string draftId
        draft: Draft { draftId: set.draftId }
        to: Recipients { draftId: set.draftId; field: "to" }
        cc: Recipients { draftId: set.draftId; field: "cc" }
        bcc: Recipients { draftId: set.draftId; field: "bcc" }
        suggestions: Suggestions { draftId: set.draftId }
        files: DraftFiles { draftId: set.draftId }
    }
}
ComposeWindows { compose: Compose; partsOf: (id, owner) => parts.createObject(owner, { draftId: id }) }
```

What is checked, saved and sent, and every sentence shown, is decided in Rust (§8). Invokables given a row
that does not exist do nothing. Names, addresses and file names are untrusted, as in §9.5.

**`Compose`** (`QAbstractListModel`): a row for each draft with a window of its own. Rows are inserted and
removed one by one, never reset: a reset would close every window. New mail, Reply, Reply all, Forward and
opening a draft are commands (§9.3).

| Role | Type | Meaning |
| --- | --- | --- |
| `draftId` | `QString` | |

| Member | Kind | Meaning |
| --- | --- | --- |
| `inlineDraft` | `QString` property | The reply written in the reading pane, empty for none. |
| `raiseRequested(draftId)` | signal | It is written already, or just now in the reading pane: it gets the keyboard, a window comes to the front. |
| `leave()`, `left()` | invokable (`bool`), signal | The main window is to close: true when no reply is written in it. Otherwise the replies are kept and closed first, and `left` says that it may close. |

**`Draft`** (`QObject`): one mail being written.

| Member | Kind | Meaning |
| --- | --- | --- |
| `draftId` | `QString` property, set by QML | |
| `kind` | `QString` property | `new`, `reply` or `forward`. |
| `subject`, `setSubject(text)` | `QString` property, invokable | |
| `accountNames`, `accountAddresses`, `account`, `setAccount(index)` | `QStringList` properties, `int` property, invokable | Whom it can be from: "Work · Microsoft 365" and the address. |
| `signatureNames`, `signature`, `setSignature(index)` | `QStringList` property, `int` property, invokable | -1 is no signature. Changing the account changes it when the user did not choose one. |
| `ccShown`, `bccShown`, `showField(field)` | `bool` properties, invokable | `cc` or `bcc`. |
| `hasSignature`, `hasQuote`, `quoteShown`, `setQuoteShown(shown)`, `quoteIntro` | `bool` properties, invokable, `QString` property | "On Tuesday, Tom Becker wrote:". |
| `bodyHtml`, `signatureHtml`, `quoteHtml` | `QString` properties | What the three editors start with: `Fragment::for_editor`, never anything else. |
| `contentReplaced(part)` | signal | `body`, `signature` or `quote` is to be read again. Never while the user's own changes to it are not saved. |
| `contentWanted()` | signal | The core wants the text (2 s after the last `edited`): the view answers with `setContent`. |
| `settleWanted()` | signal | The mail is about to leave the screen: the view hands over everything at once, the subject and what is typed in the recipient fields too. |
| `held` | `bool` property | The last words were taken: the mail is being sent, closed or discarded, and the text is read-only until that is done or taken back. |
| `setContent(body, signature, quote)` | invokable | The three texts as Qt writes them; the core reads them with `Fragment::from_editor`. Also called before `send`, `save`, `close`, `popOut` and `answerAsk(true)`. |
| `edited(part)` | invokable | The user changed this text: `body`, `signature` or `quote`. A signature or a quote that was not changed is not read back from the editor. |
| `mentionFound(words)` | signal | The words that speak of a file while there is none ("attached"), to be underlined; empty for none. |
| `saveState`, `saveText`, `saveShort` | `QString` properties | `saving`, `saved`, `local`, `warning` or `error`, the sentence and its short form ("Saved 09:51"). |
| `problemField`, `problemText` | `QString` properties | What stops the sending: the field to go to and the sentence under it. |
| `askKind`, `askText`, `askAction`, `answerAsk(anyway)` | `QString` properties, invokable | A question above the text: `files`, `subject`, `both` or `people`, its words and its button; or what stops the sending and is no field: `file` (one could not be uploaded; "Remove the file"), `address` (the server is known not to take it, which is told while one writes; "Remove the address") and `stopped` (no button). Only the first three can be sent anyway. `answerAsk(false)` does what the button says, except for `subject`, where the view goes to the field; `true` sends as it is. |
| `askWanted()` | signal | Send stopped at what `askKind` says already (`address`): the bar gets the keyboard. |
| `hiddenBar` | `var` property | The bar about people in Bcc of an attached message (DESIGN §3.6): `lead`, `before`, `who`, `after`, `text`, and the words of its buttons `take`, `leave`, `remove`. |
| `hiddenPeople` | `var` property | Who they are, by file, once they were asked for: `title` and the people. |
| `hiddenWanted()` | signal | Send stopped there: the bar gets the keyboard. |
| `hiddenPeopleWanted()` | signal | `hiddenPeople` has them now, as was asked. |
| `actOnHidden(act)` | invokable | One of the bar's buttons. |
| `attachFiles()`, `choosePicture()` | invokables | Through the portal's file chooser. |
| `attachUrls(urls, inText)` | invokable | Files that were dropped; with `inText`, pictures for the text. |
| `takeClipboard(primary)` | invokable | Files or a picture on the clipboard: attached, or put in the text. |
| `textMissing`, `quoteMissing`, `pastedInPart(part)` | `QString` properties, invokable | What stands above the text or the quote when a part of it is missing, beside a folded quote when it goes out like that; only the words of what was pasted came. |
| `pictureReady(name, bytes, place)` | signal | A picture for the text, checked by `my-mail-pictures`, under the name the text calls it by (`image://compose/part/<content id>`, §9.12); `place` puts it at the cursor. Sent for the pictures of `bodyHtml` too. |
| `attachPicture(name)` | invokable | A picture taken out of the text goes as a file. |
| `openLink(target)` | invokable | As in §9.5. |
| `send()`, `save()`, `discard()`, `popOut()` | invokables | `popOut` moves the reply to a window. |
| `close()`, `closeQuestion`, `answerClose(lose)` | invokable, `QString` property, invokable | Keeps the draft and takes its row away. When it can be kept nowhere `closeQuestion` says what is lost and the window stays. |

**`Recipients`** (`QAbstractListModel`): one field of a draft (`RecipientList`).

| Role | Type | Meaning |
| --- | --- | --- |
| `name`, `address` | `QString` | |
| `invalid` | `bool` | It is no address. |
| `spokenName` | `QString` | |
| `readable` | `QString` | The sign of whether this person can read the mail, when it is to be encrypted: `lock`, `warning`, or nothing while that isn't known. Of a group: `warning` when one of them can't, `lock` when all can. |
| `isGroup` | `bool` | A group of the contacts, one chip (DESIGN §3.38): its `name` is "Platform team · 11", it has no address and isn't edited but has a menu. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `draftId`, `field` | `QString` properties, set by QML | |
| `count` | `int` property | How many there are: none, and writing starts in "To". |
| `typed(text)` | invokable, `QString` | Takes the complete entries out of what is typed or pasted and returns what is left. |
| `commit(text)` | invokable | Takes all of it. |
| `removeRow(row)`, `takeBack(row)` | invokables | `takeBack` returns the entry as text, to be edited. |
| `openMenu(row)`, `menu`, `runMenu(command)` | invokables, `var` property | What can be done with the group of a row: `{ command, text, keys, icon, destructive, group, available }`. `runMenu` finds the group again by its number, wherever its chip is by then. |
| `peopleRequested()` | signal | "Show the 11 people" and "Leave somebody out…": `ChipPeople` has them now. |

**`ChipPeople`** (`QAbstractListModel`): who is in the chip of a group, to be seen or to be left out. It has the members of `GroupPeople` (§9.15), so
that one panel shows both.

| Role | Type | Meaning |
| --- | --- | --- |
| `name`, `secondLine`, `initials`, `marks`, `secondMarks`, `spokenName` | `QString` | As in `GroupPeople`; nothing is looked for here, so nothing is marked. |
| `box` | `QString` | `on` for whoever gets the mail. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `draftId` | `QString` property, set by QML | |
| `title`, `boxes`, `canSearch`, `emptyText`, `backText` | properties | "The 11 people in Platform team", or "Who in Platform team gets it" with boxes. |
| `markedRow`, `markedText`, `moveMark(step)`, `search(text)`, `toggle(row)` | properties, invokables | |
| `actText`, `act()`, `finished()`, `close()` | property, invokables, signal | "Leave 2 people out" or "Write to everybody"; empty while nothing is different, or while nobody would be left. |

**`Suggestions`** (`QAbstractListModel`): whom to write to (`whom_view.rs`, which `EventSuggestions` has too). Contacts and groups, by how often and
how lately one wrote to them, then people only known from mail, at most six; then those a directory found, and under them a line for each organisation.

| Role | Type | Meaning |
| --- | --- | --- |
| `name`, `address`, `initials` | `QString` | |
| `nameMarks`, `addressMarks` | `QString` | What matched, `start+length` pairs, as in §9.6. |
| `kind` | `QString` | `person`, `group` (its second line is "Group · 11 people · Work"), `directory-person`, and the lines of a directory: `ask-directory`, which can be chosen, `searching` and `nobody`, which are only read. |
| `trailing` | `QString` | The company of somebody from its directory; "Try again" after a search that failed. |
| `key`, `company` | `QString` | Which row it is, however it changes, and whose directory a line is about or somebody was found in: by them the mark stays where the user put it. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `draftId` | `QString` property, set by QML | |
| `search(field, text)`, `clear()` | invokables | On this computer. What is typed goes to no directory. |
| `accept(row)` | invokable | Adds the person or the group to the field that asked. On `ask-directory` the directory is asked, after its permission in the browser when that is missing. An answer to what was typed before isn't shown, and what is typed while the browser asks goes to no directory: its line comes back with it. |

**`DraftFiles`** (`QAbstractListModel`): the files of a draft.

| Role | Type | Meaning |
| --- | --- | --- |
| `name` | `QString` | |
| `note`, `shortNote` | `QString` | "18.4 MB · uploading, 62%", and where there is little room "uploading, 62%". |
| `status` | `QString` | `ready`, `uploading`, `failed` (can be tried again) or `refused` (too large). |
| `progress` | `real` | 0 to 1. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `draftId` | `QString` property, set by QML | |
| `count` | `int` property | The cards are shown while there are any. |
| `problems` | `QString` property | What was wrong with files when the draft was opened, for screen readers; empty for nothing. |
| `announcement(text)` | signal | For screen readers: a file came, or one failed. |
| `removeRow(row)`, `tryAgain(row)` | invokables | Removing one that is uploading stops it. |

**`Outbox`** (`QAbstractListModel`): what waits to go out, for all accounts, those that need the user first.

| Role | Type | Meaning |
| --- | --- | --- |
| `section` | `QString` | "Needs you" or "Goes by itself". |
| `person`, `initials`, `subject`, `time` | `QString` | `person`: "Sam Lee, 2 more". |
| `kind`, `stateText` | `QString` | `unsure`, `failed`, `sign-in`, `offline`, `files` or `waiting`, and its words. |
| `spokenName` | `QString` | |

| Member | Kind | Meaning |
| --- | --- | --- |
| `shown`, `open()` | `bool` property, invokable | The outbox stands in the list's place; its row in the folder pane and the status bar open it. Opening a folder, or the last message going out, ends it. |
| `countText` | `QString` property | "4 messages". |
| `currentRow`, `selectRow(row)` | `int` property, invokable | -1 for none. The members below are of the current row. |
| `openRow(row)` | invokable | Selects it and, without the reading pane, opens it in the list's place (§9.3, `MainView.messageOpened`). |
| `kind`, `subject`, `sender`, `address`, `initials`, `recipients`, `bodyText` | `QString` properties | `recipients`: "to Sam Lee · Today 09:51". `bodyText` is the plain text it is sent with. |
| `problemTitle`, `problemText`, `progress` | `QString`, `QString`, `real` properties | The card; `progress` is -1 for none. |
| `actions`, `actionTexts` | `QStringList` properties | What can be done about it (`look`, `again`, `sent`, `edit`, `sign-in`, `without-file`, `unlock`, `bring-in`, `settings`), the best first, and the buttons' words. |
| `asksPassphrase`, `unlocking`, `passphrasePiece`, `passphraseProblem`, `unlock(passphrase, kept)` | `bool` and `QString` properties, invokable | The message waits for our key: its passphrase is asked for in the card, as in §9.13. |
| `canEdit` | `bool` property | "Edit" is offered; not for a mail about a meeting, which nobody wrote. |
| `hasPrimary` | `bool` property | The first of them is advised and stands out; not where looking in Sent may prove nothing (DESIGN §3.35), or where there is only a wait to cut short. |
| `act(action)` | invokable | One of these, `edit` (it is a draft again and opens) or `delete` (with Undo). |
| `announcement(text)` | signal | For screen readers. |

**`Writing`** (`QObject`): Settings → Writing. Everything applies at once.

| Member | Kind | Meaning |
| --- | --- | --- |
| `signatureNames`, `current`, `select(index)` | `QStringList` property, `int` property, invokable | A new signature and a new name are here at once, before the core has written them: what is typed meanwhile goes to the new one, and the core's answer replaces nothing. A change that could not be written down (`SignaturesFailed`, which says which one it was) stays on the page with everything typed, and the toast's "Try again" sends it as it is by then. |
| `open()` | invokable | An editor was made: the pictures of the signatures are sent again. |
| `add()`, `rename(name)`, `removeCurrent()` | invokables | An empty name is not taken. Removing shows Undo. |
| `html`, `contentReplaced()`, `setHtml(text)` | `QString` property, signal, invokable | The current signature, as `bodyHtml` above. |
| `textMissing`, `pastedInPart()` | `QString` property, invokable | As in `Draft`, for the signature on the page. Until a signature that is too long for the editor is changed, all of it stays stored, also when it gets another name. |
| `choosePicture()`, `takeClipboard(primary)`, `pictureReady(name, bytes, place)` | invokables, signal | As in `Draft`. |
| `accountTitles`, `newChoices`, `replyChoices`, `choose(account, replies, signature)` | `QStringList`, `QList<int>`, `QList<int>` properties, invokable | The signature each account starts with, -1 for none. |
| `undoTimes`, `undoTime`, `setUndoTime(index)` | `QStringList` property, `int` property, invokable | |

**`Spelling`** (`QObject`): checks what is written, and the "Spelling" part of Settings → Writing. A question returns
a ticket (0: there is nothing to ask) and its answer comes as a signal; a view that was closed meanwhile never
fetches it, so only the last 64 are kept. Lists of words are flat: start and length of each.

| Member | Kind | Meaning |
| --- | --- | --- |
| `on`, `setOn(on)` | `bool` property, invokable | |
| `languages`, `marked`, `canChoose`, `choose(index)` | `QStringList`, `QList<bool>`, `QList<bool>` properties, invokable | The first row leaves the choice to my-mail; the others are turned on and off. `languages` is empty with no dictionary. |
| `chosenText`, `note`, `warning` | `QString` properties | "Turkish, English (United States)"; where a missing dictionary comes from; that one is damaged. |
| `lookAgain()` | invokable | The page is seen: a dictionary may have been installed. |
| `outdated()` | signal | Other languages, or a word was added, taken away or ignored: everything is to be checked again. |
| `checked(ticket)` | signal | The answer to `check` or `checkLine` is there. |
| `check(document)`, `mark(document, ticket)`, `forget(document)` | invokables | Asks about the paragraphs that changed since the last time, marks what was found, and makes all of them count as changed. |
| `lines(document, typing, top, bottom)` | invokable, `QList<double>` | x, y and width of the line under each marked word in that part of the text; not under the one that ends or is entered at `typing`. |
| `wrongAt(document, position)` | invokable, `QList<int>` | Start and end of the marked word there, empty for none. |
| `paragraph(document, position)`, `paragraphStart(document, position)` | invokables | |
| `replace(document, start, end, word)` | invokable | One step of undo, in the word's own format. |
| `checkLine(text)`, `wrongWords(ticket)` | invokables | The same for a field of plain text, which has no document: it keeps the list itself. |
| `moved(wrong, before, now)`, `written(wrong, typing)`, `misspeltAt(wrong, position)` | invokables | That list after an edit, without the word being typed, and the word at a place. |
| `waves(lines, height, length)` | invokable, `QString` | The lines as an SVG path. |
| `wordAt(text, position)` | invokable, `QString` | As it is looked up; empty where nothing is checked. |
| `suggest(word, paragraph)`, `suggested(ticket, words)` | invokable, signal | |
| `isAdded(word)`, `add(word)`, `remove(word)`, `ignore(word)` | invokables | |

**`Toasts`** gets `kind` (`success`, `offline`, `warning` or empty), `spoken` and `held` (`Toast.qml`) for
sending: the core changes `message` each second without a new `serial`, and takes the toast away itself.

**The editor.** `RichTextArea` is Qt's `TextArea` on a `QTextDocument`, the only element with
`TextEdit.RichText` (`tests/qml.rs` allows that one line in that one file). `Editor` changes the document
(`app/shims/editor.cpp`), because QML reaches neither a cursor's formats, lists and pictures nor the
clipboard's HTML. What is an edit goes by `Editor.revision`: Qt's `textChanged` comes also when a text is only laid
out or highlighted, and an untouched mail would count as written. Qt counts a new highlighting (another theme or accent, a marked word) as a revision too; `Editor::repaint` alone does it, and takes it out of the count. HTML gets into a document in two ways only: `Editor.load`, with what the core made
(`bodyHtml`…), and `Editor.paste`, where the clipboard goes through `Fragment::from_paste` first; keys and
the middle click are taken before Qt's own pasting sees them. What our editor copied keeps its pictures, but
only those the text already has, since any program can write our clipboard format. Nothing in a document can
be fetched: the engine loads only `qrc:` and `image:` (§7), and the pictures are given to the document as
images. A character that is to look other than the one
before it (a format was chosen, a link ends) is typed by `Editor.typeText`, so that one undo takes it back.
Each paragraph has the direction of its own words. The text's look (link colour, the mark under "attached") is painted by a highlighter and is never
in the text, its undo or its HTML.

**The menu.** `EditMenu` is the one menu of every text: `RichTextArea` has it, and `FieldMenu` gives it to a
`TextField` it is put into, with the right button and the keys, so no view builds one. Opening a menu takes the
focus; a field that acts when it is left (recipients become chips, a folder's new name is taken) asks
`FieldMenu.taken` first.

**Spelling** (2026-12-22; on Windows and macOS the system's own checker, §9.17). `crates/spell` reads the Hunspell dictionaries that are on the computer and nothing leaves
it. It has one thread, which reads dictionaries (when something is first written; they are let go after ten minutes
without a question), checks and suggests; Qt's thread only sends it text.
- *The crate* is `spellbook` 0.4 (MPL-2.0, by the developers of the Helix editor), a Rust port of Nuspell without C or
  C++: affixes, compounds, suggestions, Turkish casing. Its README calls it alpha, so what it does is fenced: files are
  limited in size, and a panic in it costs one dictionary or one answer. Hunspell itself
  would have put C++ that reads files from elsewhere into the process. On Turkish it gives the verdicts of the
  `hunspell` program, with one repair: that dictionary has a flag 0, which `spellbook` refuses, so it
  gets another number while it is read.
- *Our own part*: what a word is; Turkish suffixes behind an apostrophe on names of any language
  ("Outlook'ta"); for Turkish, first the words that differ only in ı/i, ş/s, ç/c, ğ/g, ü/u and ö/o, which Hunspell
  ranks behind shorter ones; the suggestions of all languages in one order, the fewest changed letters first; a paragraph in a language that is not on; the user's words
  (`spelling/words.txt` in the data folder, one a line, written atomically, never written over when it is something else).
- *Cost*, on the development machine in a release build: Turkish (36 MB of words) and English are read in about a second and
  hold about 30 MB, 2000 paragraphs are checked in under 15 ms once they are known words, and a suggestion takes
  up to 0.15 s. The menu waits for it (at most 0.6 s), so that its rows do not move under the pointer.
- *Dictionaries* come from the system: `$DICPATH`, `hunspell` in the freedesktop data directories, and the older
  `myspell` folders. Fedora has `hunspell-en`, `hunspell-tr` and so on. The Flatpak runtime
  (`org.freedesktop.Platform`) has English and, for every other language, a link into its Locale
  extension, which leads nowhere unless Flatpak is set to that language (`flatpak config --user --set languages "en;tr"`,
  then `flatpak update`); such links are passed over. None is shipped with my-mail: they would add
  tens of megabytes for each language and grow old.
- *Marks* are kept beside the paragraphs (`QTextBlockUserData`, `app/shims/spelling.cpp`) and drawn over the text by
  `SpellingWaves`, only where it is seen. So they are in neither the text, its undo nor the mail, and a mark moves
  with its word before the next check. Only paragraphs whose words changed are sent to the thread, 0.15 s after the last
  key.

### 9.8 Reading: commands and events

Behind `Reading` (§9.5): `Command::Reading(ReadingCommand)` and `Event::Reading(ReadingEvent)`, from
`crates/core/src/reading/`. The reading hub is a task beside the mail hub. It never waits for the network:
each message's reading, each download and each answer is a task of its own that reports back.

**The bridge's side.** It takes a new `PaneId` for each `Open`; what comes with another one is of an
earlier showing and is dropped. It makes the words ("to you · Today 09:42", "Conflicts with …"), publishes the
pages (§7.2) and never judges a link, a file or a sender itself.

The pages of one showing share the room for pictures (`SharedRoom` in `mail_page.rs`); the bridge makes a new one
with each `Open`, since the views of the showing before may still be there for a moment.

| §9.5 | Command | Event |
| --- | --- | --- |
| the rows, `open`, `unread`, `sender`, `address`, `people`, `subject`, `flagged` | `Open { pane, target }`, `Close`, `SetOpen` | `Shown { messages, folded, total, unread, people, more_people }`: first and whenever one came, went or changed (long conversations: §9.11). `Gone { pane }`: there is nothing to show |
| `nameMismatch` | | `ReadMessage::name_claims` |
| `bodyState`, `bodyText`, `quotes`, `links`, `page`, `paper`, `errorReason`, `errorDetails` | `TryAgain` | `Body { body }`: `Loading`, `Html`, `Text`, `Offline`, `Error(Problem)`, `Gone`; `paper` is `HtmlBody::message.report().wants_paper()`. It can come more than once: a kept body before the new one, a page before its pictures |
| `picturesBlocked`, `showPictures`, `alwaysShowPictures`, `allowedSenders`, `blockPictures` | `ShowPictures`, `AlwaysShowPictures`, `BlockPictures { account, sender }` | `HtmlBody::pictures`; `ReadMessage::pictures_allowed`, `can_always_show_pictures` (without it, "Always for …" is not offered) |
| `attachments` | | `Attachments { files, problem }`, without the pictures shown inside the text |
| `openAttachment`, `saveAttachment`, `saveAllAttachments`, `tryAttachmentAgain` | `OpenAttachment`, `SaveAttachment { to }`, `SaveAllAttachments { folder }`, `CancelAttachment`; trying again is the same command again | `File { file, state }`: `Downloading`, `Opened`, `Saved`, `Cancelled`, `Failed(FileProblem)`; also after the message was left. `SaveAllFailed` |
| `invitation`, `answerInvitation`, `settleAnswer`, `sendAnswerAgain`, `removeFromCalendar`, `takeIntoCalendar`, `tryCalendarAgain`, `showInCalendar` | `AnswerInvitation { answer, propose, comment }`, `AnswerReadably`, `UndoAnswer`, `RemoveFromCalendar`, `QueryCalendar`, `TakeIntoCalendar`, `TryCalendarAgain`; by mail Undo and "Send again" are the mail's (`WritingCommand::TakeMeetingBack`, `SendAgain`) | `Invitation`, `AnswerSent`, `AnswerAsks`, `RemoveFromCalendarFailed`, `Calendar` |
| `protection`, `picturesNever`, `actOnProtection`, `unlockKey`, `tryKey` | `TryKey { part, key }`, `OpenPart`, `LookUp`; the passphrase goes with `KeysCommand::Unlock` (§9.18) | `Protection { protection }`, before the body it is about and again when a key changed; `Body::Closed`; `RemotePictures::Never` |
| `openLink` | `OpenLink { url, confirmed }` | `LinkQuestion { claims }`, `LinkFailed` |
| | `FetchAhead { messages }`: the rows after the open one, at each `Open` | |
| marking as read | | `Seen { message }`: the bridge sends the action (§9.6). It comes when the setting `mark_read` says so, and never with "Only when I mark it" |
| Settings → mail on this computer | `Command::Storage` (§9.11) | `Event::Storage` |

**How the bridge decides** (2026-12-22):

- **What is read** is what the user selected last. When its row goes by itself (moved or deleted elsewhere), the
  list's selection moves on but nothing else is opened, and so marked as read, that nobody chose: the pane says
  what became of the message. A conversation's row always opens the conversation, however many of its messages the
  list has, so it stays the same thing when an answer comes.
- **The old message stays until the new one's `Shown`**, so passing over messages never shows an empty pane.
  What the user does with it meanwhile still names its own showing.
- **Questions, failures and Undo are said in the toast** (§9.2): "This link says X but goes to Y." with "Open
  anyway", "Couldn't open your browser." with "Copy the link", an answer with "Undo", what could not be saved. An
  answer that failed is said wherever the user is by then. Letting the toast go does nothing: a link stays closed.
- **Saving** asks `Command::ChooseFile { request, choice, window }`, the portal's file chooser, one at a time;
  `Event::FileChosen { request, chosen }` brings the path, "cancelled" or "failed" (`FileChoice::Open`, files to attach, brings `Files` with any number of them). The core never saves to a path
  that did not come from there. "Try again" saves to the same place again.
- **Zoom** goes by the browsers' steps, 50 to 200 %, holds for every message and is a setting (`body_zoom`).
- **Long conversations**: only the folded lines within a screen of what is seen are built; the others are empty
  places of the same height. Messages that come above what is being read do not move it. Each of `Shown::folded` is a row of its own
  (`moreText`), known by the time of the oldest message it stands for, so it stays while the newer ones unfold.

`zoom`, `pointAtLink`, `copyAddress` and `copyErrorDetails` are the bridge's own; the folder's counts and "several
selected" come from §9.4.

**Rules, with their reasons** (decided on 2026-12-22):

- **Bodies.** A kept body shows at once. It is current while the message's revision (§6) is the one it was asked
  for at; otherwise the server's follows it. A body whose attachments could not be listed is shown and not
  kept, or it would pass for a message without any. After a failure for want of a connection it is read again
  when the portal says there is one, and every 15 s while nobody says; after a new sign-in too.
- **Signed and encrypted messages** (`crates/core/src/protection/`, DESIGN §3.39) are read from the message as it came, which is kept on
  the disk as it came. What was in an encrypted one, its text, pictures, files and subject, is only in memory, for as long as it is shown; the
  one exception is the subject, which the list and the search have from then on as they have every other (`opened_messages`; decided
  on 2026-12-24). Its words are kept for the search too while the user wants that, which is off at first (`opened_texts`, §9.2).
  **The subject inside is shown for every encrypted message, and for a signed one while its signature is good** (`Opened::subject_beside`, the one rule
  for the pane, the lists and answers; 2026-12-26): a server can change the one outside, and beside a good signature that would be taken for the
  sender's. It is told before the signature is, kept in `opened_messages`, and no list of a server puts the outer one back. When a key is compared
  while the message is open, the subject follows at once. Whether the sender had hidden it is kept beside it (`is_hidden`, migration 53):
  `MessageSummary::hides_subject` says so of a message, and then its subject goes nowhere where others can read it (`subject_outside`): "Encrypted message" stands in the name of a file it is saved, dragged or exported to and in the mail that asks for it
  again, and a rule made from it takes no word of it. None of it gets into the log. A file out of one is written only when the user saves or opens it. Nothing remote is loaded from one, "Always for …" or
  not. A signature is named with the part it covers, and a part that is protected by itself stands in a frame of its own.
- **Fetching ahead** is at most 5 messages, one at a time, and only while nothing the user waits for is on its
  way. All of an account's requests go through one client, shared with the sync, so Microsoft's limit of
  4 at a time holds.
- **Pictures inside the text** are recognised by their bytes. The page waits 700 ms for those that are not kept, so
  that a logo does not make it jump, then shows without them. What is no picture is listed as a file.
- **"Always for Priya"** holds for one exact address in one account: never a name, never a domain. It does not hold,
  and is not offered, in Junk Email (where Exchange puts what fails DMARC), when the sender's name shows another
  address, or when somebody else is the actual sender. A spoofed message that passes all of this can learn that it was read, and no more.
  Tracking pixels never load. "Show once" ends with the showing.
- **Links** open through the portal, `http`, `https` and `mailto` only. One whose words name another place, or that
  is not among the message's links, asks first. In plain text the same sanitiser judges what looks like an address.
- **A conversation** is read whole, whatever the list's filter: with the answers from Sent Items, without drafts,
  junk and deleted messages unless it was opened there. From ten messages on, windows of it are told (§9.11).
- **Attachments.** A file is written beside its place and renamed when it is whole; "Save all" replaces nothing
  ("plan (2).pdf"). To be opened it is copied to `$XDG_CACHE_HOME/my-mail/opened/<random>/` (directories 0700, the
  file 0400) and given to the portal as a file handle. The copies go at the next start, after 24 h, and with the
  account. Programs are never opened: by extension, and by their first bytes (ELF, `MZ`, `#!`, desktop entries,
  Flatpak references) whatever their name says. A download may be 3 times the size named and 16 MiB more, then it ends.
- **Seen** is told when the body is in sight, or 3 s after that where the user chose so (`mark_read`), for an unread message, once in a
  showing. A text that is still loading was not seen, so passing over messages quickly marks only those that were there at once.
- **Answers to invitations** wait 10 s (DESIGN §3.8) and are kept in the database, so they survive a restart and wait
  for a connection; quitting sends them. That one is about to be sent is written before it is. When its outcome is not known (a
  timeout, a crash in between), the calendar is asked and it is **never just sent again**: the organiser would get
  two mails. When the calendar does not tell either, `AnswerProgress::Unknown` says so and the user can answer again.
- **Another time** goes with `tentativelyAccept` or `decline` as `proposedNewTime`, in UTC, always with `sendResponse: true`; Microsoft
  answers 400 without it, or when the event's `allowNewTimeProposals` is false. One rule says where it is offered, for the message and for the
  calendar: `CalendarEvent::takes_proposals` of `my_mail_graph` (a single meeting with times, of somebody else who wants an answer and allows it)
  that is not over yet, and `CalendarAbilities::propose_time` (an account of work or school: Outlook has no proposals for the others). Before it is sent the event is read
  again: when the organiser takes none any more (`NoProposals`) or the time went by (`ProposalPassed`) nothing is sent, also not the answer
  alone. The server does not say what was proposed, so it is kept with the invitation for as long as the answer is the
  same. Somebody's own proposal is `InvitationState::Proposal`, from the `proposedNewTime` of their answer.
- **How an answer ends is said wherever the user is**, after a restart too: the hub tells of every answer that waits
  when it starts, and the reading pane's `Reading` alone keeps the list and shows the toast.
- **The card** is kept with the body, so it shows offline, then without what the calendar has at that time. Only a
  meeting the calendar still calls cancelled is taken out of it.
- **Invitations by mail** (a mail server, Gmail; `reading/meeting/by_mail.rs`): nobody judged them, so my-mail does. The provider gives the
  calendar texts of the mail (`Body::invitation`: `text/calendar` with a `method`, of the mail itself and not of one attached or signed inside it,
  at most 20 and 4 MiB together; what is larger is a file) and what the mail proves of its sender. **The texts are kept, not the verdict**: what a card says
  depends on the calendar of the moment, so it is judged each time the mail is shown, by `crates/ical`. A text that could not be had is not
  kept as "none": the mail is asked for again.
  - What the card says besides is in `Invitation::notes` (DESIGN §3.1). When the sender did not pass the check, or speaks for somebody else's
    meeting, the card offers nothing and does not repeat the claim: it is `Open` and not `Cancelled`. Where the account has no calendar
    (`Held::NotAsked`), it says nothing about one.
  - **The numbers of a version prove nothing.** Whoever has seen an invitation can send its `UID`, `SEQUENCE` and `DTSTAMP` once more over another
    time. So a mail is the version the calendar has only when it reads the same (`Message::unlike`: moment, repetition and clock, place, title,
    whether it takes place; another organiser is another meeting). Anything else is shown as a change: the calendar's time in `instead_of`, its
    title and place in the note `InCalendar`, no "You accepted", and an answer is made of what the card shows. Days that other mails took out of a
    series or added to it since are no difference.
  - A change or a cancellation whose sender is not proven has the note `SenderUncertain`, also where nobody looked into a calendar (`is_there`
    says so, and then the words about the calendar are left out).
  - Several different invitations in one mail have no card: `SeveralInvitations` says how many, and all of them are among the files.
  - **An answer is made of a press and of nothing else** (`reply.rs`), only for a card that offers one, and goes to the organiser the invitation
    names. `reading/mailed.rs` makes the mail and hands it to the writing hub, which alone writes the outbox ("Mails about meetings" in §5) and tells how
    it goes (`Input::Order`); my-mail ends only once a press is in the outbox. **What was answered is what the store says** (`meeting_replies`), for this
    meeting, this occurrence and this time (`MeetingKey`): every mail about it shows the same, a new time is asked about again, and an answer that
    was taken back was never given. `Invitation::by_mail` says whom it goes to, as whom, and which mail of the outbox it is (`draft`).
  - Where nobody sends (a message that is a file, or no writing hub) such a card has no buttons.
- **Invitations by mail and the user's calendar** (`reading/calendars.rs`, `reading/to_calendar.rs`, `calendar/by_mail.rs`; decided on
  2026-12-25). Wherever a mail is judged, the calendars of its account are looked at first, those the user may change: one meeting of this
  number is *the* meeting; none in calendars that were read whole is "not there"; none otherwise is asked of the server
  (`CalendarClient::find`); two, or no answer, is "nobody can say yet", without buttons, and it is judged again when a calendar changed.
  - **What goes into the calendar is the mail itself**, as `EventWork::Take { came, from, is_checked, answer, .. }`. The provider judges it **once
    more against the file it is about to replace**, and writes with `If-Match`: what the card saw may be old by then. If the verdict is
    another one, or the user would have seen another time, nothing is written, nobody gets a mail and the card asks again
    (`CalendarTrouble::OtherTime`; `Gone` for a meeting that was deleted meanwhile).
  - **By itself** a mail changes only a meeting that is there, and only when its sender is `Checked` and the verdict is trusted; with today's empty
    list of servers that is never. A new invitation is put nowhere before it is answered, and a cancelled meeting leaves only by the button. It
    happens when the text of the mail comes to this computer, opened or fetched ahead, once for each version.
  - **An answer and its mail are one step.** The mail is made at the press and kept in `meeting_takes`. It reaches the outbox in the transaction that
    stores the server's word: when the calendar has the answer and its server tells nobody, and also when the calendar refused it for good
    (`CalendarTrouble::NotTaken`, "Try again" writes the calendar alone). When the server told the organiser, or nobody knows whether it did
    (`Told::Unknown`), the prepared mail is dropped: one answer too few can be given again, two can't be taken back. Undo works until the
    calendar's change is handed out, and then nothing of either is left.
  - **Nobody is told twice.** With the mail in the outbox the refused change becomes a silent one (`Telling::Nobody`, no note), in the same
    transaction. A server that put the meeting there itself can't be silent, so there is no "Try again" (`NotTakenForGood`,
    `WaitingItem::is_mailed_instead`). Where the server tells the organiser (`server_tells`), a try that ended without an answer, or was cut off by
    the end of my-mail, is remembered (`is_doubted`): a refusal after it queues no mail, and the change is a question (`FATE_UNKNOWN`).
  - **An answer by mail alone is the last word.** The transaction that queues it takes out the answers to the same meeting and occurrence that
    stopped on their way into the calendar, or that no server was asked for.
  - A later answer doesn't take an earlier one out of the outbox. Its `DTSTAMP` is later, by which the organiser's side goes.
  - Declining a meeting that isn't in the calendar is a mail and nothing else.
  - **A guest's answer** (`InvitationState::Guest`) has a card where it isn't written down by itself; its button writes it beside their name, in
    silence. From another address, or with a failed check, it has none.
  - **At Google** (`calendar/by_mail.rs`, `Served`; `meeting/by_mail/google.rs`) the calendar has its own copy of such mails, judges them itself and
    puts the meetings there, often before my-mail reads it. So my-mail writes nothing of the mail there, and compares it with what Google has
    (`google_meeting`) only for what the card says.
    - *Not there* is believed only after Google was asked, also when all was read. Then the answer is a mail alone, and the meeting is not put there.
    - When the mail says more than this computer has, Google is asked whether it has the same version. If not, the card says "still looking" and the
      calendars are read out of turn, once for each mail. If it has, Google didn't take the change: the card shows the difference, without
      "Update my calendar", and the answer is a mail alone.
    - Otherwise the answer goes through Google (`EventWork::Answer`), which tells the organiser. Google knows no other time: with one, the
      calendar gets the answer in silence and the mail says both. If Google refuses the answer for good, the mail goes instead.
    - Where the user isn't on Google's guest list by name, or the mail is about several days, the answer is a mail alone.
    - A cancelled meeting Google still has can be taken out by the button, in silence. A guest's plain answer has no card, as Google writes it down.
  - An answer whose mail may or may not have gone out is asked about like any other mail of a meeting; "Send it by mail" writes it anew.
  - What the user pressed and the calendar asks about (`CHANGED_ELSEWHERE`) is also among what waits in the calendar (§9.14).
  - What else is at that time comes from the shown calendars on this computer, without the meeting itself. Nothing is said when one of them
    wasn't read for that day.
  - An answer to somebody marked "Always encrypt" is not given yet: `AnswerAsks` has all of it and names them, the card is as before, and
    `AnswerReadably` gives it with the user's yes. That holds for an answer that goes into the calendar too, as its mail is stored with it: nothing is
    written into the calendar either before the yes. It is asked also where the server will probably tell the organiser itself, because the mail goes
    instead when the server refuses.
- **Who sent an invitation.** An invitation changes the calendar by itself only when its sender is proven: by a good signature with the key of the
  address in `From`, or by the account's own mail server, if that is on the list of servers that remove forged `Authentication-Results` (empty
  until a live run puts one there). **The second proves a domain and not a person.** DMARC says that `example.org` sent the mail, not that Ada did:
  somebody else at the same domain can write as her if their server lets them. So a server enters the list only if it does not let them, and the
  reader never says that a person was proven by it. Everything else waits for a click.

### 9.9 The agenda and notifications: commands and events

Behind `Agenda`, `AgendaDetails`, `NextMeeting` and `Notifications` (§9.10): `Command::Agenda(AgendaCommand)`,
`Event::Agenda(AgendaEvent)`, `Command::Notify(NotifyCommand)` and `Event::Notify(NotifyEvent)`, from
`crates/core/src/agenda/` and `notify/` (`view.rs` in each). Each is a hub, a task beside the mail hub.

**The bridge's side.** It writes the words and formats the times; it compares no time with now. It keeps an
`EventKey` for each row.

| Command | Meaning |
| --- | --- |
| `Query` | Everything again: `Agenda`, and `Details` when some are open. |
| `Show{shown}` | The agenda came on the screen or left it. While it is there `Now` comes every minute. |
| `Refresh` | "Try again", "Sync now": every calendar is read now. It is also what asks for a locked keyring again. |
| `OpenDetails{event}`, `CloseDetails` | Answered with `Details`, again whenever they change, or `DetailsGone`. |
| `Join{event, window}`, `OpenInBrowser{event, window}` | Opens the link through the portal; `LinkFailed` gives it back to be copied, `DetailsGone` when there is no such event. |
| `Notify`: `WindowActive{active}` | Whether my-mail's window is the active one. |
| `Notify`: `Unsent{count}` | How many messages wait in the Outbox because they could not be sent. |
| `Notify`: `Clock{twelve_hours, month_first}` | How the desktop writes times and days, for "10:00–10:15" in a reminder. |

| Event | Meaning |
| --- | --- |
| `Agenda` | `known` (`Loading`, `Current`, `AsOf{read_at, offline}`, `Unavailable{offline}`, `NoCalendar`), today and the days that have something, how many of today's rows have begun (the line at the present time is under them), today's count and the next meeting. `troubles` says which account is not in it, and why. |
| `Details`, `DetailsGone`, `Now`, `LinkFailed` | As above. A person's `answer` is `None` when the calendar does not tell it, which is not "No answer yet". |
| `Notify`: `OpenMessage`, `OpenInbox`, `ShowOutbox` | A click, with the XDG activation token that brings the window to the front. |
| `Notify`: `OpenEvent{key, day, activation}` | A click on a reminder: show the event on its day. |
| `Notify`: `OpenReminders{activation}` | A click on "5 more reminders": the window comes to the front, and the list by itself (`MoreReminders`). |
| `Notify`: `Act{action, account, message}` | "Archive" or "Mark as read", to be done as if in the list (§9.6), without the window. |

The settings are `Settings::next_meeting`, `notifications` and `notification_content` (§9.10's `level`: `Everything` is
`full`, `SenderOnly` is `sender`, `NewMailOnly` is `hidden`). The two switches are on at first.

**The agenda's rules, with their reasons** (decided on 2026-12-22):

- **Reading.** One `calendarView` for each account every 5 minutes, through the mailbox's one client, so Microsoft's
  limit of 4 at a time holds; at once after waking, a clock that was set, a connection that is back, `Refresh`, and
  a few seconds after mail about a meeting. After failures 1 minute, doubling to 30; as long as Microsoft asks if that is
  more. It spans yesterday to two weeks ahead, so a week offline still has its 8 days. What was kept and does not reach
  today is not shown at all, as an empty day would be a lie.
- **Age.** "As of 08:30" is said offline, and when the last reading is 15 minutes old (three were missed).
- **An account without a calendar**, or that may not read it, is asked again after an hour and spoils nothing for the others.
- **Time.** The hub sleeps until the next moment at which something shown says something else; a property test holds it
  to that. The alarm is a `timerfd` on the wall clock that the kernel cancels when the clock is set or the computer
  wakes, so sleep never leaves "in 12 min" standing. One thread waits for it: Tokio takes such a descriptor only through
  unsafe code. The time zone is read again at each of these wakes, and when the window comes to the front; no
  freedesktop signal tells of it inside Flatpak.
- **Days** begin where the user is, and have 23 or 25 hours when the clocks change. What lasts all day keeps its dates in
  every zone. A meeting over several days is on each, among those of the whole day where it fills one.
- **Left out:** cancelled (its mail says so) and declined ones. What is shown as free or "working elsewhere" is in the list,
  overlaps with nothing and is never on the card. Private ones are shown in full with a mark: it is the user's own screen.
  A meeting that two accounts have is there once, in the one that organises or accepted it.
- **The card and the reminders** are of every account's calendars, whether the calendar is on the screen or not (`calendar/ahead.rs`,
  `calendar/hub/ahead.rs`); of an account whose calendars were not read yet, of what the agenda had kept. They come as
  `CalendarEvent::Card`, `Reminder`, `Missed`, `MoreReminders` and `LinkFailed`, and are answered with `CalendarCommand::TellAhead`, `Join`, `Remind`, `GotIt`,
  `OpenMore` and `GotMore`.
- **When it reminds.** At each of the event's own times before its start, or at it. Before whole days they count by the clock on the wall:
  "one day before, at nine" is at nine also when the clocks change in between. Reminders after the start, relative to the end, at a fixed
  moment or by mail are kept and not shown here. There is no limit to how long before: what begins within 29 days is read, and of what
  begins later (as far as the calendar was read, a year ahead) whatever reminds within them.
- **Whose calendars remind.** The user's own, also when hidden; a colleague's or a subscribed one never, whatever the rights are
  (`RemoteCalendar::is_own`). Graph says it by `isSharedWithMe` and `canEdit`, Google by the owner's role, and `CalDAV` by the resource types
  `subscribed` and `shared` and by `DAV:owner`; where none of them is said, by the right to give the calendar another name. The calendar the server names for
  invitations (`schedule-default-calendar-URL`) is the user's own whatever else is said of it: some servers know one person under two principals.
- **Nothing is lost and nothing comes twice.** What rang is held until the user is done with it or the event is over, or a later reminder of
  the same event takes its place. Only what the user did is written to the store ("Done", a snooze, "Join", "Got it", another device's
  word), by the occurrence, its time and which of its reminders: so an event that is moved rings anew, and what rang and was left alone
  when my-mail ended is in the list after the start, with what came due meanwhile. An event that comes to this computer after it began does not
  ring. The same meeting in two accounts is one: it rings whenever either copy reminds, and what is done with it is marked for both.
- **On the desktop** at most three reminders are told of within a minute, those of what begins soonest. All others that still ring have one notification together, which
  says how many they are (`Note::More`): it is shown anew when there are more of them, and goes with the last one. When there are fewer (`Note::Fewer`) the number in it changes
  without a sound and without a banner, and nothing comes back that the user put away. Until it is opened they are on the card, one after the
  other. `CalendarCommand::OpenMore` puts them into a list, which comes as `CalendarEvent::MoreReminders`; `GotMore` is its "Got it". It is a list of its own, so that
  nobody is done with reminders they were not shown.
- **On every device.** Only Microsoft's server keeps reminders. It is told of "Done" and a snooze, again with every round until it took it,
  and asked only while a reminder is open here. An occurrence goes by an id of its own there, which is asked for (`Calendars::occurrence_id`).
  An event it doesn't name counts as dealt with only in the main calendar, or when it named it before: it may say nothing of the others. Its
  word is about the one reminder it has, never about one of another account's copy.
- **What the card says.** A meeting stays until it ends, so that "Join" does not go away while somebody is late; of several, the
  one that began last. The one it overlaps with is named. Minutes are counted under an hour, begun ones as whole, also across midnight.
- **Join** is offered only for `https` addresses of Teams, Zoom, Google Meet, Webex and GoTo Meeting, without user name
  or port (`agenda/join.rs`), looked for in Exchange's own field, the place, and the first words. An invitation comes from
  anybody and "Join" is pressed without looking; other links are in its mail, where §9.8's rules hold.
- **Answers.** Exchange says "none" also where it only does not tell the guests. "No answer yet" is said for the user's own
  meeting, and where another guest's answer is known.
- **How a series repeats** is asked for when its details open, once a day at most, and kept while it is in the agenda.

**The notifications' rules** (decided on 2026-12-22):

- **A reminder** is a notification of its own with "Join", "Snooze 5 min" and "Open", taken away when it is dealt with anywhere. Where
  notifications don't say everything, it says neither title nor place and has no buttons (`Settings::reminders` turns all of them off).
- **What is told of:** new, unread, Focused mail in an Inbox, from somebody else, received since my-mail started (5 minutes for the
  clocks), that did not come with a first load or a pass started over (`MessageChanges::in_full_pass`), was not moved
  there, and is not coming into the list somebody looks at in the active window.
- **Together:** what comes within 1.5 s (5 s at most) is one notification, whatever the folder and account. It is
  looked at again before it is shown: a rule or a phone may have been quicker.
- **Taken away** when all of its mail is read, moved or gone, wherever that was done, and when my-mail quits, as its buttons would do nothing then.
- **The way:** inside Flatpak the portal (`org.freedesktop.portal.Notification`), outside the desktop's server
  (`org.freedesktop.Notifications`); the other one where the first does not exist. Neither is no error. Text is escaped only for a
  server that says it reads markup. Signals for numbers that are not ours are ignored, and the portal's ids are different in
  each run, so a button left from yesterday never touches a message of today.
- **A click** raises the window with the notification's XDG activation token: on Wayland as `XDG_ACTIVATION_TOKEN` before
  `requestActivate()`; on X11 as `_NET_ACTIVE_WINDOW` with the click's time, which such a token has in it (`_TIME<n>`,
  `app/src/raise.rs`), because window managers refuse a request older than what the user did last. The message
  is selected and read at once, in "All inboxes" when that is open, else in its Inbox.
  "Archive" and "Mark as read" do not raise anything.
- **On the tests' screen only:** `AccountsConfig::notifications` is `None` unless it is the application's own (`system()`).

### 9.10 The interface of the agenda, search and notifications (D1, M6)

Written on 2026-12-22 from the approved board (D1Daily; DESIGN §3.15–§3.17), before the bridge. The
stand-ins in `app/qml/tests/mock/` have exactly this, `tests/qml.rs` (`the_daily_contract_is_kept`)
compares these tables with them and with the views that draw the rows, and `tst_Agenda`, `tst_NextMeeting`,
`tst_Search` and `tst_SettingsNotifications` define the behaviour the bridge keeps. `Agenda`,
`AgendaDetails`, `NextMeeting` and `Notifications` stand on the agenda's commands and events (`agenda::view`),
`Search` and `SearchDates` on `my-mail-search`.

Every sentence, date, time and countdown is written in Rust, in the user's clock, and is changed by the core
when the time makes it another one ("in 12 min"): one `dataChanged` or one property, once a minute at most and
only while it is seen. The interface has no clock. Titles, places, names and descriptions are what others
wrote: untrusted, plain text, as in §9.5. Invokables given a row that does not exist do nothing.

**`Agenda`** (`QAbstractListModel`): today and the next 7 days as one flat list.

| Role | Type | Meaning |
| --- | --- | --- |
| `kind` | `QString` | `day` (a heading), `all-day`, `more` ("2 more", in place of the rest of more than three all-day events), `event`, `now` or `nothing` (a day without a meeting: only today has one). |
| `title` | `QString` | The event, "Today", "Nothing today". An event whose title is private or empty has words of its own. |
| `start`, `end` | `QString` | "10:00". The first all-day row of a day has "All day" as `start`, the others nothing; `now` has the time. |
| `place` | `QString` | "Room 4", "Online · not answered yet"; under `nothing`, when the next meeting is. |
| `online` | `bool` | Its mark is a camera instead of a pin. |
| `overlap` | `QString` | "Overlaps with Supplier call", or empty. |
| `past`, `joinable` | `bool` | It is over; "Join" is there: from 15 minutes before the start to the end, with a link that is safe to open. |
| `current` | `bool` | The chosen one. |
| `groupEnd` | `bool` | The last all-day row of its day. |
| `spokenName` | `QString` | "Weekly stand-up, 10:00 to 10:15, online", "Now, 09:48". |

| Member | Kind | Meaning |
| --- | --- | --- |
| `state` | `QString` property | `rows`, or a page instead: `loading`, `offline`, `failed` or `none` (no account has a calendar). |
| `dateText` | `QString` property | "Tuesday 15 December". |
| `pageTitle`, `pageNote`, `pageAction`, `tryAgain()` | `QString` properties, invokable | The words of that page and its button, empty for none. |
| `widestTime` | `QString` property | The longest `start` this clock can show ("00:00", "10:00 AM"), for the width of the column. |
| `currentRow`, `selectRow(row)` | `int` property, invokable | -1 for none. `AgendaDetails` shows it. |
| `nextRow(row, step)` | invokable, `int` | The next row that can be chosen (`event`, `all-day`, `more`), up (-1) or down (1); -1 for none. |
| `isMore(row)`, `showMore(row)` | invokables | `showMore` puts the folded all-day events in the place of the row. |
| `join(row)` | invokable | |
| `setShown(shown)` | invokable | Somebody sees the list. That the calendar is open at all is said by `CalendarView.setShown` (§9.14). |
| `revealRequested(row)` | signal | The row goes a third from the top: the present time when the agenda opens and on "Today", the meeting when the card opened it. |
| `announcement(text)` | signal | For screen readers. |

**`AgendaDetails`** (`QObject`): the chosen event.

| Member | Kind | Meaning |
| --- | --- | --- |
| `state` | `QString` property | `none`, `event` or `gone` (it was cancelled or deleted while it was shown). |
| `title`, `whenText`, `placeText`, `repeatsText` | `QString` properties | "Today, 10:00–10:15 · in 12 min", "Online, Microsoft Teams", "Every weekday". An empty line is not shown. |
| `online` | `bool` property | As in `Agenda`. |
| `joinable`, `join()`, `copyLink()` | `bool` property, invokables | There is a link that is safe to open, whatever the time. |
| `peopleText` | `QString` property | "Mara Lindqvist invited 4 people"; empty when nobody was invited. |
| `people` | `QAbstractListModel` property | Roles `name`, `initials`, `answer` (`organiser`, `accepted`, `tentative`, `declined`, `none`, or empty), `answerText`, `spokenName`: strings. At most 100, then a row "14 more" without the rest. |
| `preview` | `QString` property | The first words of the description. |
| `canMailEveryone`, `mailEveryone()` | `bool` property, invokable | A new mail to all of them but the user. |
| `canOpenInBrowser`, `openInBrowser()` | `bool` property, invokable | |
| `replaced()` | signal | Another event is shown: it starts at its top. |
| `announcement(text)` | signal | For screen readers. |

**`NextMeeting`** (`QObject`): the card under the folders.

| Member | Kind | Meaning |
| --- | --- | --- |
| `state` | `QString` property | `hidden` (no calendar, turned off, or nothing known), `meeting`, `line` (only `headline`), or `reminder`: a reminder rings, and stands there also where the card is turned off. |
| `headline`, `title`, `detail` | `QString` properties | "Next · in 12 min", "Weekly stand-up", "10:00–10:15 · Online". |
| `overlap`, `ageText` | `QString` properties | "Supplier call overlaps"; "As of 08:30, you're offline". |
| `joinable`, `join()` | `bool` property, invokable | As in `Agenda`. |
| `spokenName` | `QString` property | |
| `ring` | `int` property | The number of the reminder, 0 without one. Another number is said aloud, the same one with another countdown is not. Every left pane has a card; the one that is seen says it. |
| `open()`, `openToday()` | invokables | Show the agenda (§9.3's `show-calendar`) at the meeting, chosen, and at the present time. |

**`MeetingReminder`** (`QObject`): what can be done with the reminder on the card (2026-12-25; DESIGN §3.28).

| Member | Kind | Meaning |
| --- | --- | --- |
| `snoozes` | `QVariant` property | The menu of "Snooze": `{ id, text, note }`, only what is still of use ("When it starts" is gone once it began). |
| `snooze(id)`, `done()` | invokables | `CalendarCommand::Remind`. The card goes back to the meeting when the core says so. |

**`Reminders`** (`QObject`): those that came while my-mail was closed, or those that are left when many came at once, one list at the lower left (2026-12-25).

| Member | Kind | Meaning |
| --- | --- | --- |
| `title` | `QString` property | "3 reminders came while my-mail was closed", "5 more reminders". |
| `kind` | `QString` property | `missed` or `more`: the second comes first, and the other one is there again after it. It is read out when it changes. |
| `rows` | `QVariant` property | `{ shape, colour, title, time, joinable }`. Without rows there is no list. What is over goes by itself. |
| `join(row)` | invokable | The reminder is done with then. |
| `showDay()`, `gotIt()` | invokables | The day of the first one, today while it goes on; both put the list away (`CalendarCommand::GotIt`, or `GotMore`). |

**`Notifications`** (`QObject`): Settings → Notifications.

| Member | Kind | Meaning |
| --- | --- | --- |
| `showNotifications`, `setShowNotifications(show)` | `bool` property, invokable | `Settings::notifications`. |
| `level`, `setLevel(level)` | `QString` property, invokable | `full`, `sender` or `hidden`; kept while there are no notifications. |
| `showNextMeeting`, `setShowNextMeeting(show)` | `bool` property, invokable | `Settings::next_meeting`; without it `NextMeeting.state` is `hidden`, but for a reminder. |
| `showReminders`, `setShowReminders(show)` | `bool` property, invokable | `Settings::reminders`. |
| `showIconNumber`, `setShowIconNumber(show)` | `bool` property, invokable | `Settings::icon_number`; the row is not there on Linux, which has no number. |
| `unread` | `int` property | The unread mail of all inboxes, which the number is. |
| `isRefused`, `askRefused()` | `bool` property, invokable | Whether the user told macOS that my-mail may show none, as of when it was asked last (`system::notice_rights`). Always `false` elsewhere. |
| `openSystemSettings()` | invokable | The page of the Mac's settings where they are allowed. |

**`Search`** (`QAbstractListModel`): the results, people first. It is a window onto what was found, as
`Messages` is (§9.3): the count is all of them, and a row that was not read yet has `loaded` false. Its
rows change as ranges: those of the last search stay until the next one's are there.

| Role | Type | Meaning |
| --- | --- | --- |
| `loaded` | `bool` | |
| `kind` | `QString` | `person` or `message`. |
| `heading` | `QString` | What stands over the row ("People", "Messages", "On the server · 12"), or empty. |
| `sender`, `senderMarks`, `initials` | `QString` | The name. Marks are what matched: `start+length` pairs in UTF-16 units, as in §9.6 (`Highlighter`). |
| `address`, `addressMarks`, `action` | `QString` | Of a person; `action` is "Mail from Mara". |
| `when` | `QString` | "9 Dec · Projects". |
| `subject`, `subjectMarks`, `preview`, `previewMarks` | `QString` | `preview` is the part of the text that matched (`Highlighter::snippet`). |
| `unread`, `draft`, `importance`, `invitation`, `attachments`, `flagged`, `conversationCount`, `hereText`, `locked`, `sealed` | `bool`, `int`, `QString` | As in `Messages`. |
| `selected` | `bool` | |
| `spokenName` | `QString` | |

| Member | Kind | Meaning |
| --- | --- | --- |
| `text`, `setText(text)` | `QString` property, invokable | What is searched for. The view calls it 150 ms after the last key and on Enter; empty shows the folder again. A search answers with the latest text only. |
| `active`, `close()` | `bool` property, invokable | The results stand in the list's place. Closing brings back the folder and the message that were open. A search goes to `recents` when a result is opened or it is closed with results. |
| `state` | `QString` property | `rows` or `empty`. The results before stay until the next are there, so nothing flickers. |
| `title`, `countText` | `QString` properties | "Results for “budget”", "5"; without words, only filters: "Results". |
| `emptyTitle`, `emptyNote`, `footText` | `QString` properties | What was found, and what was searched ("Searched the mail on this computer, back to 15 September."). |
| `serverText`, `searchServer()` | `QString` property, invokable | "Search on the server" or "Try again", empty when there is nothing to do: offline, searching, done. |
| `bestFirst`, `setBestFirst(best)` | `bool` property, invokable | Newest first otherwise. |
| `currentRow`, `selectRow(row)` | `int` property, invokable | Choosing a message shows it in the reading pane; choosing a person does nothing else. |
| `clickRow(row)`, `openDraft(row)` | invokables, the second `bool` | As in `Messages`, for drafts that only this computer has: a click opens them, and Enter asks first. |
| `openMenu(row)`, `menuReady(row)` | invokable, signal | Chooses a message for its menu; the menu opens on `menuReady`, when commands are about that message. One that only the server has is fetched first. A person has no menu. |
| `showRows(first, last)` | invokable | What is on screen, as in `Messages`. |
| `mailFrom(row)` | invokable | "Mail from Mara": sets the `from` filter in place of the words. |
| `filterIds`, `filterTexts`, `filtersSet` | `QStringList` properties | `from`, `date`, `folder`, `unread`, `flagged`, `files`; "Date" or "Last 30 days"; those that are set, also by typing (`Query::items`). |
| `openFilter(id)`, `choiceTexts`, `choiceNotes`, `chooseFilter(id, index)` | invokable, `QStringList` properties, invokable | The choices of `from` (people in the results, at most 8), `date` and `folder`. |
| `setFilter(id)`, `clearFilter(id)` | invokables | `setFilter` for those without choices. |
| `recents`, `useRecent(index)`, `removeRecent(index)`, `clearRecents()` | `QStringList` property, invokables | Newest first, at most 8, kept on this computer only. |
| `marksOf(field, text)`, `marking` | invokable, `int` property | The marks of an open message's `subject` or `body` as it is shown; `marking` changes when they are to be asked for again. Empty without a search. |
| `revealRequested(row)` | signal | The core moved to this row; -1: another search, from the top. |
| `announcement(text)` | signal | "5 results for budget". |

**`SearchDates`** (`QObject`): "Between two dates…". It has `TimeChoices`' month (§9.6), where only today and
the days before it can be chosen; for the search among the events (§9.14) a year back and ahead.

| Member | Kind | Meaning |
| --- | --- | --- |
| `monthTitle`, `weekdays`, `days`, `date`, `dateSpoken`, `canGoBack`, `canGoForward`, `stepMonth(step)`, `chooseDate(date)`, `moveDate(days)`, `moveInWeek(toEnd)`, `moveMonth(step)` | as in `TimeChoices` | |
| `open()`, `openForEvents()` | invokables | Starts with the dates that are set, or with today. The second is for `CalendarSearch`, whose `date` filter it sets then. |
| `end`, `setEnd(end)` | `QString` property, invokable | `first` or `last`: the day that is being chosen. Choosing the first goes on to the last; two in the wrong order are exchanged. |
| `firstText`, `lastText` | `QString` properties | "From", "From 3 Dec". |
| `takeDay()` | invokable | Enter in the month: chooses `date`, and with the last day confirms. |
| `ready`, `confirm()`, `finished()` | `bool` property, invokable, signal | Both are chosen; sets the `date` filter, then `finished`. |

**"Find encrypted mail by its text"** (DESIGN §3.41) is a rule of the store (`opened_text_rule`, §9.2), not a setting of `settings.toml`:
it is switched together with what it keeps. `SearchCommand::FindInsideEncrypted` switches it and `QueryInsideEncrypted` asks for it; the answer is
`SearchEvent::InsideEncrypted`: `Off`, `On`, `Leaving` while the words are being deleted, `NotLeft` when that failed and it is still on, `NotOn` when
it couldn't be switched on. The search hub does the deleting beside its searches, and goes on with it at the next start. `KeyPage.inside` shows it.

**Behind `Search`**: `Command::Search(SearchCommand)` and `Event::Search(SearchEvent)`, from
`crates/core/src/search/` (`view.rs`). A hub, a task beside the mail hub, holds one search. The text is the only truth:
filters are read from it and written into it.

| Command | Meaning |
| --- | --- |
| `Search(SearchRequest)` | `id` (higher each time), `text`, `order` (`Newest`, `Best`), `date_order` and `week_start` (the user's locale). Stops the search before, of which nothing more is told. Answered with `Results`, again whenever they change. |
| `RequestRows{search, first, count}` | At most 200. Answered with `Rows`, again when what one of them shows changes. It may be sent before the results are there. |
| `SearchServer{search}` | "Search on the server" and "Try again": only the accounts that have not answered. |
| `Open{search, result}` | Answered with `Opened{message}`, for §9.8's `Open`, or `OpenFailed`. A message only the server has is fetched and stored first. |
| `RequestChoices{search, of}` | `From` (8) or `Folder` (20), of the results without that filter. |
| `Close{search}` | |
| `QueryRecents`, `ForgetRecent(text)`, `ClearRecents` | Answered with `Recents`, which also comes when a search was opened from or closed with results. |

| Event | Meaning |
| --- | --- |
| `Results(SearchResults)` | `here` rows of this computer (`more_here`: at least so many), then `on_server` rows; `people`; `back_to` for "back to 15 September"; `waiting`: messages not in the index yet; `server`: `Ready`, `Offline`, `Searching{accounts}` (those still asked), `Done{asked, cut, failed, left_out}` or `Unavailable` (no account's server can be asked it, as `is:unread` with Microsoft accounts alone). `left_out` are the accounts whose server knows nothing of the query where another's does; `cut` are those that gave only a part and give no more. Where only rows further down are still to be had, nothing is said. Another `revision` means other rows. |
| `Rows{search, revision, first, rows}` | `Stored(FoundMessage)` or `OnServer(ServerMessage)`; `ResultRow::key` is what `Open` takes. |
| `Opened`, `OpenFailed`, `Choices`, `Recents`, `Failed` | |

- **One query, every server's words** (`Client::search`, 2026-12-24). Each adapter says what its server knows and leaves the rest out, so a
  server finds more and never less; what a message says of itself is looked at here (`admits`; in the IMAP adapter also people and subjects,
  `names`, because such a server finds `joanna` for `from:ann`). `Client::can_search` says whether anything is left to ask.

  | | Microsoft | Gmail | IMAP |
  | --- | --- | --- | --- |
  | Words | whole, or their beginning | whole, with their other forms | letters anywhere |
  | Not asked for | read, flagged, category | category | category, smaller; excluded words, people and subjects |
  | Looked at in the adapter | – | – | files and their names, people, subjects, excluded words |
  | Dates | days, one wider on each side | seconds | days, two wider on each side |
  | At once | all, at most 1,000 | 100 | 200, of each folder 50 |
  | What is typed | in quotes, or letters and digits | the same | strings or literals; `SEARCH` has no other place for it |

- **Excluded words at a mail server** (`has_unwanted`): `NOT TEXT "art"` would hide a party without a word. What stands over a message (subject,
  people, names of files) is looked at here in each, as a server can miss a word in an encoded subject. Of what was found, a hundred at a time,
  the server is asked which have the letters in their texts; the first 64 KB of those are read, looked through on another thread, and the word
  itself decides. A text that is not given leaves its message in.
- **Large folders at a mail server**: where a server cannot give only the newest (`PARTIAL`), a folder is searched in portions of 50,000
  messages, the newest first, until enough are found. A list of them all would not fit into one line of the answer.
- **Long answers go on where somebody looks** (`Found::next`): a part says up to which date it is complete, and the next is asked for when
  rows near that place are looked at, at most 1,000 messages and 20 parts for an account. A mail server's page ends after 10 s, with the
  folders it did not reach left for the next.
- **Accounts do not wait for each other.** Results are shown as they come; an account gets two minutes for a part and is "slow to answer" then.
  A part that fails takes away nothing that was found, and "Try again" goes on from there, or from the beginning when the place where it was is
  what the server refused.

- **Without the hub**, on the interface's thread: `filters_set`, `set_filter`, `clear_filter`, `mail_from` for the pills,
  `SearchMarks` for `marksOf`, `utf16_marks` for a row's `Snippet::matches`.
- **Folders of the same name** in several accounts: `FilterValue::Folder{account}` adds `account:"…"`.
- **`Search` changes its rows as ranges**, never by a reset. The rows of the last search stay until those of the next are
  there, and `active` waits for the first ones too, so nothing flickers while one types. Answers with an older `SearchId` are dropped.
- **A filter without a value** ("from:") searches for nothing yet: `searches_for_anything` says so, and the folder is shown.
- **What is read** while results are shown is the chosen result, and actions are for it; the list keeps its own selection, which is read
  again when the search ends (`hub::read_instead`, `give_reading_back`). A result only the server has shows
  what its search told until it is fetched (`Selection::fetching`, `ReadMessage::on_server`): what was read before must not be taken for it.
  The core's reading knows nothing of it, so "Try again" goes to the search (`Effect::FetchAgain`), and so does the account's connection when
  that comes back.
- **Results that come late** leave a message open that was opened while they were on their way (`opened_during`): the first row then stood for the
  first result, any other row for itself.
- **Commands are about the chosen result from the moment it is chosen** (`Effect::Act`, `hub::act_on_result`), before the core has answered
  `Open`: a key pressed right after an arrow must not reach the message before it. Its row says what is known until
  `DescribeSelection` is answered. A draft that only this computer has is never opened for reading, but chosen the same way, so
  `Delete` and "Open in new window" are for it (§9.4). Thrown away or not found by the next search, it is let go of; saved to the
  server meanwhile, it is read.
- **When nothing was found** the page has no foot, so what is so about the server ("You're offline, …") is its note.
- **"Between two dates…"** is `after:` the first day and `before:` the day after the last.
- **How far back:** the later of the oldest message in the index and the start of the months that texts are kept.
- **A message found on both sides** stands once. One that is here but matches only by a text the server has stands with
  the server's, as the stored message it is.
- **A refused sign-in** is told to the account (§5), whose row then says so, besides standing in `failed`.

**Marks in the subject and in plain text**: `ReadingPane.search` hands `marksOf` to `MarkBands`, under the two `TextEdit`s.

**Marks in a message with HTML**: `MailBodyView.search` is the same object. Its text is read, `marksOf("body", …)` says where
the words are, and they are marked there (§7.2). So every word is marked, as in plain text and by the same rules.

### 9.11 Settings, automatic replies, mail links, windows and crashes: commands and events (M7)

Written on 2026-12-22 from the approved boards (M7Settings, M7OutOfOffice, M7Leftovers), before the code. As in §9.8:
the bridge writes the words and formats the times; it judges no link and compares no time with now.

**Settings.** `Command::ChangeSetting(SettingChange)`, `Event::Settings(Settings)`, kept in the settings file. New values, each
with a `SettingChange` of the same name:

| `Settings::` | Values (the first is the default) |
| --- | --- |
| `theme` | `ThemePreference::{System, Light, Dark}`. `--theme` and `MY_MAIL_THEME` win for that run. |
| `accent` | `AccentPreference::{System, Colour(AccentColour)}`; `AccentColour::ALL` has the ten, each with `name()` and `base()`. |
| `text_size` | Percent, 90 to 150 in steps of 10; 100. |
| `motion` | `MotionPreference::{System, Reduced, Full}` |
| `desktop_title_bar` | `false` |
| `dark_messages` | `true`: messages with colours of their own are darkened in the dark theme. |
| `mark_read` | `MarkRead::{OnOpen, AfterThreeSeconds, Never}` |
| `after_removing` | `AfterRemoving::{Next, Previous, Nothing}`: after archive, delete and move. |
| `keep_offline` | `KeepOffline::{ThreeMonths, OneMonth, OneYear, Everything}`, for all accounts. |

`Appearance` (`Event::Appearance`, `Core::appearance`) is what comes out of these and the desktop, and changes at once:
`dark`, `high_contrast`, `reduce_motion`, and `accent: AccentTokens { accent, accent_on, accent_hover, selection, paper_selection }` (`Rgb`, `to_string()` is
`#rrggbb`) by DESIGN §2.3. `SortBy::Size` is gone.

**Focused and Other**: `MailCommand::QueryFocused`, `SetFocused { account, on }`; `MailEvent::Focused(Vec<(AccountId, bool)>)`, every
account in order. Without it all of an account's mail counts as Focused: its Inbox has no tabs, and in All inboxes, which has tabs while one
account does, its mail is under Focused.

**Allowed senders**: `ReadingCommand::QueryAllowedSenders`, `BlockSender { address }` (in every account), `UndoBlockSender { address }`;
`ReadingEvent::AllowedSenders(Vec<AllowedSender>)`: `name` (as in the message it was allowed from; may be empty), `address`, `allowed_at`; the newest first.

**Mail on this computer** (`Command::Storage`, `Event::Storage`, `crates/core/src/storage/`):

| Command | Event |
| --- | --- |
| `Query` (the page opened) | `Space { accounts: Vec<(AccountId, u64)>, free: Option<u64>, nearly_full, freed }`, again when it changed while the page is open |
| `Close` (the page closed) | |
| `FreeUp` | `Freed { bytes }`, then `Space`; `FreeUpFailed` |

**Automatic replies** (`Command::Replies(RepliesCommand)`, `Event::Replies(RepliesEvent)`, `crates/core/src/replies/`):

| Command | Meaning |
| --- | --- |
| `Query` | `On` again. |
| `Open { account }`, `Close` | The page shows this account. It is read now. Answered with `Page`, again whenever something of it changes. |
| `Edit { account, before, form }` | The user changed the form from `before`, as it was on the page, to `form`. Only what differs is the user's change; where a reading came in between, the rest is what was read, and `Page` has both with a new `revision` (2026-12-23). It is kept, also over a restart, until it is saved or discarded. |
| `MissingShown { account, everyone_else }` | The user sees that a part of this text is missing (`Page::missing`). |
| `Discard { account }` | Back to what the server has. |
| `Save { account }` | "Turn on", "Save changes", and "Off". What cannot be sent is said in `Page::mistake` and nothing is sent. |
| `TryAgain { account }` | Reads again, or saves again when that failed. |
| `TurnOff { account }`, `UndoTurnOff { account }` | The reminder's button and its toast. |
| `FindZone { text }` | `Zones`: at most 20. Without a text this computer's and the mailbox's. |
| `OpenOnTheWeb { account, window }` | The provider's own page for it, in the browser: Outlook or Gmail on the web. |

| Event | Meaning |
| --- | --- |
| `Page(RepliesPage)` | `account`; `state`: `Loading`, `Current`, `AsOf { read_at }` (offline: shown, not changeable), `Unavailable(Problem)` (never a form), `NotAllowed`; `form: Option<RepliesForm>`; `on: RepliesOn` what is true at the server now: `Off`, `On { since: Option }`, `Scheduled { from, until }`, `OnUntil { until }`; `changed` (not saved); `saving`; `revision`; `problem: Option<Problem>` of the last save; `in_doubt` (nobody knows yet whether the last change arrived); `mistake`: `EndBeforeStart`, `Over`; `one_text` (a personal account, or one at Gmail); `narrowed` (whom Google narrows them to); `outside_refused`. |
| `On(Vec<ReminderOf>)` | The accounts whose replies go out now, with `until`. It comes at start, on every change and when a time is over. Empty: no bar. |
| `TurnedOff { account }`, `TurnOffFailed { account, problem }`, `UndoFailed { account, problem }` | The toast with Undo; the bar that stays; Undo did not reach Microsoft and they are still off. |
| `Unsure { account, off }` | Turning off (or Undo) had no answer and it cannot be read now what became of it. One of the events above follows once it is known. |
| `Zones(Vec<Zone>)` | `id`, `city`, `offset_minutes` at the form's start, `is_computers`, `is_mailboxes`. |
| `LinkFailed { url }` | Outlook on the web did not open. |

`RepliesForm`: `mode` (`Off`, `On`, `Between`), `from` and `until` (`LocalMinute { year, month, day, hour, minute }`), `zone` (IANA), `outside`
(`Anyone`, `Contacts`, `Nobody`), `organisation` and `everyone_else` (the editor's HTML: safe to load, and taken as the editor gives it).
**A text of which a part is missing** (2026-12-24). `RepliesPage::missing` says which of the two texts the editor cannot have in
full (§9.7: its limits, or something hidden that cannot be told). Such a text is never sent back as it was shown, not even when
nobody knows what the server has; the other fields are sent without it. What the user makes of it is sent only after
`MissingShown`, and is kept as a draft until then: otherwise the server's longer text would be lost without a word.
A form that comes back as `Page` after an `Edit` repeats what was edited: load a text into the editor only when `form` is of
another account, or after `Discard` (`revision` is another number then).

**Rules for new mail** (`Command::Rules(RulesCommand)`, `Event::Rules(RulesEvent)`, `crates/core/src/rules/`; 2026-12-24):

| Command | Meaning |
| --- | --- |
| `Open { account }`, `Close`, `Reload { account }` | The page shows this account: its rules are read from the server, and `Page` comes now and whenever something changes. `Reload` is the page's "Try again". |
| `Check { account, request, rule }` | At every change in the editor. Answered with `Checked`. |
| `Find { account, request, rule }` | "Show them". Only texts that are on this computer are read. Answered with `Found`. |
| `Like { request, message }` | "Always do this with such mail…". Answered with `Like`. |
| `Save { account, id, rule, also_inbox }` | A new rule (`id: None`) or another wording; `id` comes with the `version` of the row the editor was opened with. `also_inbox` runs it on the Inbox after that. A rule that is the same to the last letter is answered with `Saved`, and nothing is written. Otherwise the store tidies up only what the rule did not say before (`Rule::cleaned_beside`). |
| `UndoMade { id, step }` | Undo of the toast "Rule made. 18 messages moved to Travel": the rule goes, and what it did (`step`, from `Ran`) is taken back. |
| `Switch { id, is_on }`, `Move { id, to }` | `to` is counted from 0 among the rules that run where this one runs. |
| `Delete { id }`, `UndoDelete { id }` | The server hears of a deletion after 10 s. |
| `RunNow { id }`, `Stop` | "Run now on the Inbox". All of it is one step at the end, so after `Stop` nothing was changed. |
| `TryAgain { id }` | At a rule with a `problem`. |
| `ConfirmWarning { account }` | "Change rules" in the question about Outlook's rules; then send the command again that was answered with `Warn`. |

| Event | Meaning |
| --- | --- |
| `Page(RulesPage)` | `account`; `server`: `Microsoft`, `Google` or `None` (all rules run here); `state`: `Reading`, `Ready`, `Unavailable(Problem)` (those known before are shown); `is_offline`; `is_forbidden`; `rules: Vec<RuleRow>`, those at the server first, as they run first. |
| `Like { request, like }` | What a rule for such mail could look for: its account, who it is from, and a word of its subject that says what it is about. `None`: the message is gone. |
| `Checked { request, checked }` | `server` (whose server runs rules for the account), `runs` (`Microsoft`, `Google`, `Here`; `None` while something is wrong), `obstacles` (why not at the server, each with its lines), `not_here` (lines this computer can do nothing with), `mistakes`, `sentence`. |
| `Found { request, messages, first, unread }` | The messages it fits, the newest first; `first`: who the first four are from, and their subjects; `unread`: how many nobody can tell without their text. |
| `ChangedElsewhere { account, id }` | The answer to `Save` when the rule got another version since the editor was opened: nothing was kept, and the page shows what it says now, with that `problem`. |
| `Warn { account }`, `Forbidden { account }`, `NotSaved { account, mistakes }`, `Gone`, `Failed(Problem)` | Nothing was done: the user has to be told first what changing rules can do; the organisation does not allow it; something has to be put right; the rule is not there any more or cannot be changed here; the database failed. |
| `Saved { account, id, is_new }`, `Deleted { id, name }` | For the toasts. |
| `Running { id, messages, percent }`, `Ran { id, messages, step, unread }`, `Stopped { id }` | "Sorting 1,240 messages… 38%"; done, with the step for Undo (`None`: nothing was changed); stopped. What a server refuses of it afterwards comes as for any step (§9.6). |

`RuleRow`: `id`, `name` (empty at Google without one: the sentence takes its place), `sentence`, `runs`, `is_on`, `can_switch`, `can_delete`, `can_run_now`, `lock` (made elsewhere, with parts
that cannot be changed here), `problem` (`Refused`, `FolderGone`, `ChangedElsewhere`, `TakenDifferently`, `ChangeRefused`, `TextUnread`, `FolderInBin`), `is_waiting` (the server has not heard of the last change), `version` (another number whenever it says something else), `rule` for the editor.

- **One form** (`my-mail-model::Rule`) for every server and for this computer. It has no action that sends mail on or deletes it for good, so none can be made. What a
  server's rule says beyond it is kept as text (`said`) and compared, never written: such a rule is locked.
- **What is to be sent is worked out, not queued** (`store/src/rules.rs`): from what the user wants and what the server said last. So Undo is one more wish, nothing
  is sent twice, and a restart changes nothing. Before a rule is made at Microsoft the ids there are noted, so a lost answer makes no second one.
  A rule that is wanted again while its deletion is on its way is made anew; one that can't be written anew (made elsewhere, with a lock) is answered with `Gone`.
- **A change is made only to what the user saw.** The rule is read first; if it says something else by now, nothing is written, what it says is shown, with `ChangedElsewhere`. That goes
  for a deletion too, also when the rule is only to run on this computer from now on: it stays at the server then. For the time between, a change here compares the `version`.
- **A server that could not answer is left alone** for `Pace::again`: also a deletion that is due, or something written meanwhile, waits that long. Only what the user does, or a connection that is back, asks before.
- **No condition is made wider in silence.** A word of more than 255 characters is a mistake under its line (`TooLong`) and is never cut. What Gmail's search would pass over ("[urgent]", "$100") is no
  condition Google can take, so the rule runs here. What a server made of a rule is compared with what was asked, and a condition it left out is said (`TakenDifferently`).
- **A folder in the bin is gone.** A deleted folder lies in Deleted Items, at any depth, and what is put into it goes with it. A rule here does nothing then (`FolderGone`), and mail that fits it stays in the
  Inbox: it is not left to the rules after it. A rule at Microsoft goes on putting mail there, which only a change of the rule ends, so it says something else (`FolderInBin`). When the folder is back, the rule works again.
- **A filter that gives a label and skips the Inbox** is read as that label (a category here, by its name) and a move to All Mail, the way such a rule is made here. The filter knows the label by its
  id, so it says the same when the label gets another name; the rule here then takes the new one from the next list. Only a label that is gone is kept as a place by its id.
- **At Google "off" is a filter that is not there**, kept here. A locked filter can't be switched off: it could not be made again.
- **Rules here act once for each message.** The page of the sync that brings a message into the Inbox notes it (`rule_mail`) in the same transaction, when a rule here is on and the message was received since the rule was
  made or switched on, by the server's times. What the rules do, the end of the waiting and a mark (`rule_marks`) are one transaction as well. The mark is the server's id at Microsoft and Google, and at
  mail servers a hash of Message-ID, time and size; it outlives the message's row by 400 days. So nothing comes round again after a restart, a folder that is numbered anew, or a message somebody puts back, and two computers with my-mail can't move a message in a circle. When an account becomes another mailbox (its server or login changed), the rules here stay and begin anew with what is received from then on.
- **From top to bottom.** The first rule that moves or deletes a message settles where it goes; later ones still flag, mark or categorise it, until one says "Then no other rule".
  When nobody can tell whether a rule fits, nothing is done from there on: that rule might have kept the message from those after it. A text is read only when it decides. While the server can't be asked, the
  message waits; when it fails to give the text three times, or the text is longer than is looked at and what was read decides nothing, the message stays where it is and the rule says so.
- **An address has one form** (`address_key`, §6): small letters, and the domain as it is sent (`xn--…`). The people of a rule, the user's own addresses, the
  message's and those a server gives go through it, so "to me" holds for a domain with letters of its own in either form. Words ("has @münchen.example")
  are also looked for in the address as it is read.
- **What sorts is what the rules say now.** The rules are compared with those that looked at the messages in the transaction that does something in their name: when one was changed, switched, moved, made or deleted
  meanwhile, or its folder went, nothing is done and the messages are looked at again. "Run now" stops then.
- **Nothing is done to a message on old knowledge** (`RuleLook`, `RuleRun`). Loading a text takes seconds, and meanwhile the user can give a category the rule excepts, or the server another importance. In that same
  transaction everything a rule can ask about is read once more and compared with what was looked at: people, subject, files, importance, categories, size, flag, read or not, the text's revision, whether it is
  in the Inbox, and the account's own addresses. A message that changed goes on waiting and is looked at again; one that was put away stays there. "Run now" is one step, so it does nothing before it has looked
  again at those that changed.
- **What the rules did is no step of the user's**: it isn't in Undo's history, and what fails of it is said at the rule. "Run now" and "Also for the messages in the Inbox" are the user's.

**The application** (`Command::App(AppCommand)`, `Event::App(AppEvent)`, `crates/core/src/app/`):

| Command | Meaning |
| --- | --- |
| `Ready` | The interface can take events. Send it once, before the first window is shown. Answered with `Started`, then the links that wait. |
| `WindowsOpen { drafts, messages }` | All drafts and messages that have a window now, whenever that changes. They come back after a crash. |
| `TryMailLink { window }` | "Try a mail link": the desktop is asked to open one, as a browser would. When it chooses my-mail, `Write` comes; `TryMailLinkFailed` when it cannot be asked. |
| `MailLinksAnswered` | "Show me how" or × in the bar. It never comes again. |
| `ShortcutUsed(TaughtKey)`, `GotIt` | The five keys of the first days. |
| `OpenLink { url, window }` | A link in a mail being written (§9.7): a web page opens in the browser, a mail address in a new mail (`Write`). Anything else is refused, and what did not open is told by `LinkFailed`. |
| `QueryDetails { qt, window_system }` | `Details(String)`: the text of "Copy details". |

| Event | Meaning |
| --- | --- |
| `Started(Started)` | `only_writing`: my-mail was started by a mail link, or for a message that is a file, and only that window opens (the main one when there is no account yet). `stopped: Option<Stopped>`: the last run ended unexpectedly: `at` (without a signal, when it was last known to run), `signal` ("SIGSEGV"; none for a power cut, a kill or a session that ended without a word), and the `drafts` and `messages` that were open. `teach_keys`. |
| `Write { link: MailLink, activation }` | Open the writing window: `to`, `cc`, `bcc` (`Recipient`), `subject`, `body` (plain text), `wanted_file`. `activation` is the XDG token to raise it with. It comes only when there is an account; until then `LinkWaits { to }`. |
| `OpenFile { path, activation }` | my-mail was started for a file. `Notices` asks for it with `ReadingCommand::TakeFile`; see below. |
| `BadLink { activation }` | The link could not be read. The main window comes to the front; nothing else. |
| `Raise { activation }` | my-mail was started a second time. |
| `AskAboutMailLinks`, `KeysLearned` | The bar appears; the lesson goes. |

`my_mail_core::licences()` gives `&'static [Licence]`: `name`, `version` (empty where the build does not know it), `licence` (an SPDX expression, or "Public domain"), `text`.
my-mail itself is the first, then what is not a Rust package, then the packages by name.

**Reading** (§9.8), new: `OpenWindow { pane, target }` shows a message beside the pane, as many as wanted, each with its own
`PaneId` until `CloseWindow { pane }`. `Open` and `Close` are the pane's alone. Everything else already names its pane or message.
From ten messages on `Shown` has only the ones that are seen, and `folded: Vec<Folded>` for the rest, usually one: `position` (the row it stands
before, newest first), `count`, `from`, `until`, `not_here`. More than one comes when an unread message stands between read ones. `ShowMore { pane, position }`
unfolds up to 100 of one, the newest. `total`, `unread`, `people` (up to three, without the user) and `more_people` are of the whole conversation. The order on the screen is the bridge's.

**The rules, with their reasons** (decided on 2026-12-22):

- **Read** is when the text is in sight, not while it loads: a message nobody saw is not read. `mark_read` changes when it is asked
  the next time, not what is on its way.
- **Kept text and files.** There is no other limit: a size limit nobody is told of would make "Everything" a lie. "Newer mail opens without a connection" is
  kept by a quiet task per account: online, on a connection that is not metered, one message at a time, the newest first, after everything somebody waits for, and not while
  less than 2 GiB are free (then `nearly_full` is set). It skips Junk and Deleted Items. A shorter time removes at once. `FreeUp` removes
  everything; only mail that comes later is fetched ahead until a time is chosen again, or the button would undo itself. Meanwhile (`freed`) the
  page says "Mail that came after you freed up space opens without a connection." (2026-12-23). When the disk is full, mail is still shown
  and only not kept.
- **Automatic replies** are read at start, every 30 minutes, when the connection is back and when the page opens: Graph tells of no change.
  *The page never waits for ever* (2026-12-23): a reading ends after 30 s with every repetition and every wait for its turn, a change after a
  minute, and the page then says `NoAnswer` with "Try again"; the mailbox's time zone, which only helps choosing one, holds the page up for at most 2 s. A new
  sign-in or connection asks again what hangs.
  *A change without an answer* may have been made. One mechanism for saving, turning off and Undo: what was sent is kept, they are read, and what is read
  decides (compared by its meaning, as Exchange writes HTML and times in its own way): made, it is told as any other; not made, it is told as failed, and looked at
  once more after two minutes, as a server may be slow. Until then the page is `in_doubt` and claims neither. Every reading is judged against all changes that are still open, not the last alone: where the old text was saved again after a new one and neither was answered, a server that has the new one does not have the old one. Another time, audience or switch than asked for is not made; only a text that nobody here knows leaves it open, until the user decides, and so does "Nobody" outside where more was asked for: the organisation may have cut it, or another device chose it since, and only the answer to a save tells the two apart (2026-12-23). Where other changes without an answer explain together all that is there, it is not made. A refusal (`4xx`, no
  connection, no sign-in) is told at once. *What the user did last wins*: a new change ends every older one that was
  not saved, one asked for while another is on its way is sent after it (the last alone), and "Try again" sends only a save that failed for sure and is the last thing asked for. A failed reading in the background leaves a page that was read since it opened as it is: somebody may be writing. Discard ends what waits; what is on its way cannot be called back, and what became of it is looked for as ever. Removing an account ends what waits and what is on its way.
  *All of this is one pure state machine* (`replies/course.rs`, 2026-12-23): what the server is known to have and every change it may have beside that, the user's last wish, and what is on its way. The page, the toasts and every request follow from it; the hub only carries them out. A property test runs it in random orders against a model of the server.
  *Only what the user changed is sent* (2026-12-23): turning off and Undo send whether they go out and when, a save the parts changed in the form. The rest
  may be up to 30 minutes old here, and sending it would undo what another device wrote since. Microsoft documents that what is left out keeps its value
  (<https://learn.microsoft.com/graph/api/user-update-mailboxsettings>), and its first example sends the status and the times alone; the live test asks whether that is so for each part.
  A draft remembers what the user changed; the rest of the form follows the server. The start and the end are apart in that: where the user changed one, another device's other end stays, and they are sent together, as the server takes them (2026-12-23). Whether they go out, and the zone, are changes of both. An answer that has not all parts is not taken for the whole: they are read. An answer that says "done" and has the times or the audience as
  they were is told as failed (for turning off and Undo only on or off counts, as in a reading); a text in it is taken as it is there, for Exchange writes texts in its own way.
  *When my-mail quits* (2026-12-23), what is on its way is waited for for at most 2 s, and what still waits for that is not sent any more: a change that goes out while the window closes could fail without anybody being told. A form stays kept and is there, not saved, at the next start; turning off that still waited is not done, and the reminder says at the next start that they are on. What was open is not kept either: they are read at the start.
  A page whose account is not here (yet) is told so, and told again when it comes.
  Times are sent as UTC moments, computed with this computer's zone rules, because Microsoft knows zones by Windows' names; the zone that was
  chosen is kept here and shown again. The mailbox's own zone comes through CLDR's table. Turning off asks nothing; what it had is kept, so Undo gives back
  the same dates (the texts were never touched), or without an end when the time is over meanwhile. The outside text is kept when nobody outside gets it. "Not allowed outside" is
  what Microsoft stored after a save, compared with what was asked.
- **Mail links** (RFC 6068) come from any web page. Taken: `to`, `cc`, `bcc`, `subject`, `body`. Refused and said: `attach` and `attachment`. Everything else is
  ignored without a word, as the RFC asks for unsafe headers. At most 64 KiB and 100 recipients; control characters are removed, addresses that are none are left out.
  The link chooses no account and sends nothing. The parser has property tests and a fuzz target.
- **A message that is a file** (2026-12-25, `reading/from_file.rs`) comes as an argument or as a `file:` address and is handed over like a mail link (`file_link`). It is
  read once, with the limits and the protection of any mail, and lives in memory until its window closes: it is never stored, and has a number above every number of the store
  (`is_from_file`). `FromFile { message, path, name, activation }` opens its window. Nothing is asked of any server for it, nothing is told to its sender, its pictures from
  the internet are never allowed for good, and an invitation in it can't be answered. It can be answered and forwarded, from the account it was written
  to or else the first; `CommandId::Move` is "Copy to a folder…" there (`ImportCommand::Take`). Signed or encrypted, it opens as any other (§9.8): the
  key of its signature is kept as that of any mail, so that it can be compared, and nothing else; it arrived when it was opened, whatever it says; there is no "Move to Junk". A file that is no message is `NoMessage`, and the dialog of §9.16 says so.
  After a crash its window does not come back.
- **One my-mail.** The running one owns `io.github.dogusp.my-mail` on the session bus and serves `org.freedesktop.Application`
  (Desktop Entry Specification, D-Bus activation). A second start hands over its link and its activation token and ends with success, before the database is opened.
  `DBusActivatable` is not set: a start by the desktop then has its link as an argument (`Exec=my-mail %u`) before the first window, which is how `only_writing` is known. Without a bus
  every start is its own, as before.
- **After a crash.** While it runs, my-mail holds a lock and a note (`$XDG_STATE_HOME/my-mail/`, readable by the user alone) with the ids of what is open and
  nothing else. A note without an end is a crash or a power cut. A signal handler writes the number and the time, and lets the signal go on, so the
  system's own report is made as before. Nothing is sent anywhere. On Windows it is the filter for unhandled exceptions, and the number is the
  exception's code. A process that breaks down may not open a file there, so the note is open from the start and marked to be deleted at the end,
  which only a crash takes back. What Windows ends without asking (`__fastfail`, a corrupted heap) leaves no code; the next start still
  sees that the run did not end.
- **The system's own reports of a crash** are the user's setting, not ours: what is kept or sent is decided in Windows and macOS, and my-mail itself sends
  nothing. On Windows my-mail asks for its reports without the heap (`WerSetFlags`), where open messages and tokens are; the stack stays in them, and
  the engine's processes, which are not ours to ask for, make theirs as Windows does for every program. On macOS a report has the stack's calls and the
  processor's state and never the heap, and on Linux there is no dump (`core_dumps.rs`), so both are left as they are. The helpers, which hold keys, leave no
  report at all (`crates/confine`).
- **Starting twice** ends with `CoreError::HandedOver`, which the application takes for success; `NotAnswering` when the running one owns the name
  and does not answer within its time: opening the same database beside it would be worse.
- **Links in a message** that are `mailto:` open the writing window (`Write`) and not the desktop. Files that are kept open without a connection.
- **"Copy details"** has versions, Flatpak or not, Qt, Wayland or X11, the theme and text size, the desktop's name, how many accounts of which kind,
  and the last problem. Never an address, a name, a folder or a path.
- **Licences** come from what was really linked: `crates/core/build.rs` asks Cargo for the packages of this build, those of the two programs beside my-mail (§10) among them, and reads the licence files they
  ship; where a package may be used under MIT alone, that text is shown. One without a text stops the build, so none is forgotten. What Cargo does not know (Qt,
  Qt WebEngine, OpenSSL, SQLite, the fonts, CLDR) is listed by hand in `src/licences.rs`, its texts in `crates/core/licences/`.

### 9.12 Writing and sending: commands and events (M5)

`Command::Writing(WritingCommand)` and `Event::Writing(WritingEvent)`, all in `my_mail_core::writing`. The bridge of §9.7
stands on them; every field is documented there in Rust. A mail that is open has a `ComposeId`, a number the interface takes anew for each
opening, so that what is said late of an earlier one is ignored. What is kept of it has a `DraftId`, which stays: toasts, the
outbox and the note for a crash (§9.11) use that one.

**A mail.** `Open` with what to write (`Start`: new, filled in from a mail link, an answer, a message in Drafts, a draft of this computer, what another device made of it)
is answered by `Opened(Content)` with the texts for the three editors, then `State` and the pictures; or by `NotOpened`, or by `Raise` when it is open, or being opened, already.

| Command | |
| --- | --- |
| `Edited`, `Content { body, signature, quote }` | `Edited` with every change of the user's. `Content` when `ContentWanted` asks for it (at any time until `Closed`, also after `Send`, `Close` and `Discard`: without an answer the window does not go), and before `Send`, `Save`, `Close`, `Discard` and quitting. `signature` and `quote` are `None` unless the user changed them. |
| `SetSubject`, `SetAccount`, `SetSignature`, `RemoveQuote` | A new signature comes back as `SignatureReplaced`; it follows the account until the user chose one. A forward starts with the one for "Replies and forwards", as drawn (M5Sending). |
| `AddRecipients { field, text }`, `RemoveRecipient`, `ReplyToSenderOnly` | `split_recipients` tells what of the typed or pasted text is ended (by a separator, or by the bracket after an address) and what is still being typed. An entry as text is what `takeBack` gives. |
| `AddGroup { field, group }`, `LeaveOut { field, group, left_out }` | A group stays one entry with its people and those left out. When a draft is opened, and at Send, it is made of who is in the group by then; those left out stay out, and a group that is gone or empty keeps the people it had. It goes out as its people. |
| `Suggest`, `FindPeople` | Answered by `Suggestions` and `PeopleFound` with `Whom`: contacts, groups and people from mail with the bytes that matched, and the directories that can be asked (`ContactsCommand::AskDirectory`). `FindPeople` is the same for an event. |
| `SetProtection`, `SendReadable`, `AlwaysEncrypt`, `DontOffer`, `UseNewKeys`, `KeepQuote`, `TryProtectionAgain` | How it goes out, and the answers to what the bar and the notice above the quote say. `State.protection` has all of it (`WritingProtection`); `Send` that stops there is answered by `Blocked(Protection)`. |
| `UnlockForWriting { words }`, `UnlockToSend { draft, words }` | Opens our key, with its passphrase or the system's keyring: `Unlocked`, `UnlockedToSend`. What waits in the outbox for it goes on by itself. |
| `AttachFiles`, `AttachPicture`, `PictureAsFile`, `RemoveFile`, `TryFileAgain` | Pictures for the text come back as `Picture { place: true }`. |
| `Send { anyway }` | `Closed(Sending)`, or `Blocked` with what has to be put right, or `Asked` (a file or a subject may be missing). While files are still being copied it waits for them, and what is typed meanwhile goes along. |
| `DropOtherVersion { draft }` | After `ChangedElsewhere` with `still_draft`: this computer's draft stays and the other device's is deleted; `Notice::OtherNotDeleted` when that failed, and `ChangedElsewhere` once more, with the new time, when it was changed again since. `Start::OtherVersion` opens the other one as a mail of its own instead. |
| `DiscardDraft { draft }` | For a row of the list, without a window: the draft is hidden and goes when the undo time is over. `DraftDiscarded`, then `UndoDiscard` as after `Discard`; or `DraftNotDiscarded` with why (it is gone, thrown away already, or in the outbox: that is `DeleteUnsent`). When its window is open, that one is thrown away and answers with `Closed(Discarded)`. |
| `Save`, `Close { lose }`, `Discard`, `UndoDiscard` | `Closed` says what became of it; `CannotKeep` that it can be kept nowhere, and then only `lose` closes it. It also comes unasked, as soon as a text is longer than what can be kept (24 MiB). |

`State(DraftState)` is everything but the texts, sent whole whenever some of it changed: the people, the files with their progress, and
`SaveState`: nothing, saving, saved, on this computer only (offline), a warning (Microsoft did not take it), an error (this computer did not) or
too long. `Mention` has the words that speak of a file.

**The outbox.** `Outbox` has every message, those that need the user first (`needs_you`: unsure, failed, sign-in), sent whole when it changed.
`TakeBack` (Undo, "Open draft"), `Look`, `SendAgain`, `WasSent`, `SendWithoutFiles`, `DeleteUnsent` are the buttons; `QueryOutboxText`
gives the text.

`SendWithoutFiles` leaves out what the user was shown: while the files go up (`Files`) all of them, those that are there already, too; after a failure the
ones `Failed { files }` names, which are all that are not with Microsoft and all that the user refused before, also after a restart; and all of them when it names none. The command
carries the names that were shown (`files`, from `OutboxState::named_files`), so that they count, also when the message failed or went on in that moment. A picture in the text
is left out only while it is not there. They are taken off the server's draft, the check before the sending has to find it without them, and otherwise nothing goes and it says `Failed`.
Should an upload have had no answer and not be there, it may still arrive: then the mail becomes a new draft, and the old one is thrown away with whatever comes. When it is too late,
`TooLate` answers. When it cannot be written down that they are left out, it says `Failed`, and it does not go after a restart either (§5). The time to undo begins again. A message that is deleted from the outbox and turns out to be sent is said to be: `OtherKept { was_sent }` when
another device did it, `Sent` when it was an attempt of ours without an answer.

Every command ends in something the interface can tell apart. `Answered { draft, to, result }` says it for those no window hears of (`UndoDiscard` without an opening,
`DeleteUnsent`, `WasSent`, `SendAgain`, `SendWithoutFiles`, `Look`, a text of the outbox that cannot be read, the other version that is deleted): it is written down, or it is not and all is as
before, except that files which could not be left out stay refused. Two other answers stand in its place: `TooLate`, and `Failed` for a message that waits when its files could not be left out. There is always exactly one: `TakeBack` that comes
too late has only `TooLate`, which ends its opening too, and `UndoDiscard` with an opening for a message of the outbox only `Closed(Nothing)`. In an open mail `NotDone { compose, task, problem }`
names what was not done (another account, a pasted picture without room, a picture as a file, a file taken out or tried again), and the mail's state follows as it still is. A failed `SetAccount` or `RemoveFile` is no failed
saving, and `SaveState::Error` is not used for it. `SignaturePictureRefused` is for a picture no signature can show. `tests/answered.rs` has each.

Five states have a sentence of their own, all among those that need the user. Two are about what another device did while the message waited:

| `OutboxState` and `Notice` | What happened | What helps |
| --- | --- | --- |
| `NotSentAgain` | It was refused when it was sent again, and an attempt before that had no answer. | `Look`; `SendAgain`; `WasSent` ("It was sent, remove it"). When its sealed bytes are damaged, `TakeBack` ("Open as a draft") in place of `SendAgain`: what is written becomes another message. |
| `PartlySent` (the notice stays `Failed`, with `missed`) | One part of an encrypted mail was refused after others were taken: everybody in Bcc gets a letter of their own. `missed` begins with the one that was refused; those after it were not tried. | `SendAgain`, which sends only the parts that are left. It can't be taken back. |
| `CopyMissing` | It was sent, and the server did not take the copy for Sent. | `CopyAgain`; `DeleteUnsent` lets it go |
| `AlreadySent` | It was sent there, perhaps with another text. Also when an attempt of ours had no answer and what went out is not what is written here. | `WasSent` ("It was sent, remove it"); `TakeBack` opens what is written here as a new draft. `SendAgain` does nothing: the recipients would have it twice. |
| `DeletedElsewhere` | It was deleted there, so it was not sent. | `SendAgain` ("Send anyway"), `TakeBack`, `DeleteUnsent`. |

They look like the other rows of "Needs you" and have a sentence of their own: "Already sent from another device" and "Deleted on another device, not
sent". A file with `FileFault::CutOff` was still being copied when my-mail was closed or the draft was thrown away: "This wasn't copied completely. Attach it again."
What is unsent in an account, for the question before it is removed, is the rows of `Outbox` with that `account`; drafts and changes that wait for the server are not counted
there. A mail about a meeting has `MeetingSending`, `MeetingWaits`, `MeetingFailed`, `MeetingUnsure` and, whatever became of it,
`MeetingOver`; it is among the messages of the outbox only when it needs the user (`is_about_meeting`), and `TakeMeetingBack` is its Undo.
`Notice` is what toasts say: `Sending { left }` each second, `WaitsForFiles`, `WaitsForConnection`, `Sent`, `Failed`, `Unsure`, `TooLate`
`ChangedElsewhere` (with when, and whether the other device still has a draft), `EarlierGone` (a version left behind by moving the mail to another account was sent or changed there, found out when the mail itself is out or thrown away), `SentChanged` and `OtherKept` (a draft that was thrown away here, or left behind by moving the mail
to another account, had been changed or, `was_sent`, sent on another device: that version is still in Drafts or in Sent Items) and `CopyKept { subject, was_sent }` (the same of a
copy that was saved with Microsoft alone because this computer had no room; it has no `DraftId`). A mail that went to another account while its old copy was sent from another device
says `AlreadySent` as long as it still waits, and it waits until that is known; in an open window where Send was pressed it is `ChangedElsewhere` without `still_draft`. The number that needs the user goes to the notifications by itself (§9.9).

**Signatures.** `QuerySignatures`, then `Signatures` after each change; `Add`, `Rename`, `Change`, `Remove` (with `UndoRemoveSignature`), `Choose` and
`AttachSignaturePicture`. The undo time is the setting `SettingChange::UndoSend`.

**Pictures in the editors** are named by `picture_name` (`image://compose/part/<Content-ID>`, or `…/remote/<address>` for one from the web, which is not fetched).
The core reads only such names back; any other picture in the editor's HTML is left out.

**Which answer proves what.** A request says what we wanted; only an answer, or a look, says what the server holds. Every step of
the way out goes by this table, and `server_draft.rs` and `parcels.rs` do nothing that is not in it. *Words* are the subject, the people and the
text with its links and pictures, whatever the markup around them (`record::words`); *form* is the exact answer (`record::seen`).

| Request | Success proves | A refusal proves | No answer (lost, `408`, `5xx`, killed) proves |
| --- | --- | --- | --- |
| `POST` a new draft | It is there, and the answer is how it was at that moment. | `429`, `401`, `4xx`: nothing was made. | Nothing. It is looked for by its key. One that is found is ours only when it has the words we sent; otherwise somebody changed it since. |
| `POST createReply…` | As above; what Exchange put into it is in the answer. | As above. | Nothing, and it has no key: a second one is made, and the first may stay in Drafts. With an answer its id is written down before its files are asked for, so that it stays the only one (`is_half_made`). |
| The look for a new draft that is thrown away before its `POST` had an answer | It is thrown away. | - | Not there: it may still come. It is looked for again for ten minutes (`late_patience`), and anew after a restart. |
| `PATCH` the text | The answer is the draft as **our** write left it: what every later look is compared with. | `429`, `401`, `4xx`: not written. | Nothing. The words were noted before the request. A draft that has them later is ours; one that is as before was not written; anything else is somebody's. |
| The look after it | How the draft is **now**, which may be somebody's change already. It only says in which form our words are read back: it replaces the answer to the `PATCH` when the words are the same. | - | Nothing. The answer to the `PATCH` stays what is compared with. |
| `POST` a file | It is there, under the id in the answer. That the message is still a draft was looked at right before. | Not there. | Nothing. A file of that name in the list is ours only when its content is. |
| The last range of a large file | It is there. The id in `Location` need not have the form of the list, so the list gives it. | Not there. | As above. |
| `DELETE` a file | It is gone. | `404`: gone. Otherwise it is there. | Nothing. While it is a draft, doing it again is harmless; so that is looked at first, each time. |
| The list of files | What is there now. A second one like ours is ours only when its content is; one whose content cannot be read is never deleted. | - | Nothing, and the message waits. |
| `POST send` | It was sent. | `429`, `401`: not sent, and what was compared before is too old: it is compared again. `4xx`: not sent **by this request**. | Nothing. It is only looked at; the user decides. |
| "It is no draft any more" | *Somebody* sent it. It is what we sent only when an attempt of ours had **no answer** and it has our words and files. Otherwise what is written here stays here (`AlreadySent`). | - | Nothing; it is looked at again. |
| "It is nowhere" | Nothing while it may be on its way; after a patient look without an attempt of ours in doubt, it was deleted. | - | As above. |
| Moving it to Deleted Items | It is there. | Not moved. | Nothing. It is looked at again first: a message that was sent meanwhile stays in Sent Items. |

**Files of a message that was sent meanwhile.** Exchange may take a file into a message in Sent Items, or out of it, and then Sent Items shows what
nobody received, or hides what they did. So files start only after the text was compared and written, and before each request that changes them
(`POST`, `DELETE`, opening an upload session, its last range) the client looks whether it is still a draft (`GraphError::NotADraft` otherwise).

A check is worth what it says for the one request that follows it. The client therefore never repeats `send`, the move to Deleted
Items, the `PATCH` of the text, or a `POST` or `DELETE` of a file by itself, and none goes out later than 3 seconds after it was asked for (`Repeat::Checked`): turned
away or without an answer, the draft is compared again first. What the client does repeat on the way out:

| Request | Repeated after | What the repeat can do |
| --- | --- | --- |
| `POST` a new draft, `createReply…`, `createForward` | `429`, `401` only: nothing was made | Nothing twice. |
| `createUploadSession` | `429`, `401`, no answer | A session nobody uses, which Microsoft lets expire. Nothing is attached by it. |
| A range of a large file | `429`, `5xx`, no answer | The server takes only the range that comes next. Before each attempt of the last one, which attaches the file, the draft is looked at. After a last range without an answer the file is looked for by its content. |

**What waits, and what can happen meanwhile.** Text was lost, and mail sent unseen, wherever something waited and the rest of the world did not. These
are all the places in the writing core that wait, and what holds in each. `tests/interleavings.rs` does these things in any order and at any moment, and
checks after each run that no word is lost, nothing goes twice, nothing of another device goes unseen, Sent Items says what was sent, and what goes out is exactly what the
user last saw and agreed to: recipients, text, files and account. Among the things it does are a disk that refuses what "Send without the files" changes, an old copy whose look-up takes
longer than the sending, and another device's change to a copy that only Microsoft has. The stories (`tests/stories.rs`) and the promises (`tests/desk.rs`) name no provider; what they need of one is the trait `World`. Microsoft's
is `tests/graph.rs`. `tests/office.rs` is an outgoing server with the mailbox behind it (`crates/provider/tests/post_office`), or one of those beside an account at
Microsoft; every connection to it goes through `tests/wire.rs`, where a command can be lost, late, refused or held, and another device can act right before or after
it. `tests/office_proof.rs` proves that it does what it is asked for. The same stories run there, with connections that are cut at any step of an attempt and a disk that is full at any write of it; what they
promise of drafts at the server is asked only of a `World` that keeps them (`SAVES_DRAFTS`), which the office does not yet. Moving a mail between both kinds is left out by name until then. `tests/reviewed.rs` has what the review of 2026-12-23 found, each as a test of its own.

How much that test sees was measured on 2026-12-23 by putting back 22 defects that reviews had found: it caught 16. Six it cannot express. Five have tests
of their own: a kept body that says "no files", files that change while a draft is being opened, the other version opened in two ways at once, a half-typed address when the disk is
full, and an account removed for good with a mail open. Nothing we write leads to the sixth, a stored draft that cannot be read whole, so only its refusal is there.

| What waits | The user goes on (typing, a button) | Another device | A second opening | my-mail ends | The account goes |
| --- | --- | --- | --- | --- | --- |
| The editor's text (`ContentWanted`) | Heard; asked again before the window goes. | - | `Raise` | The interface gives it before it quits. After a crash: what was written down last. | The window goes on with another account. |
| Writing down (the store) | Heard after it, before the window goes. The writing that closes the window is the last: the window takes no keys during it. | - | `Raise` | Done or not done, never half. | As above. |
| Keeping it on the server because the store refuses | Stays unsaved here; written again, by the store too when it can. Send and Discard count when that is done. | Compared before it is written over or thrown away; what was made of it, a file added to it too, stays and is said (`CopyKept`). Once the store takes the mail, a copy that is one too many is written down as a draft that was thrown away, so it goes after a restart too; while the disk takes nothing only memory knows of it. | `Raise` | What the server took is there. | It is said that it is kept nowhere. |
| Copying a file | Send waits, and takes along what is typed. | - | `Raise` | "Attach it again"; with Send it is under "Needs you". | Goes on. |
| Downloading a file to compare it | - (the text is stored) | Compared again after it. | Opening takes it out of the outbox. | Compared anew at the next start. | Stops; the draft stays. |
| An upload | A file taken out is deleted after it. | "Still a draft?" before each request that attaches. | Shows the progress. | Looked for in the list, then sent again. | Stops; begins anew elsewhere. |
| A request that writes or sends | Newer words are written after it. A mail being sent cannot be taken back (`TooLate`). | Compared before; the answer, or a look, says what happened. | Waits for the answer. A new draft that the list brings before its id is known here is found by its key; an answer has none, and there the one nobody wrote in gives way (`claim`). | Found out at the next start. | The answer still counts. |
| Undo send, undo discard | Taken back, all of it. | Compared when the time is over, not when it began. | Opening takes it back. | Send: goes. Discard: is done at the next start. | Waits for the account. |
| An opening | Discard and Close end it. | Read again when it is newer. | `Raise`, by draft and by message alike. | Nothing was changed. | `NotOpened`. |
| Looking after a sending without an answer | "Needs you", at any time. | What went is compared with what is here. | Shows it as unsure. | Looked for again. | Waits for the account. |

What a task finds out is told to the hub before the task asks for anything else. The rule comes from that test: a mail was sent from another device, the request
that made the new draft of it was turned away, and with the task went the knowledge, so the next attempt sent it a second time. The hub writes down
what follows ("Already sent from another device") first, and only then parts the draft from the server's copy. `ChangedElsewhere` is said as soon as this computer has ours as a draft of its own, before
the server has it: the other version is untouched by then, `SaveState` says where ours is, and a toast that waited for the upload would be lost if
my-mail ended before it.

`DraftState::copying` names the files Send and Close wait for. While there are any the window can be written in; without one
the next text is the last, so from the moment of Send, Close or Discard its fields take no more keys until the core says that the mail
stays (`Blocked`, `Asked`, `CannotKeep`, a `SaveState` that failed, or after Send `ChangedElsewhere` without `still_draft`: what another
device sent is not sent again unasked). `ChangedElsewhere` with `still_draft` stops nothing: Send, Close and Discard go on, and so do the locked fields. A recipient who is half typed
is told as `Edited`, so that the core asks for the rest before the mail goes.

The last look and the request after it are asked with a token and a place among the mailbox's requests that were got before the look (`in_hand`), so nothing is waited for
in between; `/send` leaves within 3 seconds of the look or not at all, and a look that took longer than that is repeated once. A message's text and addresses are two requests and
are asked for again when their dates differ (`whole_message`). After a message went it is compared once more with what the last look saw; `Notice::SentChanged` says when it went with
a change of another device.

Three gaps are left, and none can be closed from here: what another device does between the last look and the request right after it (Graph has no "only if
unchanged"), a file it adds to an answer in the moment in which the server makes it when it is the very file of the original that does not go along (told by its content), and the key pressed between the end of a copy and the moment the window hears of it.

**How long a text may be.** To be sent, 8 MiB of the editor's HTML; to be kept, 24 MiB; and never more than 650 000 tags
(`MAX_EDITOR_TAGS`). The tags are what costs: 24 MiB of nothing but short paragraphs or line breaks took up to 4.5 GB and 50 s to read back, too
much beside a desktop on a computer with 8 GB. With this limit the worst text takes 500 MB for some seconds, and 24 MiB as
Qt's editor writes them (some 130 bytes around each paragraph) 200 to 350 MB and one to three (measured on 2026-12-23, release build). The editor's
own markup reaches 24 MiB before it has that many tags, so an ordinary text only ever meets the first two limits. Over a limit for keeping,
the user is told at once (`CannotKeep`), and what was kept before stays.

**To try in the live run.** Four answers of Microsoft Graph are not in its documentation, and the core is written so that none of them can do harm:
- *Sending a message that was sent already.* Assumed is a refusal (400, 403, 404 or 409); after any refusal the message is looked for, and only one that is still a draft
  counts as refused. Should Graph take it (202), only the moment between the last look and the request is left for it.
- *`If-Match` on `PATCH`* with the message's `@odata.etag` or `changeKey`: Microsoft's page about updating a message does not mention it. If Graph honours it (412), it
  closes the gap between the look and the write; the core treats a 412 as a conflict already.
- *Files of a message that was sent*: whether `POST` and `DELETE` of an attachment, and the last range of an upload session opened before, are
  refused or change what is in Sent Items. The core assumes the worse, and looks before each. Try all three on a message sent from another device.
- *Whether a body reads back the same* each time, and whether an attachment changes `lastModifiedDateTime`: the comparison goes by the content and needs the first.

In §9.7 only the form of these names changed; everything else there is served as it was written.

### 9.13 The interface of Settings, automatic replies and what is around them (M7)

Written on 2026-12-22 from the approved boards (M7Settings, M7OutOfOffice, M7Leftovers; DESIGN §3.18–§3.26), before
the bridge. The stand-ins in `app/qml/tests/mock/` have exactly this, `tests/qml.rs` (`the_m7_contract_is_kept`) compares
these tables with them and with the views that draw the rows, and `tst_SettingsPages`, `tst_SettingsAbout`,
`tst_SettingsReplies`, `tst_Notices` and `tst_MessageWindow` define the behaviour the bridge keeps. The commands and events
behind it are in §9.11.

Every sentence, date, time and size is written in Rust. A setting applies at once and its property changes when the core
has taken it; there is no Save except for automatic replies, which other people see. Lists of choices are fixed in the
views (they are the board's words), and an index is a place in them. Names, addresses and what a link asked for are
untrusted, plain text. Invokables given a row or a place that does not exist do nothing.

**`Preferences`** (`QObject`): Settings → Appearance and Mail.

| Member | Kind | Meaning |
| --- | --- | --- |
| `theme`, `setTheme(index)`, `themeNote` | `int` property, invokable, `QString` property | System, Light, Dark. The note says what "System" gives now. |
| `accentNames`, `accentColours`, `accent`, `setAccent(index)`, `accentNote` | `QStringList` properties, `int` property, invokable, `QString` property | "System" and the ten of DESIGN §2.3, each with its base colour (`#rrggbb`; empty for the desktop's). |
| `density`, `setDensity(index)` | `int` property, invokable | Comfortable, Compact. The same setting as in Sort and view. |
| `textSizeText`, `canTextShrink`, `canTextGrow`, `stepTextSize(step)` | `QString` and `bool` properties, invokable | "100%", in steps of 10 from 90 to 150. |
| `textSize`, `textSmallest`, `textLargest`, `textStep` | `int` properties | The same as numbers: a screen reader reads the value and its ends. |
| `motion`, `setMotion(index)` | `int` property, invokable | As the desktop, Reduced, Full. |
| `darkMessages`, `setDarkMessages(on)` | `bool` property, invokable | Messages with colours of their own are darkened in the dark theme. |
| `desktopTitleBar`, `canUseDesktopTitleBar`, `setDesktopTitleBar(on)` | `bool` properties, invokable | Offered on X11, and on Wayland where the compositor has `zxdg_decoration_manager_v1` (`app/src/decorations.rs` asks once). `Session.ownTitleBar` is what the windows follow. |
| `open()`, `close()` | invokables | The Mail page is seen: the space is counted then, and what is free. |
| `conversations`, `setConversations(on)`, `previews`, `setPreviews(on)` | `bool` properties, invokables | The same settings as in Sort and view. |
| `markRead`, `setMarkRead(index)` | `int` property, invokable | When it is opened, after 3 seconds, never by itself. |
| `afterMove`, `setAfterMove(index)` | `int` property, invokable | The next message, the one before, the list. |
| `focusedAccounts`, `focusedAddresses`, `focusedOn`, `setFocused(account, on)` | lists, one entry for each account that can have it, invokable | It is a setting of my-mail, so it never waits for a connection. |
| `sendersText` | `QString` property | "3 people or addresses". |
| `keepFor`, `setKeepFor(index)` | `int` property, invokable | 1 month, 3 months, 1 year, everything. |
| `keepText` | `QString` property | What opens without a connection: newer mail; after "Free up space", what came after that, until a time is chosen or the time kept has passed. |
| `spaceText`, `spaceWarning`, `canFreeSpace`, `freeSpace()` | `QString` properties, `bool` property, invokable | What each account takes and what is free; the warning when little is left. |

**`PictureSenders`** (`QAbstractListModel`): the senders whose pictures are always shown.

| Role | Type | Meaning |
| --- | --- | --- |
| `name`, `initials`, `address` | `QString` | Without a name the address stands in its place, and "No name in the message" in that of the address. |
| `whenText` | `QString` | "Allowed 3 December". |

| Member | Kind | Meaning |
| --- | --- | --- |
| `state` | `QString` property | `none`, `rows` or `not-found`. |
| `emptyText` | `QString` property | The words in place of the rows. |
| `canSearch`, `search(text)` | `bool` property, invokable | There are enough of them to need it. |
| `removeRow(row)` | invokable | At once; the toast has Undo. |

**`Shortcuts`** (`QObject`): every command with its keys, for the sheet (`?`) and for Settings → Keyboard. While the window of a message is
in front, only the keys that work there.

| Member | Kind | Meaning |
| --- | --- | --- |
| `groups` | list of objects | `title`, `column` (0–2, in the sheet) and `rows`: `name`, `keys`, `marks` (the letters found, "2+4", as in the palette) and `note` ("also: mark", when another word of the command was found). |
| `search(text)`, `emptyText`, `countText` | invokable, `QString` properties | Names, other words and keys are searched. "No shortcut matches …"; "3 shortcuts", empty without a search. |
| `paletteKeys` | `QString` property | The palette's key, for the sentence that leads to it. |

**`About`** (`QObject`): Settings → About.

| Member | Kind | Meaning |
| --- | --- | --- |
| `versionText`, `sourceText`, `madeWithText` | `QString` properties | "Version 1.0.0 · Flatpak", or "Version 1.0.0" alone where how it was installed is not known; the address without "https://"; "Qt, SQLite, Ubuntu Sans and 214 Rust libraries". |
| `newsSign`, `newsTitle`, `newsText`, `askText`, `urgent`, `pageText` | `QString`, `bool` properties | The row about new versions: its sign and words, those of its button, whether an old version is spoken of, and the button that leads to the new one's page. |
| `ask()`, `cancel()`, `openNewest()` | invokable | GitHub is asked (`https://api.github.com/repos/dogusp/my-mail/releases/latest`) **on this press and at no other time**; nothing is sent but the request, and nothing is downloaded. How old a version is needs no question: the day of its release is built in (`RELEASED`). |
| `announcement(text)` | signal | What came of it, for a screen reader. |
| `enter()`, `leave()` | invokable | The page is shown, or left. |
| `copyDetails()` | invokable | `AppCommand::QueryDetails`, onto the clipboard. |
| `openSource()`, `openReport()` | invokables | In the browser; the report carries nothing but the empty form. |

**`Licences`** (`QAbstractListModel`): my-mail's own licence and those of what it is made with.

| Role | Type | Meaning |
| --- | --- | --- |
| `name`, `licence` | `QString` | "Qt", "LGPL 3". |

| Member | Kind | Meaning |
| --- | --- | --- |
| `currentRow`, `selectRow(row)`, `text` | `int` property, invokable, `QString` property | The one whose text is shown. |
| `show(own)` | invokable | Before the page opens: my-mail's own licence, or the list from its top. |

**`Replies`** (`QObject`): Settings → Automatic replies, for one account at a time.

| Member | Kind | Meaning |
| --- | --- | --- |
| `accountTitles`, `accountsOn`, `account`, `selectAccount(index)` | lists, `int` property, invokable | The accounts that can have them; `accountsOn` draws the dot. With one there are no tabs. |
| `open()`, `close()` | invokables | The page is seen; it is not any more. |
| `state` | `QString` property | `form`; `fixed`, the form that cannot be changed now (offline); or a page instead, never a form that may be wrong: `loading`, `failed`, `not-allowed`. |
| `pageTitle`, `pageNote`, `pageAction` | `QString` properties | The words of that page and its button, empty for none. |
| `notice`, `noticeKind`, `noticeAction` | `QString` properties | The bar over the form; the kind is `info`, `offline`, `warning` or `error`. |
| `act()` | invokable | The page's button or the bar's: whichever is there. |
| `mode`, `setMode(index)`, `modeNote` | `int` property, invokable, `QString` property | Off, On, Between two dates. |
| `fromDay`, `fromTime`, `untilDay`, `untilTime`, `zoneText`, `dateProblem` | `QString` properties | As written on the buttons, and what is wrong with them. |
| `day`, `times`, `zones` | objects | `RepliesDay`, `RepliesTimes`, `RepliesZones`. |
| `textNames`, `text`, `selectText(index)` | `QStringList` property, `int` property, invokable | Whose text is edited: none for a personal account, which has one text. |
| `html`, `setHtml(text)`, `contentReplaced()` | `QString` property, invokable, signal | The text. The editor loads it when `contentReplaced` says so and never after its own change, nor when a reading changed only something else (2026-12-23); where another device changed this text, the caret stays at its place. What is typed at that moment stands, and is handed over (`setHtml`), which is taken whatever the page shows. |
| `leaving()` | signal | Another account comes now: the editor hands over what was typed (`setHtml`) before that. |
| `audience`, `setAudience(index)`, `unheardText` | `int` property, invokable, `QString` property | Anyone, only contacts, nobody; the sentence in place of the text when nobody gets it. |
| `narrowedText` | `QString` property | Whom Google narrows the replies to; empty otherwise. It is set there, and my-mail leaves it as it is. |
| `canCopyOther`, `copyOther()` | `bool` property, invokable | The organisation's text for everyone else. |
| `textMissing`, `pastedInPart()` | `QString` property, invokable | As in `Draft`. |
| `saveText`, `canSave`, `save()`, `saving` | `QString` and `bool` properties, invokable | "Turn on" or "Save changes"; empty when there is nothing to save. "Off" is saved at once by `setMode(0)`, as the reminder's "Turn off" is. |
| `canDiscard`, `discard()` | `bool` property, invokable | |
| `footText`, `footKind` | `QString` properties | The line at the foot, with a check (`on`), an `info` mark (`note`) or none. |
| `datesRefused()` | signal | `save` found the dates wrong: the focus goes to them. |
| `announcement(text)` | signal | Saved, turned off, refused. |

**`RepliesDay`** (`QObject`): the month under a date. It is `TimeChoices`' month (§9.6), where the days before today cannot be
chosen.

| Member | Kind | Meaning |
| --- | --- | --- |
| `monthTitle`, `weekdays`, `days`, `date`, `dateSpoken`, `canGoBack`, `canGoForward`, `stepMonth(step)`, `chooseDate(date)`, `moveDate(days)`, `moveInWeek(toEnd)`, `moveMonth(step)` | as in `TimeChoices` | |
| `open(end)` | invokable | `from` or `until`. |
| `takeDay()`, `finished()` | invokable, signal | Enter; a day was taken. |

**`RepliesTimes`** (`QAbstractListModel`): the half hours of a day, and any other time that is typed.

| Role | Type | Meaning |
| --- | --- | --- |
| `time` | `QString` | "17:00", in the user's clock. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `open(end)` | invokable | `from` or `until`. |
| `value`, `type(text)`, `problem` | `QString` property, invokable, `QString` property | What is in the field, and what is wrong with it. |
| `markedRow`, `markedText`, `moveMark(step)` | `int` and `QString` properties, invokable | The marked one; the field keeps the focus. |
| `choose(row)`, `take()`, `finished()` | invokables, signal | A row, or Enter in the field. |

**`RepliesZones`** (`QAbstractListModel`): the time zones that match.

| Role | Type | Meaning |
| --- | --- | --- |
| `heading`, `separated` | `QString`, `bool` | A heading above this row, a line above it. |
| `city`, `marks`, `note` | `QString` | "Lisbon", the letters found, "UTC+0 · one hour earlier". |

| Member | Kind | Meaning |
| --- | --- | --- |
| `open()`, `search(text)`, `emptyText` | invokables, `QString` property | It starts with this computer's and the mailbox's. |
| `markedRow`, `markedText`, `moveMark(step)` | `int` and `QString` properties, invokable | |
| `choose(row)`, `finished()` | invokable, signal | |

**`Notices`** (`QObject`): what the main window reminds of. `ListNotices` draws the bars over the list, `MailLinkDialog`
"Show me how", `MailLinkWaiting` the line on the first start, `ReadingFirstDays` the five keys.

| Member | Kind | Meaning |
| --- | --- | --- |
| `keyringText`, `keyringAction`, `actOnKeyring()` | `QString` properties, invokable | The keyring is locked, still locked, or there is none (DESIGN §3.48), with "Unlock…" or "Try again", which send `UnlockKeyring`. The core sees it before the window is there, so `QueryAccounts` is answered with it too while it is not open. Empty: no bar. |
| `warnsOfQuestion`, `leaveKeyring()` | `bool` property, invokable | The card before macOS asks for the password after an update (`KeychainDialog`, DESIGN §3.46). "Continue" is `actOnKeyring()`, everything else "Not now". The credential store of the system says that it would ask (`asks_about_new_version`): its keychain is open and our entry can't be read without a question, as macOS knows a program without a paid signature by the hash of its code. The core then tells `KeyringState::NewVersion` in place of `Locked`; nothing brings the question up before "Continue". Never on Linux and Windows. |
| `repliesText`, `repliesAction`, `actOnReplies()` | `QString` properties, invokable | "Automatic replies on until Thu 08:00" and "Turn off"; with several accounts "Automatic replies are on in Work and Personal." and "Show". Empty: no bar. |
| `showReplies()`, `repliesPageRequested()` | invokable, signal | The words, and "Show": the core chooses the account and the window opens Settings there. |
| `mainWindow` | `bool` property | The main window is wanted: not while only a mail link's writing window is, which started my-mail. |
| `keyText`, `keyAction`, `keyCanWait`, `actOnKey()`, `keyLater()` | `QString` and `bool` properties, invokables | The bar about a key without a backup, or one that ends: its words, its button, and whether "In a month" is offered. |
| `askMailLinks`, `answerMailLinks()` | `bool` property, invokable | The question; "Show me how" and × both answer it for good. |
| `linkCommand`, `copyLinkCommand()`, `tryMailLink()` | `QString` property, invokables | |
| `waitingText` | `QString` property | "Your message to … opens when an account is added.", empty when no link waits. |
| `teachKeys`, `taughtKeys`, `keyUsed(commandId)`, `gotIt()` | `bool` property, list of `name` and `keys`, invokables | The window tells which command's key was pressed; the core counts them. |

**`DraftNotes`** (`QObject`, one for each draft): what its writing window says over the text (`ComposeRecovery`).

| Member | Kind | Meaning |
| --- | --- | --- |
| `draftId` | `QString` property | The draft, set by the window as in §9.7. |
| `recoveredText`, `dismissRecovered()` | `QString` property, invokable | After a crash. It also goes when typing goes on. |
| `otherVersionText`, `showOtherVersion()`, `keepThisVersion()` | `QString` property, invokables | Changed on another device too. It stays until one is chosen. |
| `linkText`, `dismissLink()` | `QString` property, invokable | The link wanted to attach a file. |

**`DraftProtection`** (`QObject`, one for each draft): whether it is encrypted, and what is said about that (`ComposeEncrypt`, `ComposeProtection`;
DESIGN §3.40). What it says is the core's (`WritingProtection`): a view never decides that something may go out.

| Member | Kind | Meaning |
| --- | --- | --- |
| `draftId` | `QString` property | The draft, set by the window as in §9.7. |
| `can` | `bool` property | The account has a key. Without one there is no Encrypt. |
| `mode`, `setMode(mode)` | `QString` property, invokable | `none`, `signed` or `encrypted`: what the user chose last, at once. |
| `signs` | `bool` property | It is signed without anybody having chosen that ("Sign every message"): the switch is off at `signed` then, and goes back to it. |
| `always`, `canAlways`, `setAlways(on)` | `bool` properties, invokable | "Always encrypt to these people"; it can be chosen when all of them can read it. |
| `bar` | `var` property | The bar under the tools: `icon`, `tone`, `text` (empty for none), `actions` (`{action, text}`, two at most), `dismiss`, and for our own key `asks`, `busy`, `piece`, `problem`. |
| `quote` | `var` property | The notice above the quote of an encrypted message, or in place of one that was left out; the same parts and `title`. |
| `act(action)` | invokable | One of those buttons. |
| `unlock(passphrase, kept)` | invokable | Our key's passphrase. `piece` is another one once it was used, so the field empties. |
| `barWanted()` | signal | Send stopped there: the bar gets the keyboard. |
| `helpWanted(what, address, name, key)` | signal | Something outside the bar: `files`, `settings`, `find` for the key of this person, or `compare` for the one that is called `key`. |

**`OpenMessages`** (`QAbstractListModel`): the messages with a window of their own (`OpenWindow`, `CloseWindow`).

| Role | Type | Meaning |
| --- | --- | --- |
| `windowId` | `QString` | Its window. |
| `reading` | object | Its own `Reading` (§9.5), which lives as long as the row. |
| `replyDraft` | `QString` | The answer written in it (§9.7), empty for none. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `close(windowId)` | invokable | The user closed it. The core also removes the row after Archive, Delete and Move, and leaves it when that happened elsewhere. |
| `setActive(windowId, active)` | invokable | It came to the front, or left it. `Commands`, `Actions` and the pickers are the main window's: they act on the message of the window in front, and their windows listen only then. |
| `raiseRequested(windowId)` | signal | The message has a window already. |
| `windowWidth`, `windowHeight`, `keepSize(width, height)` | `int` properties, invokable | The size of the last one that was changed, kept over a restart; 0 before there is one. |

**`Rules`** (`QAbstractListModel`): Settings → Rules, one account at a time (`RulesCommand`, `RulesEvent`, §9.11). Every change to a rule goes
through it, the editor's too: the first one at Microsoft is answered with `Warn`, is kept, and is sent again after "Change rules".

| Role | Type | Meaning |
| --- | --- | --- |
| `title`, `line` | `QString` | Its name over what it does. Without a name the sentence stands in its place, and `line` is empty. |
| `problem` | `QString` | What is wrong with it, under it. |
| `spokenText` | `QString` | "Travel, rule 1 of 5, from Green Line Travel, move to Travel, on". |
| `isOn`, `canSwitch` | `bool` | Its switch. |
| `isLocked` | `bool` | Made elsewhere, with parts my-mail can't show: a lock in place of the grip, "On" in place of the switch. |
| `canMove`, `canMoveUp`, `canMoveDown` | `bool` | It has an order. Rules at the server stay before those that run here, and at Google there is none. |
| `canEdit`, `canRun`, `canDelete` | `bool` | The entries of its menu. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `accountTitles`, `account`, `selectAccount(index)` | `QStringList`, `int` properties, invokable | The accounts by name, and which one is shown. |
| `state`, `pageTitle`, `pageNote` | `QString` properties | `reading`, `failed`, `none` or `rules`, and the words in place of the list. |
| `server` | `QString` property | `microsoft`, `google`, or empty when all rules run here. |
| `canAdd`, `newRule()` | `bool` property, invokable | "New rule…". |
| `noticeKind`, `notice` | `QString` properties | The bar over the list: `offline`, `forbidden`, `refused` (Try again, Edit), `failed` (Try again), or empty. |
| `foot`, `offNote` | `QString` properties | Under the list: where and when they run; that rules of Google's which are off are only here. |
| `open()`, `close()` | invokables | The page is seen, or not any more: the core reads only for a page that is. |
| `edit(row)`, `setOn(row, on)`, `moveRule(from, to)`, `runNow(row)`, `remove(row)` | invokables | A rule that is moved is at its new place at once and goes back when the core doesn't take it. |
| `tryAgain()`, `editRefused()` | invokables | The bar's buttons. |
| `warningAsked()`, `answer(change)` | signal, invokable | "Rules in Outlook may be lost", and what was pressed. |
| `announcement(text)` | signal | "Travel is now second of 5". |

**`RuleEditor`** (`QObject`): the editor of a rule and its short form (`RulesHost`). After each change the core says where the rule would run, what
is wrong with it (`Check`) and which messages it would catch (`Find`, one question at a time). `tests`, `exceptions` and `actions` are arrays of
lines: `what` of `whats`, `how` of `hows` (empty: no such field), `field` (`none`, `text`, `choice`, `folder`), `text`, `placeholder`, `choice` of `choices`,
`mistake` under it and `wrong`. The views name a line by its group (`test`, `exception`, `action`) and place.

| Member | Kind | Meaning |
| --- | --- | --- |
| `page`, `title` | `QString` properties | `like`, `editor`, or empty while neither is open. |
| `name`, `writeName(name)`, `sentence` | `QString` property, invokable, `QString` property | What it is called; without a name it is called what it does. |
| `oneIsEnough`, `chooseOneIsEnough(isEnough)` | `bool` property, invokable | "one of these" in place of "all of these". |
| `tests`, `exceptions`, `actions` | array properties | The lines. |
| `addLine(group)`, `removeLine(group, line)` | invokables | A line more, or less. |
| `chooseWhat(group, line, what)`, `chooseHow(group, line, how)`, `writeText(group, line, text)`, `choose(group, line, choice)` | invokables | The fields of a line. What is typed is never guessed: a size is a whole number, plain or with the thousands apart as the system writes them, in KB or with MB behind it; an address has to be one; quotes have to be closed. Anything else marks the field and is not saved, nor is what no message can have (`RuleTest::can_match`, `RuleMistake::CannotMatch`: "*@example.com", two addresses in one, "at most 0 KB"): a condition would do nothing, an exception would protect nothing. People may have "," or ";" between them, and "Green Line <green@example.com>" gives the address. From "is" to "has" and back, what can be said that way too goes along; otherwise the field is empty. Somebody Microsoft names by an address of Exchange's own ("/o=…/cn=…") is shown by name and goes back as they came; no rule on this computer can be about them. |
| `chooseFolder(line)` | invokable | The folder of this action is chosen next, with `FolderPicker.open("choose")`. |
| `everyMessage`, `actionMistake` | `QString` properties | Said where there is no condition; nothing is chosen to be done. |
| `stops`, `canStop`, `chooseStops(stops)` | `bool` properties, invokable | "Then no other rule"; not at Google. |
| `notice`, `noticeAction`, `settle()` | `QString` properties, invokable | Why it doesn't run at the server, or nowhere; the button takes that line away. |
| `runsText`, `runsAtServer` | `QString`, `bool` properties | Where it will run. |
| `alsoText`, `also`, `chooseAlso(also)` | `QString`, `bool` properties, invokable | For the messages in the Inbox too. |
| `canShowFound`, `foundShown`, `showFound(shown)`, `foundTitle`, `found`, `foundMore` | properties, invokable | "Show them": `from` and `subject` of the first four. |
| `fromText`, `fromOn`, `wordText`, `wordOn`, `folderText`, `tick(what, on)` | properties, invokable | The short form: `from` and `word`. |
| `more()` | invokable | The same rule in the whole editor. |
| `canSave`, `save()`, `close()` | `bool` property, invokables | `close()` with changes is told with "Changes discarded" and Undo. |
| `opened()`, `finished()` | signals | It opens, or `page` is another one; it is saved, or its account is gone. |
| `refused()` | signal | Something is wrong: the first such line gets the keyboard. |
| `announcement(text)` | signal | Where it runs is another place now. |

**In the objects of other sections.** `Actions.folderEntries(row)` (§9.6) also answers for accounts, favourites, All inboxes and the
empty space under the folders (-1), and an entry may have `available: false`: it is shown and cannot be used now. For a long conversation
(`Shown::folded`, §9.11) `Reading` has the sentence of `ConversationLine`, a row for `ConversationMore` and the sentence of
`ConversationMissing` (§9.5: `countText`, `moreText`, `missingText`), `orderText` with `turnRound()`, and `heading` for the date headings. `Messages` has `moreText` and `showMore(row)` (§9.3) for `ConversationListMore`, which stands under the last message shown.

### 9.14 The interface of the calendar

Written from the approved boards (DESIGN §3.27 to §3.31). `CalendarView`, `CalendarDay` and `CalendarDate` stand on the calendar's hub (`calendar::view`): it
knows the days, what stands where, what is chosen and the present time. The bridge (`calendar_view.rs`, `calendar_rows.rs`, `calendar_text.rs`) joins them
into pieces and writes the words; QML turns minutes, columns and lanes into places. **No pixels in Rust, no dates in QML.** Titles, places and names are
what others wrote: plain text, as in §9.5. Rows are known by their event and day, so that a change touches only what changed.

An answer with a smaller request number than the last one is old and dropped; the same number comes again whenever something changed. The hub ticks, not
the interface.

`CalendarScreen` can stand without some of its objects (`null`), and their lines, keys and panels are not there then. Its stand-ins in `app/qml/tests/mock/` have more than the tables below for that reason, and
`tests/qml.rs` names what. The agenda view shows `Agenda` and `AgendaDetails` (§9.10), whose rows are known by keys of their own.

**A change** is one act (`calendar::Act`) with what the user agreed to so far. The core does it, asks something first or says why not, and the bridge
(`calendar_change.rs`) keeps that conversation: one at a time, the others wait for their turn, and an answer to an older request is none. What was agreed
to holds for the change that was asked about and is never sent by itself. **Undo** counts down in the toast (`Toasts`, §9.4) by the core's time, and is the core's to
grant. A dropped event stands where it was dropped until the core answered, also while a question is open, and goes back when nothing came of it. Where a
drag would lead is worked out by the functions that carry it out (`calendar::pulled`, `nudged`), so that it lands where it was shown.

**Nobody is said to be told who isn't** (2026-12-25). Where the calendar's server certainly tells nobody, nothing is asked: my-mail writes to the guests itself
("The mails to guests" in §5). Asked is only where the server doesn't say who does it (`telling.rs`). Where nobody can say whether the server told them, `CalendarEvent::After`
says so with `Told::Unknown`: a toast leads to the event, which keeps the sign `warning` (`Row::is_untold`) and a notice with two ways on (`event_details_view.rs`).
"Send it by mail" is `CalendarCommand::TellByMail`, answered with `NotMailed` when nothing could be queued; "Leave it" is `Seen`, which leaves what is still to be said of a cut series, or `LeaveUntold` where
nobody knows what the change was and nothing could be sent.
Whoever a mail was held back from (`After::held`, "The mails to guests" in §5) is named in a toast and a notice, whose "Send anyway" is `TellReadably` with
these people. `TellingAsks` is a question of `CalendarQuestion` like the others, asked in the window "Send it by mail" was pressed in, or over the main
window, whatever is shown there.

**Keys.** Mail's commands have some of the calendar's keys (`Ctrl+N`, `Delete`, `F2`, `Ctrl+Shift+V`, `Ctrl+O`, `Ctrl+.`, zoom), and a window hears its shortcuts before
the item with the keyboard does. `CalendarScreen` therefore claims them (`Keys.onShortcutOverride`) while the keyboard is in the calendar. Which key is whose is
the core's to say (`commands::PLACE_KEYS`, asked with `Session.placeAction`); `crates/core/tests/shortcuts.rs` fails when the calendar, the contacts or the rules
do something that the list of shortcuts doesn't have, or the other way.

**`CalendarView`** (`QAbstractListModel`): what is drawn; an event of three days in two weeks of a month is two rows.

| Role | Type | Meaning |
| --- | --- | --- |
| `piece` | `QString` | `block` (among the hours), `bar` (whole days), `line` (month), `mark` and `mark-bar` (narrow month), `more` ("+2", "+3 more"), `more-bars` ("2 more" over the hours). |
| `eventKey` | `QString` | The same for all pieces of an event; empty for a "more". |
| `week`, `day`, `days`, `lane` | `int` | Its week in a month, its first column, how many it covers, its row from the top. |
| `topMinute`, `bottomMinute` | `int` | The room it takes, in minutes since midnight. |
| `from`, `until` | `int` | Its true time on this day. |
| `column`, `wide`, `columns` | `int` | Beside others: its column, how many it takes, how many there are. `column` is its place among the marks in a narrow month. |
| `crowded` | `bool` | It shares its day with a "+2". |
| `fromEarlier`, `goesOn` | `bool` | It is cut at that end. |
| `title`, `timeText`, `rangeText`, `placeText` | `QString` | "10:00", "10:00–10:15"; on a day of 25 hours with the zone. |
| `shape`, `colour`, `meaning` | `QString` | The calendar's look, and how the time is meant. |
| `over`, `current` | `bool` | It is over; it is the chosen event. |
| `signs` | `QString` | Names of icons from left to right, separated by spaces. |
| `moreText`, `spokenName` | `QString` | "+2"; the sentence of DESIGN §3.30. |
| `held`, `movable` | `QString` | `lifted` at its old place and `new` at the one it is dragged to; `move` where a drag moves it. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `state`, `pageTitle`, `pageNote`, `pageAction`, `pageActed()` | `QString` properties, invokable | `loading`, `ready`, or a page: `offline` (nothing is here yet), `none` (no account has a calendar). |
| `view`, `titleText`, `weekText` | `QString` properties | `day`, `work-week`, `week`, `month`, `agenda`; "14–18 December 2026", "Week 51". |
| `days` | list of objects | `key`, `number`, `label`, `weekday`, `today`, `work`, `outside`, `spoken`, and `clockFrom`, `clockUntil`, `clockText` for the hour that is missing or comes twice. |
| `weeks`, `hours`, `secondHours`, `zoneHere`, `zoneThere` | `QStringList` and `QString` properties | The names at the sides; the weeks are empty where their numbers are not shown, the second hours for none. |
| `weekNumbers`, `setWeekNumbers(on)` | `bool` property, invokable | "Week numbers" in the menu, which is the setting. |
| `workFrom`, `workUntil`, `hourHeight`, `canGrow`, `canShrink`, `lanes` | properties | Minutes; the height before the text size; the rows over the hours. |
| `nowDay`, `nowMinute`, `nowText` | properties | The present; -1 when it is on none of the days. |
| `emptyText`, `widestTime`, `marks`, `bars` | properties | "Nothing this week. Click a time to add something, or press Enter there."; the width of the hours' column; the narrow month; `{ id, icon, text, actions }` under the view bar: an account to sign in again, and series that aren't shown in full (`SeriesInPart::missing`) while a day they are missing on is on screen. |
| `currentRow`, `cursorDay`, `cursorFrom`, `cursorUntil`, `cursorSpoken` | properties | The chosen piece, or the chosen free time or day; -1 for the other one. |
| `setShown(shown)`, `setRoom(days, columns, lines, narrow)` | invokables | The calendar stands in the place of mail: the core tells the time (`AgendaCommand::Show`), no key acts on the mail behind it, notifications count that mail as unseen, and the status bar speaks of today. What has room. |
| `showView(view)`, `go(step)`, `goBy(what, step)`, `goToday()`, `tallerHours(step)` | invokables | `what` is `week` or `month`. |
| `move(direction, screen)`, `stretch(step)`, `openChosen()` | invokables | The keys; `screen` is how many minutes of the day are on it. |
| `open(row)`, `pressDay(day)`, `chooseDay(day)`, `openDay(day)` | invokables | The pointer on a piece, and on a day of a month. |
| `pressTime(day, minute)`, `pullTime(day, minute)`, `releaseTime()`, `letGoTime()` | invokables | The pointer on free time; the core makes half hours of it. |
| `barActed(bar, action)` | invokable | "Sign in", "Show event", which opens its window, and "Show which" (`opens: true`): `menu` has the titles when it returns, and `runMenu("series-1")` opens the second. A series that was changed while it was cut (`split-<id>`) has two buttons: `what` opens the dialog of `CalendarQuestion`, `dismiss` sends `CalendarCommand::SeenCut`. |
| `newEvent()`, `typeTitle(text)` | invokables | `Ctrl+N`, and a letter or digit in the grid, which begins an event; false for anything else. |
| `newMeeting()` | invokable | `Ctrl+Shift+Q`: the form, beginning with the people, at the chosen time or the next full hour. |
| `rename()`, `acceptTitle(text)`, `cancelTitle()`, `editRow`, `editText`, `editProblem` | invokables, properties | The title of the chosen event in its place; `editRow` is -1 while none is typed. "Give the event a title." |
| `deleteChosen()`, `moveToCalendar()`, `openWindow(row)` | invokables | `Delete`, `Ctrl+Shift+V`, `Ctrl+O` and a double click. An event has one window (`EventWindows`); what was written and not sent opens its form instead, and time that is only known as taken (`CalendarRights::see_details`) the quick look. |
| `openMenu(row)`, `runMenu(id)`, `menu` | invokables, property | The lines `{ id, text, icon, keys, enabled, note, group, destructive, checked }` of a piece's menu; -1 for free time. |
| `grab(row, day, minute, atEnd)`, `dragTo(day, minute, fine)`, `drop()`, `putBack()`, `dropOnCalendar(id)` | invokables | The pointer moves an event, or its lower edge; `fine` for steps of five minutes. |
| `nudge(what)` | invokable | `earlier`, `later`, `day-before`, `day-after`, `shorter`, `longer`: the first one takes the chosen event, `drop()` puts it down. |
| `dragging`, `dragDayText`, `dragTimeText` | properties | Where it is meanwhile. |
| `lookRequested(row)`, `quickRequested(row)`, `targetRequested()` | signals | The quick look, the panel for a new event and "Move to a calendar…" open, each at its piece. |
| `pieceAt(row)`, `topAt(row)`, `bottomAt(row)` | invokables | Read a row. |
| `keyMoved()`, `revealRequested(minute, atThird)`, `dayListRequested(row)`, `accountWanted()`, `announcement(text)` | signals | What the keys came to is brought on screen; the hours scroll; the list of a day opens at a piece (-1: in the middle); "Add a calendar account". |

**`CalendarDay`** (`QAbstractListModel`): everything one day has.

| Role | Type | Meaning |
| --- | --- | --- |
| `piece`, `title`, `timeText`, `rangeText`, `placeText`, `shape`, `colour`, `meaning`, `over`, `signs`, `current`, `fromEarlier`, `goesOn`, `spokenName` | | As above; `piece` is `bar` or `line`. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `title`, `currentRow` | properties | "Tuesday 15 December". |
| `move(step)`, `open(row)`, `openDay()`, `close()` | invokables | `move` stops at the ends; `openDay` shows the day alone. |
| `finished()` | signal | The list closes. |

**`CalendarSearch`** (`QAbstractListModel`): what a search among the events found (2026-12-25), in the agenda's list (`CalendarResults`, `AgendaList`).
It is a search as the box and the filters know one (§9.10, `Search`), and a list as `Agenda` is.

| Role | Type | Meaning |
| --- | --- | --- |
| `kind` | `QString` | `part` ("Coming up", "Earlier"), `day` ("Today", "Friday 18 December"; in another year with the year), `all-day` or `event`. |
| `title`, `start`, `end`, `place`, `online`, `past`, `current`, `groupEnd`, `spokenName` | | As in `Agenda` (§9.10). An event that lasts several days stands under its first. |
| `overlap`, `joinable` | `QString`, `bool` | Always empty and false: only the agenda says them. |
| `shape`, `colour` | `QString` | How its calendar looks. |
| `marks`, `placeMarks` | `QString` | What matched in the title and the place, as `start+length` pairs in UTF-16 units. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `text`, `setText(text)`, `active`, `close()` | properties, invokables | As in `Search`: the view stays until the first answer is there, and the results until the next one is. Only the last question is answered. Going anywhere in the calendar, or leaving it, closes the search. |
| `title`, `countText`, `footText` | `QString` properties | "Results for “planning”", "4" or "200+"; how far was searched, or that there are more. |
| `state`, `pageTitle`, `pageNote`, `pageAction`, `tryAgain()` | properties, invokable | `rows` or `empty` with "No results for “plannign”"; that page has no button. |
| `filterIds`, `filterTexts`, `filtersSet`, `openFilter(id)`, `choiceTexts`, `choiceNotes`, `chooseFilter(id, index)`, `clearFilter(id)` | `QStringList` properties, invokables | `calendar` (those that are on, with their accounts) and `date` ("Today", "Next 7 days", "Next 30 days", "This year"). A calendar that is hidden meanwhile is no filter any more. |
| `recents`, `useRecent(index)`, `removeRecent(index)`, `clearRecents()` | `QStringList` property, invokables | The calendar's own; the core keeps them. |
| `widestTime`, `currentRow`, `selectRow(row)`, `nextRow(row, step)`, `setShown(shown)` | properties, invokables | As in `Agenda`. The chosen event is looked at in `EventDetails`, until another search or none. |
| `isMore(row)`, `showMore(row)`, `join(row)` | invokables | Nothing is folded here, and one joins from the event beside the list. |
| `revealRequested(row)` | signal | Another search: from the top. |
| `announcement(text)` | signal | "4 results for “planning”". The status bar says the same, with "Esc goes back to the week". |

**Behind it**: `CalendarCommand::Search`, `EndSearch` and `Recents`, `CalendarEvent::Found` and `Recents` (`my_mail_core::calendar`).

**`CalendarDate`** (`QObject`): going to a date.

| Member | Kind | Meaning |
| --- | --- | --- |
| `understood`, `problem`, `canGo` | properties | "Monday 4 January 2027", or "No date matches “xyz”". |
| `openWith()`, `setText(text)`, `go()` | invokables | |
| `finished()` | signal | |

**`SmallMonth`** (`QObject`): the month in the left pane (`CalendarPane`), which has the folders' place while the calendar is shown (2026-12-25).

| Member | Kind | Meaning |
| --- | --- | --- |
| `title`, `weekdays`, `weeks` | properties | "December 2026"; the first letters, in the order of the views' week; the weeks' numbers, empty where they are not shown. |
| `cells` | `QVariant` property | Five or six weeks: `{ number, today, outside, shown, spoken }`; `shown` is on screen in the view, `spoken` "Tuesday 15 December, today, week 51". |
| `cursor` | `int` property | The cell the keys are on. |
| `goMonth(step)`, `moveCursor(cells)`, `choose(cell)` | invokables | Look through the months without moving the view; show a day in the view that is open. |
| `announcement(text)` | signal | The day the keys are on now. |

It goes along with the view: an answer to a new request, or other days, brings their month. The same days once more, because an event changed, leave the
month where the user turned it to.

**`Calendars`** (`QAbstractListModel`): the calendars under it, by account (2026-12-25). They stand in the order their server gives; an account without
one has no row.

| Role | Type | Meaning |
| --- | --- | --- |
| `kind` | `QString` | `account` or `calendar`. |
| `name`, `spokenName` | `QString` | "Team events"; "Team events, Work, shown". |
| `provider`, `needsSignIn`, `expandable`, `expanded` | | Of an account: "Microsoft 365"; its calendars are there or folded away. |
| `shape`, `colour`, `shown`, `readOnly` | | Of a calendar: its look, its check box, its lock. |
| `waits`, `failed` | `bool` | Making, naming or deleting it hasn't reached the server; the server didn't take it, and its menu has "Try again" and "Discard". |
| `closed` | `QString` | "No access to this calendar any more", of a colleague's; empty while it can be read. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `setShown(row, shown)`, `setExpanded(row, open)`, `signInAgain(row)` | invokables | |
| `openMenu(row)`, `menu`, `runMenu(id, byKeyboard)` | invokables, property | The lines `{ command, text, keys, icon, group, destructive, available, reason, special, marked }`; what is off has its `reason`, and `special` is where the colours stand. `shared` opens `SharedCalendar`, `write` and `ask` a mail to the colleague. |
| `rowWanted(row)` | signal | The calendar of this row is to be seen, with the keyboard on its row; its account is unfolded. |
| `swatches`, `swatch`, `setColour(colour)` | properties, invokable | The eight colours `{ colour, name }`, the one in use, and another one for the calendar of the menu. |
| `rename(row)`, `acceptName(text)`, `cancelName()`, `editRow`, `editText`, `editProblem` | invokables, properties | A name typed in its row; `editRow` is -1 while none is. It stays open until the core took the name. "New calendar…" makes a row of its own for it. |
| `deleteRow(row)`, `answer(yes)` | invokables | `Delete`: asks, takes a colleague's out of the list, or says why not. |
| `questionTitle`, `questionText`, `questionDetails`, `questionRemark`, `questionAsked()` | properties, signal | The question before a calendar is deleted. It comes once more when more would be lost than was said. |
| `takes(row)`, `idOf(row)`, `dropText(row)`, `dropMarks(row)` | invokables | An event is dragged over it: "Move to Team events", for `CalendarView.dropOnCalendar`. |

**`SharedCalendar`** (`QAbstractListModel`): "Open a shared calendar…" (DESIGN §3.27; 2026-12-25). It opens and closes `SharedCalendarDialog`; its rows are
the people under the field, with the directory's line at their end.

| Role | Type | Meaning |
| --- | --- | --- |
| `kind` | `QString` | `person`; `ask-directory`, which asks the company's directory when it is chosen; `searching` and `nobody`, which are only read. |
| `name`, `address`, `initials`, `nameMarks`, `addressMarks` | `QString` | As in `Suggestions` (§9.7); of a line of the directory its words are the `name`. |
| `trailing` | `QString` | "Try again", at the directory's line. |
| `key`, `company` | `QString` | As in `Suggestions`. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `state`, `byKeyboard` | properties | `form`, `waiting` (the permission, in the browser), `busy`, `refused`, or empty: no dialog. How it was opened. |
| `accounts`, `account`, `setAccount(index)` | properties, invokable | "Work · alex@example.com": those that can open one. |
| `address`, `setAddress(text)`, `problem`, `canOpen`, `open()` | properties, invokables | What is typed, for which people are looked for on this computer; what is wrong with it or with what came of it; "Open". |
| `clear()`, `accept(row)` | invokables | Puts the people away; takes one, or asks the directory. |
| `permissionText`, `waitingText` | properties | The notice until the account has the permission; "Waiting for Microsoft…". |
| `title`, `words`, `personName`, `personInitials`, `personAddress`, `actions`, `act(id)` | properties, invokable | The later steps; their buttons are `{ id, text, kind }`. The `title` is empty in the form, and all of it stays while the dialog closes. |
| `close()` | invokable | Nothing goes on behind it: the browser and the server are no longer waited for. |
| `announcement(text)` | signal | A screen reader hears what the directory found, or what is wrong. |
| `cardWanted()` | signal | `SignIn` goes on with the sign-in, on its card (an administrator has to agree, the browser can't be opened…). |

The sign-in for a permission is `SharedCalendar`'s own: `SignIn` shows only the one it has the number of (`Shared::attempt`), until it takes this one over
(`SignIn::take_over`). Offline ends it, so that no browser opens by itself later.

**`CalendarSettings`** (`QObject`): Settings → Calendar (DESIGN §3.31; 2026-12-25). What the user chose is shown at once from the settings; what counts where
they chose nothing (the desktop's week, the mailbox's hours) the core tells while the page is open or the calendar is on screen
(`calendar::Preferences`). The small month, "Go to a date" and an event's repeating go by the same week.

| Member | Kind | Meaning |
| --- | --- | --- |
| `open()`, `close()` | invokables | The page is shown, or no longer. |
| `weekStarts`, `weekStart`, `setWeekStart(index)` | properties, invokable | "As on your desktop: Monday", then the days; one that was set elsewhere is there too. |
| `days`, `toggleDay(index)` | property, invokable | `{ letter, name, on }`, in the order of the week. The last day that is worked on can't be taken off. |
| `fromText`, `untilText`, `setFrom(text)`, `setUntil(text)`, `hoursProblem`, `mailboxText` | properties, invokables | The working hours. What can't be read is still being typed; an end before the start is not kept, and is the `hoursProblem`. `mailboxText` says whose they are: "From your mailbox, me@example.com". |
| `weekNumbers`, `setWeekNumbers(on)`, `zoneText` | properties, invokable | "None", or the city of the second time zone. |
| `calendars`, `calendar`, `setCalendar(index)` | properties, invokable | "Work · Calendar": those that take events. The left pane says what goes wrong. |
| `reminders`, `reminder`, `setReminder(index)` | properties, invokable | "15 minutes before", for new events with a time. |
| `online`, `setOnline(on)` | property, invokable | |

**`CalendarZones`** (`QAbstractListModel`): the time zones for the second column of hours, for Settings and the calendar's menu.

| Role | Type | Meaning |
| --- | --- | --- |
| `heading`, `separated`, `city`, `marks`, `note` | | As in `RepliesZones` (§9.13). |

| Member | Kind | Meaning |
| --- | --- | --- |
| `open()`, `search(text)`, `emptyText`, `markedRow`, `markedText`, `moveMark(step)`, `choose(row)`, `finished()` | as in `RepliesZones` | "None" stands over one's own zones. Choosing keeps it. |

**`EventWindows`** (`QAbstractListModel`): the events that are open in windows of their own.

| Role | Type | Meaning |
| --- | --- | --- |
| `windowId` | `QString` | |

| Member | Kind | Meaning |
| --- | --- | --- |
| `close(windowId)` | invokable | The window closes; a question that is open in it is taken as "Go back". |
| `raiseRequested(windowId)` | signal | The event has this window already: it comes to the front. |

The core tells about as many events at a time as are looked at, each under a number (`CalendarCommand::LookAt`): the quick look has the first one, every
window one of its own, which is never used again (`event_windows_view.rs`). The window's name in QML, `event-2`, is also the owner of its questions and of
the list of calendars it asked for.

**`EventDetails`** (`QObject`): an event that is looked at. It is no singleton: `Main` makes one for the quick look, which
also fills the page beside the results of a search, and one for every window.

| Member | Kind | Meaning |
| --- | --- | --- |
| `windowId` | `QString` property, set by QML | The window it belongs to; empty for the quick look. |
| `state`, `title`, `struck`, `shape`, `colour`, `spokenName` | properties | `none`, `event`, `gone`; called off; its calendar's look; all of it for screen readers. |
| `categories`, `facts`, `preview` | properties | `{ name, colour }`; `{ icon, text, tone }`; the start of what is written, plain. |
| `description`, `peopleText`, `people`, `remindText`, `rows` | properties | In a window and beside the results of a search, empty in the quick look: all that is written, plain; "You invited 5 people · 2 accepted"; `{ name, initials, answer, answerText, optional, words, spokenName, address }`, the organiser first; `act("remind")` opens a mail to those who haven't answered; "Calendar", "Shows as", "Reminder", "Category": `{ label, value, shape, colour, dot }`, only what is known. |
| `files`, `openFile(index)`, `saveFile(index)`, `retryFile(index)` | property, invokables | In a window and beside the results of a search: `{ name, note, status, progress }`, with the words and the `status` of a message's files (§9.5) and `elsewhere` for one that is only named. `retryFile` opens or saves once more, whichever failed. |
| `notice`, `proposal` | properties | What stopped, and what can be done: `{ icon, title, text, actions }`. `proposal` is empty until the core knows of other times. |
| `actions`, `foot`, `act(id)` | properties, invokable | `{ id, text, icon, kind, keys }`; only what the core allows (`calendar::Allowed`) and what is connected. `propose` hands the event to `MeetingProposal` (§9.6). |
| `openMenu(id)`, `runMenu(id)`, `menu`, `moveToCalendar()` | invokables, property | "More", as above; `Ctrl+Shift+V`. |
| `close()` | invokable | Nobody looks any more. |
| `finished()`, `replaced()`, `targetRequested()`, `announcement(text)` | signals | `finished`: the quick look closes with every act; a window only when the user took its event away. |

A link opens only where the core knows its service and it is `https` (`calendar::Details::join_link`).

**`CalendarQuestion`** (`QObject`): what is asked before a change (DESIGN §3.29).

| Member | Kind | Meaning |
| --- | --- | --- |
| `serial`, `kind`, `row`, `dragged` | properties | Goes up with every question; `which` (a menu at the event), `dialog`, or empty; the piece it stands at; it was dropped. |
| `owner` | property | The number of the form that is sent, or the name of the event's window it was asked for in; empty for the calendar's own. Every `CalendarAsk` shows only the questions of its own window. |
| `size`, `notice`, `title`, `words` | properties | `small`, `middle`, `large`; "This series was changed meanwhile…" over the question; sentences. |
| `choices`, `choose(id)` | property, invokable | "Only this one": `{ id, text, below, keys, group }`. |
| `lines` | property | What would be lost, or what happened: `{ icon, warning, title, words, days, people, code, moreText, opens, act, above }`. `opens`: its days lead somewhere; `act`: the text of its own button, empty for none; `above`: what is said over it and all lines after it. |
| `openDay(line, day)`, `actLine(line)` | invokables | A day of a line: its meeting, or the calendar at that day when it isn't found any more. The button of a line, "Cancel them there…". Both close the dialog; the bar stays, as there may be more to look at. |
| `cards`, `card`, `setCard(id)`, `remark`, `remember`, `remembered`, `setRemembered(on)` | properties, invokables | "Who should tell the others?" Nothing is chosen at first. |
| `messageLabel`, `message`, `actText`, `actTone`, `canAct`, `actNote`, `act(message)` | properties, invokable | The main button, with the words that go with a cancellation; `message` is what was written before the same was asked again. |
| `otherText`, `other()`, `backText`, `back()`, `focused` | properties, invokables | "Change only this one"; "Go back"; where the keyboard begins. A question that comes again, because something came to it meanwhile, shows what it is now and begins at the way back. `back()` is told as the dialog or menu begins to close, so a key pressed right after `Esc` asks something new; the words stay until it has faded away. |

It is handed what `ChangeLogic::wants` names and nothing else, and `ChangeLogic::apply` begins with the same question. When it is made it asks the hub for what is left after
changes once more (`CalendarCommand::TellAfter`, with the changes that wait): that is said when it changes, which may have been before. Decisions about changes that stopped are kept by the number of the
change, until the change is gone, so that `MayHaveHeard` asks about the one it means. One that others need (`WaitingChange::needed_by`) is not let go before the user agreed
that they go too. `CalendarCommand::LetGo::with` carries those the user was told of; when more would go by the time it gets there, the store does nothing in that same step
(`Store::let_item_change_go_with`) and `CalendarEvent::MoreGoes` brings the question again, with the change as it is.

**A cut that is for the whole series by now** is exchanged for a change of the whole series (`Store::exchange_item_change`), in one step: both or neither. When the
other one can't be stored (`ItemsAdded` has no `Step`: the event is to be moved, or gone), a savepoint brings the first one back with everything made on top of it. Later changes
of the part it would have split off can't come along: `Question::GoesWith` says how many they are, the hub remembers which (`Shown::with`), and `Agreed::goes_with` holds
for those alone. The store looks at them once more in the same step (`Exchanged::MoreGoes`).

**Whether an event is as it was wished** is asked twice. `EventSaved::is_as_wished` says that every line of a file that was sent is there: what undoes or repeats
a change goes by it. The user is told of what they can see: `Afterwards::of` asks `looks_as_wished` (`provider/src/calendar/dav/visible.rs`) when the first says no. It
makes the wish once more from the kept file and compares both series as they are read: title, time, repetition and the days left out, place, the words, people with what they are to it,
reminders, how it shows them, privacy, categories, the link and the files, of the whole and of each meeting with something of its own. A dropped `X-ALT-DESC` or `TRANSP:OPAQUE`,
or a parameter more at an `ATTENDEE`, is no news to anybody. At Microsoft and Google, whose events are no files, the first answer stands.

**After a series was cut** (`calendar_since.rs`, plain Rust). `CalendarEvent::After` has two things in one entry: `since`, what somebody else or the server did in the same
moment, and whether the others were told. They are read apart: `CalendarCommand::SeenCut` ends the first and `Seen` the second, and the entry goes when neither is left
(`Afterwards::without_cut`, `without_telling`). `After::cut` names the series and finds each meeting `since` speaks of where it is now (`Store::meeting_on`: by the
moment it was planned for, else as the only one planned for that day, else by what takes place then), as its name in the old series means nothing in the new one.
`CutMeeting::is_certain` is false for the last, for one that would stand for two that are named, and, unless it has the very key, wherever the cut didn't
move the series to another hour of the same day: where the time stayed the key did too, and where the day is another one the days don't belong together. Such a
meeting is shown, and "Cancel them there…" isn't offered. `CalendarView` has the bars, `CalendarQuestion` the dialog and the toast.

**`QuickEvent`** (`QObject`): the small panel for a new event.

| Member | Kind | Meaning |
| --- | --- | --- |
| `title`, `setTitle(text)`, `readText`, `whenText` | properties, invokable | The day and the time are read from what is typed (`calendar::read_title`), and it is said what was read. |
| `calendars`, `chooseCalendar(index)`, `calendarText`, `shape`, `colour` | properties, invokable | Those events can be added to: `{ text, shape, colour, chosen }`. |
| `canSave`, `save()`, `close()`, `finished()` | property, invokables, signal | It closes once the core stored the event, and stays with what was typed when it couldn't. |
| `hasForm`, `moreOptions()` | property, invokable | The form goes on with what stands here, and the panel closes. |

**Writing an event.** The core keeps each form under a number (`calendar::Form`, `CalendarCommand::Form`): what is typed goes there value by value,
and it answers with the whole form, what is wrong with it and what the calendar can keep. The bridge has one desk for all of them (`event_desk.rs`,
plain Rust): what was typed counts until the core has taken it over (`echo.rs`), a time that can't be read stays in its field, and an entry that is no
address stays in its row; neither is sent. `EventForms` has a row for every window. `Main` makes the other objects for each (`EventFormParts`),
and they find their form by `formId`. Sending goes the way of every other change (`calendar_change.rs`), so its questions, its toast and its
Undo are the same; the form is held meanwhile, and goes on when nothing came of it. Closing keeps what was written: "Not sent yet. Kept as a
draft." opens it again, and so does the event itself, which stands in the grid and the agenda as a draft (`Key::Draft`) until it is sent or thrown away.
**Its files** (`event_desk_files.rs`, `event_files_view.rs`) are the cards of the writing window. Send and Close wait for one that is still being copied, and the form can be written in
meanwhile; then `filesAttached` asks the window to go on, which gives what was typed since then first. A file that can't be attached stops the sending and gets the keyboard; closing goes on, as what failed is kept
with the draft and said again.

**When everybody can** (`calendar/free.rs` and `calendar/hub/free.rs`; in the bridge `event_desk_free.rs`). While a form with people is open, the hub asks
the account's server for the week the event is in, and for another one when it is looked at; what it said is asked for again after five minutes, and after
one where it didn't answer. Nothing is asked for an event nobody is invited to, and an account whose server or permission doesn't allow it says that it
can't show it. **What isn't known is never called free**: whoever the server says nothing of is "not known" in the words, in the column and for whoever
listens, and speaks for no time and against none. The event that is changed doesn't stand in its own way. Suggested are at most three times, inside the working hours
of work days, not in the past, never while the user has something else; first those with the fewest people who can't, then the earliest. A press beside the form counts at
once; on the page of a narrow window with `use()`.

**Rooms and places** (`Store::used_places`): where the events of the account's own calendars were, the latest first. No server is asked, and there is no list of a
company's rooms. One that was booked before is invited with the choice, and leaves again when another place is written.

**`EventForms`** (`QAbstractListModel`): the events that are written, each in a window.

| Role | Type | Meaning |
| --- | --- | --- |
| `formId` | `QString` | |

| Member | Kind | Meaning |
| --- | --- | --- |
| `raiseRequested(formId)` | signal | It is open already: its window comes to the front. |

**`EventDraft`** (`QObject`): one of them.

| Member | Kind | Meaning |
| --- | --- | --- |
| `formId` | `QString` property, set by QML | |
| `windowTitle`, `title`, `setTitle(text)` | properties, invokable | "New event", the title itself, "Edit “Design review”". |
| `sends`, `actText`, `keptText`, `send()` | properties, invokable | Somebody hears of it; "Save", "Send", "Send changes to 5 people", who are taken out counted too; "Kept on this computer until you send it", "Sending…" or "Saving…" while it leaves, "Couldn't save" or, while it waits, "Will send when photos.zip is attached". |
| `waits`, `filesAttached(sends)` | `bool` property, signal | Send or Close was pressed while files were being copied. They are attached: it is to be sent, or else closed. |
| `canSend`, `canDiscard` | `bool` properties | Send is off while it is being sent and while the event can't be read in full; its keys then only have the notice said. What was written can be thrown away until it is being sent, also when the event can't be changed any more. |
| `held`, `ownPart`, `peopleFixed`, `peopleNote` | `bool` properties, `QString` property | It is being sent, or can't be changed any more; only one's own part of somebody else's meeting can be changed; more people are in it than could be read, so nobody is added or taken out, and that in words. |
| `isPrivate`, `canBePrivate`, `setPrivate(on)` | properties, invokable | |
| `startsAt` | `QString` property | Where the keyboard begins: `title` or `people`. |
| `calendars`, `chooseCalendar(index)`, `calendarText`, `calendarNote`, `shape`, `colour` | properties, invokable | As in `QuickEvent`; `calendarNote` says why it can't be another one. An event that is saved is moved at once (`Effect::Do`, `Act::Move`): its calendar is nothing that stands in the form. |
| `optionalShown`, `showOptional()` | property, invokable | The row of the optional people. |
| `dateText`, `untilDateText`, `allDay`, `setAllDay(on)` | properties, invokable | "Wed 16 December"; the last day, where it is another one or whole days. |
| `fromText`, `untilText`, `setFrom(text)`, `setUntil(text)`, `times`, `untilTimes`, `untilNotes`, `lengthText` | properties, invokables | The times as they were typed, the half hours, and what each end would mean ("1 h 30 min"). Another start keeps the length. |
| `repeatText`, `repeats`, `chooseRepeat(id)` | properties, invokable | `{ id, text, group, chosen }`; `else` opens the panel (`EventRepeat`). Empty where only the server knows how it repeats: "Stays as it is". |
| `zoneText` | `QString` property | "Berlin time (UTC+1)". |
| `place`, `setPlace(text)`, `places`, `choosePlace(index)`, `placeNote`, `placeGood` | properties, invokables | `places` are those used before that fit what is typed; a room that is chosen is invited. "Free then" or "Taken until 14:30", for a room of which that is known. |
| `onlineText`, `online`, `setOnline(on)` | properties, invokable | "Teams meeting"; empty where the calendar has none. |
| `showsAsText`, `showsAs`, `chooseShowsAs(index)`, `reminderText`, `reminders`, `chooseReminder(index)` | properties, invokables | `{ text, chosen }`. |
| `categoryText`, `categoryColour`, `categories`, `chooseCategory(index)` | properties, invokable | The first line is "None"; every other one is put on or taken off. |
| `warnings` | property | Under When: `{ icon, text, tone }`. |
| `problemField`, `problemText`, `problemRaised()` | properties, signal | What stops the sending: `when`, `until`, `calendar`, `people` or `files` gets the keyboard. |
| `notice`, `act(id)` | property, invokable | Over the rows: `{ icon, text, actions }`; it was changed elsewhere, it is gone, or it was written before. |
| `announcement(text)` | signal | |
| `attaches`, `attachFiles()` | `bool` property, invokable | The calendar takes files, and the event is one's own; the system's file chooser opens. |
| `discard()`, `close()` | invokables | Thrown away, with Undo; kept. |

**`EventRepeat`** (`QObject`): "Something else…" of the repeat menu.

| Member | Kind | Meaning |
| --- | --- | --- |
| `formId` | `QString` property, set by QML | |
| `everyText`, `everies`, `setEvery(index)`, `unitText`, `units`, `setUnit(index)` | properties, invokables | "2", "weeks". |
| `daysShown`, `days`, `toggleDay(index)` | properties, invokable | `{ letter, name, on }`, from the day the user's week begins with. |
| `ends`, `untils`, `setEnds(id)`, `untilText`, `times`, `mostTimes`, `setTimes(count)` | properties, invokables | `never`, `on` or `after`. |
| `summary`, `problem` | `QString` properties | "Every second Wednesday, 8 times, until 31 March 2027"; "Choose a day." |
| `confirm()`, `clear()`, `finished()` | invokables, signal | Only `confirm` gives it to the form. |

**`EventDay`** (`QObject`): the month under a date of the form.

| Member | Kind | Meaning |
| --- | --- | --- |
| `formId`, `end` | `QString` properties, set by QML | `start`, `end`, or `until` for the last day of a series. |
| `monthTitle`, `weekdays`, `days`, `date`, `dateSpoken`, `canGoBack`, `canGoForward`, `stepMonth(step)`, `chooseDate(date)`, `moveDate(days)`, `moveInWeek(toEnd)`, `moveMonth(step)` | as in `TimeChoices` | |
| `open()`, `takeDay()`, `finished()` | invokables, signal | |

**`EventZones`** (`QAbstractListModel`): the time zones that match.

| Role | Type | Meaning |
| --- | --- | --- |
| `heading`, `separated`, `city`, `marks`, `note` | | As in `RepliesZones` (§9.13). |

| Member | Kind | Meaning |
| --- | --- | --- |
| `formId` | `QString` property, set by QML | |
| `open()`, `search(text)`, `emptyText`, `markedRow`, `markedText`, `moveMark(step)`, `choose(row)`, `finished()` | as in `RepliesZones` | The hours stay what they are: 11:00 is 11:00 in the other zone. |

**`EventGuests`** (`QAbstractListModel`): the people, or the optional ones.

| Role | Type | Meaning |
| --- | --- | --- |
| `name`, `address`, `invalid`, `spokenName`, `readable`, `isGroup` | | As in `Recipients` (§9.7). `readable` is always empty: mails about meetings can't be encrypted. `isGroup` is always false: a group is invited as its people, a chip each. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `formId`, `field` | `QString` properties, set by QML | `people` or `optional`; nobody is in both. |
| `count`, `typed(text)`, `commit(text)`, `removeRow(row)`, `takeBack(row)` | as in `Recipients` | |

**`EventDraftFiles`** (`QAbstractListModel`): its files.

| Role | Type | Meaning |
| --- | --- | --- |
| `name`, `note`, `shortNote`, `status`, `progress` | | As in `DraftFiles` (§9.7). One whose copying was cut off is `refused`: nobody knows any more where it was. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `formId` | `QString` property, set by QML | |
| `count`, `problems`, `announcement(text)`, `removeRow(row)`, `tryAgain(row)` | as in `DraftFiles` | Those the event has already are among them; taken out, they go with the next Send. |

**`EventWords`** (`QObject`): the description, for the editor of the writing window.

| Member | Kind | Meaning |
| --- | --- | --- |
| `formId` | `QString` property, set by QML | |
| `bodyHtml`, `held`, `contentReplaced(part)`, `contentWanted()`, `mentionFound(words)`, `pictureReady(name, bytes, place)`, `edited(part)`, `pastedInPart(part)`, `setContent(body, signature, quote)`, `takeClipboard(primary)`, `attachPicture(name)`, `openLink(target)` | as in `Draft` (§9.7) | What nobody typed is never sent back as a change. |
| `signatureHtml`, `quoteHtml`, `hasSignature`, `hasQuote`, `quoteShown`, `setQuoteShown(shown)`, `quoteIntro`, `quoteMissing` | as in `Draft` | An event has neither. |

**`EventSuggestions`** (`QAbstractListModel`): whom to invite, as `Suggestions` has it (§9.7); those who are invited already are left out.

| Role | Type | Meaning |
| --- | --- | --- |
| `name`, `address`, `initials`, `nameMarks`, `addressMarks`, `kind`, `trailing`, `key`, `company` | `QString` | As in `Suggestions` (§9.7). |

| Member | Kind | Meaning |
| --- | --- | --- |
| `formId` | `QString` property, set by QML | |
| `search(field, text)`, `clear()`, `accept(row)` | invokables | As in `Suggestions`; `field` is `people` or `optional`. A group is invited as its people. |

**`FreeTimes`** (`QObject`): "When everybody can".

| Member | Kind | Meaning |
| --- | --- | --- |
| `formId` | `QString` property, set by QML | |
| `suggestions`, `chooseSuggestion(index)` | property, invokable | `{ title, note, chosen }`: "Wed 16 December, 11:00–12:00", "All free · Sam Lee isn't known". |
| `note` | `QString` property | "Personal can't show when others are free. This is your own day." |
| `dayText`, `goDay(step)` | property, invokable | "Wednesday 16 December"; looks at another day without moving the event. |
| `hours`, `widestTime`, `workFrom` | properties | The 24 names at the side, the widest of them, and the minute the view begins at. |
| `columns` | list of objects | The user first, then everybody: `{ initials, name, known, blocks, spoken }`; `blocks` are `{ from, until, kind }` in minutes, `kind` is `busy`, `maybe` or `away`. |
| `from`, `until`, `timeText`, `spoken`, `chosenText` | properties | The event on the day that is shown, -1 when it is on another; "11:00–12:00", "11:00 to 12:00: three free, one not known.", "Wed 16 December, 11:00–12:00". |
| `shortText`, `shortGood`, `openText` | properties | One line in place of all this in a narrow window; "Find a time…", or "Your day…" while nobody is invited. |
| `press(minute)`, `pull(minute)`, `release()` | invokables | The pointer. The time counts when the button is up. |
| `nudge(step)`, `stretch(step)` | invokables | The keys: the event, or its end, by quarters of an hour. |
| `begin()`, `use()`, `putBack()` | invokables | Between the first and one of the others nothing that is chosen changes the event. |

**`CalendarTarget`** (`QAbstractListModel`): "Move to a calendar…".

| Role | Type | Meaning |
| --- | --- | --- |
| `heading`, `name`, `marks`, `shape`, `colour` | `QString` | The account over its first calendar; which letters were found, as in the folder picker. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `open()`, `search(text)`, `moveMark(step)`, `choose(row)` | invokables | |
| `markedRow`, `markedText`, `emptyText` | properties | -1 for none; "Work · Team events"; "No calendar matches “xyz”". |
| `owner` | property | The event's window it was asked for in; empty for the calendar. The list open in any other window closes. |
| `finished()` | signal | |

### 9.15 The interface of the contacts

The core's part is `my_mail_core::contacts` (`Command::Contacts`, `Event::Contacts`). Eight objects show it, each a singleton with its logic in a
plain `*_view.rs` beside it: the view takes the core's events and the user's calls, gives back what is shown (rows and a `Face`), and collects what
follows as `Does` (`contacts_doing.rs`), which is carried out after the properties are written. A signal therefore always finds the new state. All words
are in `contacts_text.rs`; the toasts are made by `contacts_told.rs`.

| Object | What it is |
| --- | --- |
| `Contacts` (list) | The list in the middle, letters and the notice at its end among its rows (`piece`). The rows are read where they are seen: `wants(first, last)`, 100 around it. Only those are written out (`contacts_rows.rs`); of the others the model knows how many there are and what kind each is, so a list of 50,000 people costs no more than what the screen shows. |
| `ContactsPane` (list) | The left pane: everybody, favourites, those one wrote to, and each account with its groups and its directory. |
| `ContactDetails` | The page of a person, a group, somebody one wrote to, or somebody of a directory. Its signals open the form and the panels; each of those is filled before its signal. |
| `ContactForm` | "New contact" and "Edit". What was typed stays on top of what the core says anew (`contacts::merged`); where both changed the same, `notice` asks. |
| `ContactGroups` (list) | "Groups…": a box for each group, set at once and put right when the core says otherwise. `Enter` before the core has answered waits for the answer, here and in "Add people…", and never takes a row the user didn't ask for. |
| `GroupPeople` (list) | "Add people…" of a group. |
| `ContactTwins` | "Find duplicates…". With none there is a toast in place of the dialog. |
| `PersonCard` | The small card of any address. `ready()` comes once, as soon as it is known who that is. |

A form that could be filled in once never goes back to `loading` (`contacts/open_form.rs`): where the contact has to be read anew, it stays as it is, and
what is new comes in under what was typed once that is done.

What is chosen and ticked is kept by who it is, never by the row: the list changes under it. A search in a directory is asked only by `askDirectory`,
on `Enter`: typing tells nobody. `Undo` of a toast is `ContactsCommand::Undo` with the number of what was done. That of "Changes discarded" carries the closed form itself
(`ClosedForm`): whose it was and all that was typed, whatever was opened since. The core opens a new form for it, whose lines are counted anew, and
`contacts::merged_again` puts what was typed on top. A form that has to make room for another, by an Undo or by "Edit" in a message's own window, goes
into such a toast too, so nothing that was typed is lost.

**In the window.** Contacts are the third place of `MainScreen` (`Ctrl+3`, `show-contacts`). `ContactsPlaces` stands where the folders do, and
`ContactsScreen` holds the list and the page. `Room` knows that contacts are shown (`set_contacts_shown`), so a command says whether it can be
done there, and **its keys go by that too** (`commands_view::key_ready`): `Ctrl+N`, `Ctrl+R`, `F2`, `Delete` and `Backspace` belong to the contacts
while they are shown, while the palette goes on offering what the mail can do. The search field in the header asks `Contacts.search`, and shows the
mail's search again on the way back. The status bar says "All contacts · 214" and counts the changes that wait, those of mail and of contacts together. Each window has its own small card and the core's
`PersonCard` speaks to the one that asked. "Edit" and "New contact" from a message's own window bring the main window to the front, where the form is.

### 9.16 The interface of import and export

Decided 2026-12-25, from the approved boards (DESIGN §3.43). The core's part is `ImportCommand` and `ImportEvent` (`crates/core/src/import/view.rs`); the bridge
writes every sentence (`import_text.rs`) and decides what is shown (`import_view.rs`). The views for saving are there (`SaveFilesDialog`, and the second box of
`SettingsFiles`); their object is `MailSaving` below.

- **The steps belong to the window, not to the page.** Files dropped on a folder begin without Settings, and the core tells the open step again after
  `Query`. `FilesDialog` stands while `step` is not empty.
- **`Query` is sent at the start and never closed**: the status bar, a screen reader and the question before an account is removed need the rows
  without the page.
- **A few messages dropped on a folder ask nothing.** Up to 100 go through the steps by themselves, as long as nothing is left out, the account takes them
  at once and they could be taken out again; else the dialog opens at the step where there is something to say.
- **Signing in and permissions keep their place.** For an import that waits, the card of §9.2 opens over the page (`signInRequested`,
  `permissionRequested`), and Settings stays where it is; in the steps, the card is part of the dialog (`asking`).
- **What the user has to allow is asked for before anything begins** (2026-12-25). Microsoft asks for old mail and for contacts on their own, each when
  it is used: after **Bring in** the browser opens for what is missing of what was chosen (`TakesThings::AsksFirst` for contacts), and such an account is
  proposed like any other. Taken back while it waits, "Allow…" in the row asks for the first one that is missing.
- **Mail, events and contacts are counted apart and shown together.** The folders' list has the calendars and address books below the folders
  (`WantShelf`); a row says "1,310 messages, 1,204 events", and its bar is of all three. While mail comes in, only the messages are counted in words, as
  they take longest. Without mail there is no folder to choose, and nobody asks whether the account takes old mail.
- **"Of that name" needs a name.** "Events into a new calendar of that name" is said only when the line above has the name; for events alone, or mail
  into a folder that is there already, the calendar is named.
- **In, not in and not certain are three numbers** (2026-12-25). "Are in" counts what came in and what was there before; "didn't come in" only what is
  known to be missing; the rest is "not sure whether … arrived". With what still waits they are all of the file, in every sentence (a property test). The
  bar and "18,320 of 48,210 messages" say how far it is, so they count every outcome.
- **A drop on a folder answers "Where to?" for its own files only.** They are known by what they are called together, every command that begins or opens
  something else takes the answer back, and nothing starts by itself into another folder than the one it was dropped on.
- **A group is promised only when the account has groups.** "Contacts into a new group of that name" waits for its answer (`without_groups`); one without them
  gets "Contacts into your address book".
- **An account that couldn't be asked is asked again when it is chosen**, also when it is chosen already.
- **The numbers of a result come from the list of what is missing.** Until all of it is read, "20 didn't come in." stands for all of them. It is read 100 at a
  time, as its end comes in sight.
- A file's, a folder's and a label's name are a stranger's text: on one line, without what turns text around, at most 80 characters, drawn as plain text.

**`MailFiles`** (QObject): the page and the steps.

| Member | Kind | Meaning |
| --- | --- | --- |
| `step` | `QString` property | `looking`, `password`, `labels`, `what`, `where`, `asking`, `not-allowed`, `result` or `refused`; empty while nothing is asked. It changes last. |
| `title`, `text`, `sign`, `message`, `details` | `QString` properties | The step's heading, its words, its sign (a glyph), what stands under the list or is sent to the IT team, and the technical words behind "Details". |
| `busy`, `progress` | `QString`, `double` properties | What is waited for, and how far it is: 0 to 1, below 0 when nobody knows. In `not-allowed`, `busy` is what has come in so far. |
| `problem` | `QString` property | Under the password, or under the account. |
| `isStarting` | `bool` property | It is just beginning: nothing can be changed. |
| `notes` | list property | `{sign, title, text, act, actText}`: what there is to know, each with at most one thing to press. |
| `lines` | list property | `{sign, text, more}`: how it ended. |
| `steps` | list property | `{text, words, more, opens}`: the way at Outlook.com, as `StepRow` takes it. |
| `buttons` | list property | `{id, text, primary, link, enabled}`, in order; `link` is drawn as words without an outline. |
| `canGoBack` | `bool` property | "Back" stands over the title; it is `act("back")`. |
| `places` | list property | `{sign, text}`: where the mail, the events and the contacts go. Empty when only mail comes in. |
| `accounts`, `account`, `folders`, `folder` | `QStringList`, `int` properties | Where to. The first folder is the new one; without mail there are none. |
| `question` | `QString` property | "Remove what came in?" is asked, with these words. |
| `act(id)` | invokable | A button of the page or of the step: `files`, `folder`, or the id of one of `buttons` or `notes`. |
| `actOn(key, id)` | invokable | A button of a row of "Now and before". |
| `close()` | invokable | The step was closed: what was only looked through is given up. |
| `unlock(password)` | invokable | The password of the file. It is wiped after use. |
| `want(row)`, `mean(row, choice)` | invokables | A folder, a calendar or an address book was checked; a label means something else. |
| `selectAccount(index)`, `selectFolder(index)` | invokables | |
| `answer(remove)` | invokable | The answer to `question`. |
| `moreLosses()` | invokable | The end of what is missing is in sight. |
| `canDrop(urls, row)`, `dropText(urls, row)`, `dropOn(urls, row)` | invokables | Files over a row of the folder pane: `.eml` and `.mbox`, not onto Drafts; "Bring 3 messages into Travel", empty when nobody knows how many. |
| `refresh()` | invokable | The page opened: dates are said anew. |
| `announcement(text)` | signal | Each quarter, for a screen reader. |
| `signInRequested(accountId)`, `permissionRequested(accountId, what)` | signals | A row's "Sign in" and "Allow…". `what` is `old-mail`, `calendars` or `contacts`, as `SignIn.allowImport` takes it. |
| `folderOpened()` | signal | "Open the folder": what stands over the main window closes. |

**`MailFilesList`** (`QAbstractListModel`, made by the views): one of its lists. Each view takes the roles it needs of `key`, `name`, `note`, `sign` (a glyph;
`warning` where the user should look), `boxed` (it needs a decision), `spoken`, `progress` (below 0 for none),
`indent`, `value` (0 off, 1 some, 2 on; the meaning of a label), `current` (that meaning in words), `heading`, `buttons` (as above) and `choices`.

| Member | Kind | Meaning |
| --- | --- | --- |
| `show` | `QString` property | `rows` (Now and before), `folders`, `labels`, `losses`, or `saved` (the folders to save, with the calendars and contacts below them, for `MailSaving`). |
| `count` | `int` property | |
| `find(text, from)` | invokable, `int` | The first row after `from` that begins with `text`, around the end; -1 for none. |

**`MailSaving`** (QObject, 2026-12-25): the dialog in which mail, calendars and contacts are saved as files. It shares its view (`saving_view.rs`, its words for
calendars and contacts in `saving_text.rs`) with `MailFiles`: what was saved
stands among `rows` (its keys begin with `saved-`), and what could not be saved is the step `result` of `MailFiles`, with the list `losses`.

| Member | Kind | Meaning |
| --- | --- | --- |
| `step` | `QString` property | `what` or `as`; empty while there is no dialog. It changes last. |
| `accounts`, `account` | `QStringList`, `int` properties | Whose mail. |
| `firstText`, `firstIsDay`, `lastText`, `lastIsDay` | `QString`, `bool` properties | "The beginning" or a day, "Today" or a day. |
| `day` | `RepliesDay` property | The month a day is chosen in (§9.13), opened with `first` or `last`: up to today. |
| `kind` | `int` property | 0 for a file of each folder (`.mbox`), 1 for one of each message (`.eml`); -1 when no mail is chosen, and there is nothing to choose. |
| `place` | `QString` property | Where, as people say it: "Documents / Mail 2026". |
| `message` | `QString` property | How much it is, and what files calendars and contacts become, under the folders; a line each. |
| `notes`, `buttons` | list properties | As those of `MailFiles`. |
| `act(id)` | invokable | `save` (on the page: opens the dialog; in it: begins), `continue`, `back`, `choose`, `close`. |
| `want(row)` | invokable | The check of a row of the list `saved`: all folders, one with what is in it, a calendar, or the contacts. |
| `selectAccount(index)`, `selectKind(index)`, `clearDay(end)` | invokables | What was chosen; `first` is again from the beginning, `last` up to today. |

Of calendars and contacts nothing is left out in silence: a row whose files lack anything has `warning` and "Show", though the export is `Done`
and every message was saved. The list `losses` has the messages first, and what the files of calendars and contacts lack below the last of them, under
a heading for each. The bar is that of the messages, and of the calendars and contacts only where there are none. A screen reader hears of the end when
the last of them is there, not after the last message.

How the core saves (`crates/core/src/export`):

- **Every export has a new folder of its own**, `<the place>/<the account>`, with a number behind it when that is taken. Nothing that was there is
  ever opened for writing or replaced, so nobody has to be asked.
- **A file has its name only when it is whole.** A mailbox file is written as `Inbox.mbox.part`; it is safe on the disk and noted in the store after 200
  messages, 64 MiB or 10 seconds, and cut back to that place after a crash. A message is fetched beside its place and gets its name in one step that
  fails when the name exists, also on a disk where a file can't have two names (`replace::rename_new`).
- **Names** come from strangers: no separators, controls, marks of direction, reserved names of Windows or ends in dots; two folders that differ only
  in capitals get numbers. The rules are those of all three systems on each of them, as a disk may be carried to another.
- **Waiting costs nothing**: no connection, a busy server, a disk that was taken out or is full. The hub looks again by itself; messages count as lost
  only when the server gives them to nobody, five times too slowly, or not any more. Each is named with folder, day and subject, also those that were
  refused last before "Stop here"; after a pause those are asked for again.
- **Refused messages hold nobody up.** After twenty in a row a few others are asked for: some that were given already, and the last that wait. When
  the server gives one of them, the twenty are named and passed over. When it gives none it is the server, and all of them wait (`Refusing`). "Go on"
  tries them again; what is refused then is named too.
- **One writer.** While the files of a stopped export get their names (`Finishing`) nobody else writes into its folder. "Go on" in that moment is
  carried out afterwards, in new files.
- **Bcc**: a message that is saved for oneself has all of it. One that is attached to a mail, dropped there or chosen, is asked about when it names
  people in Bcc (`writing/hub/hidden.rs`, `writing/attached.rs`; DESIGN §3.2), and the mail doesn't go before that (`SendBlocker::Hidden`).
  `draft_files.hidden` says what the user answered and `hidden_count` how many they are; who they are is read from the copy, which is encrypted when
  its draft is. Those two columns are the only place of the question, and no server keeps it. So the file is in no version of the draft at a server
  before the answer (`DraftFile::asks`, `FileProgress::Held`, `versions::files_in`), readable or encrypted, or another computer would send it unasked;
  and a draft with an open question is neither tidied away nor replaced by the server's (`versions::has_more_here`). Taking them out makes a new copy and puts it in the place of the old one in one step (`Store::put_without_hidden`). What lies in
  my-mail's own folder for opened and dragged messages (`reading::files::Copies`) loses its Bcc without a question, and so do the files of events.
- **Before it begins**, the room is compared with what is needed (with 256 MiB to spare), and the list of the messages has to be complete.
- A mailbox file ends before 4 GB on a disk that takes no larger ones and goes on as "Inbox 2.mbox".
- Drafts that exist only on this computer are not saved.
- **Calendars and contacts** (`shelves.rs`) come after the mail: each calendar is one `.ics` file, all address books of the account are one `.vcf` file.
  They are offered and saved only when the dialog was opened with `ExportCommand::OpenAll`: with `Open`, for mail alone, nobody saves what no screen showed.
  - They are read from the account's servers (`things.rs`, `Calendars::read_whole`, `Contacts::read_whole`), as the store has some years of a calendar only.
  - A file is written as `.my-mail-shelf-1.part`, read again and counted, and noted as whole in `export_shelves` before it gets its name. One that is cut
    off is removed and begun again: it never looks like a whole one, and one that has its name already is recognised after a crash.
  - What a file can't hold is counted and named in `export_losses` (at most 10,000 names for one file; the number is always whole), and so are events that could not be read,
    changes that the server does not have yet (an event on its way in from another account too, which waits there), and which address book a contact was in. A calendar that is gone, refused or not at its server yet has no
    file and says why.
  - A meeting that was called off is left out of the file (`EXDATE`), also where my-mail can't read the series' rule. Where that can't be written it is
    counted (`CalledOff`), as it stands in the file as if it took place. What a contact at Google has beside the card, such as `sipAddresses`, is asked for
    to be named. Under which name a contact is filed (`fileAses`) Google gives to nobody: that is named once for the whole file.
  - The user's own calendars are chosen at first; a colleague's, and one that was subscribed to, are not.

### 9.17 What is asked of the operating system

Everything that is another thing on each system stands behind an interface that names none, with one file for each system behind it, chosen by
`#[path]` at one place. Logic has no `cfg`. "Linux" stands for its relatives too: a file is chosen for Windows, for macOS, or for everything else.
Neither Windows nor macOS counts as supported yet: my-mail has not run there.

| What | Interface | Linux | Windows | macOS |
| --- | --- | --- | --- | --- |
| Folders | `my_mail_system::folders` (also the user's Documents) | XDG | `%LOCALAPPDATA%\my-mail`: a database must not roam | `~/Library` |
| Private folders and files | `my_mail_system::private` | modes 0700 and 0600 | rights for the user and the system, handed down, nothing taken from above | modes |
| What is made in the folders | `my_mail_system::ours` | by one list of names, from which the paths are made | the same, and removing everything goes by it (`app/src/uninstall.rs`) | the same |
| Replacing a file, or naming one only when the name is free | `my_mail_system::replace` | one step (`renameat2`; where a disk doesn't know it, it is looked first) | `MoveFileExW`; for a second again while a virus scanner has the file open | as Linux (`renameatx_np`) |
| A file from the internet | `private::mark_from_the_internet` | no such note | `Zone.Identifier` | `com.apple.quarantine` |
| Links and files | `core/src/accounts/portal/` | the `OpenURI` portal | `ShellExecuteExW` | `NSWorkspace` |
| File dialogs | `core/src/chooser/` | the `FileChooser` portal | the system's, by `rfd` | the same |
| Notifications | `core/src/notify/` (`server`, `center`) | portal or D-Bus | WinRT toasts; the installer registers name and icon | `UNUserNotificationCenter`, in a bundle only |
| One my-mail | `core/src/app/instance/` | the name on the bus | a named pipe | a lock and a socket |
| Links from outside | `core/src/app/`, `app/shims/links.h` | a start with the link, handed over | the same | Qt's `QFileOpenEvent`, `AppCommand::LinkArrived` |
| Spelling | `crates/spell/src/here/`, `my_mail_system::speller` | Hunspell's files | `ISpellChecker` | `NSSpellChecker` |
| Asked to end | `core/src/signals/` | SIGTERM, SIGINT | the console's events | as Linux |
| The clock was set | `core/src/agenda/clock/` | `timerfd` | a look every 20 seconds | the same |
| Light or dark, contrast, motion, accent | `core/src/appearance/`, `core/src/facts.rs` | the Settings portal | Qt | Qt |
| The network | `core/src/accounts/network/`, `core/src/facts.rs` | the `NetworkMonitor` portal | Qt | Qt |
| A crash | `app/shims/crash.h`, `core/src/app/crash_names/`, `app/src/core_dumps/` | signals; no dump | exceptions; a report without the heap | signals; no dump |
| The database's files | `crates/store/src/system/` | modes, owner, `O_NOFOLLOW`, `statvfs` | the rights above, owner, links opened as themselves, `GetDiskFreeSpaceExW` | as Linux |
| The window's title bar | `app/src/decorations.rs` | Wayland's compositor is asked | the system draws one | the same |
| The engine's sandbox | `app/shims/mail_sandbox.h` | a user namespace | a restricted token in a job | Seatbelt |
| A window with our title bar | `app/src/chrome/`, `my_mail_system::title_bar` | nothing: all of it is drawn (`OwnWindow.qml`) | a frame for the shadow, corners and snap layouts, and the window's menu | the system's buttons, over our title area |
| Contrast themes | `app/src/system_facts.rs`, `my_mail_system::contrast` | higher contrast alone | the theme's own colours | higher contrast alone |
| The number of unread mail | `app/src/chrome/` | none: no way that every desktop has | Qt, on the taskbar | `NSDockTile` |
| Tasks at the icon | `app/src/chrome/`, `my_mail_system::{taskbar, menu_bar}` | none | a jump list, by options of the command line | the Dock's menu |
| The menu bar | `my_mail_system::menu_bar`, `app/src/bridge/menu_bar_view.rs` | none | none | `NSMenu` |
| The last window is closed | `app/shims/desktop.h` (`stayWithoutWindows`) | my-mail ends | my-mail ends | it goes on, and the Dock brings the window back |
| Keys | `core/src/commands/mac.rs`, `OwnKeys.qml` | the list of §9.1 | the same, and Windows' own for its windows | the Mac's |

- **What Linux does over D-Bus stays in `core`**: it is safe Rust and belongs to what uses it. `crates/system` has what needs `unsafe`, which the
  workspace forbids: it is refused there too, and allowed in the files that call Windows or Apple's frameworks, each with its reason. A build for Linux
  has none of it.
- **The database's rights on Windows.** What is found open to others when the store opens is closed, by the same rule as on Linux: my-mail's own folder and
  the database's files. It is looked at first, because closing a folder goes through all that is in it. A file that belongs to the
  administrators counts as the user's: Windows gives them what an administrator makes. Files that SQLite makes beside the database have the folder's rights, so in a folder that is
  not my-mail's own, which only a test chooses, they are as open as that folder.
  These files are looked at in a way that keeps them from being deleted meanwhile (`open_beside`): Windows keeps the name of a deleted file until everybody has closed it, and
  a journal that is still there makes the next connection undo a change that was done.
- **The pipe** has the user's id and the session's in its name. Only the user may open it, and whoever knocks makes sure that it is the user's before a word
  is said. Another user can take the name first; then this user's starts don't find each other, and nothing is given away. That is accepted.
- **What Qt knows of the system** (`app/shims/system_facts.cpp`) is told to the core, which decides what it means, by the same rules as the portals'
  answers. The look is told before the window is made and waited for, so that the first frame is right. Qt's plugin for the network
  (`networkinformation`) belongs into the packages for Windows and macOS; without it the network is unknown. A network that reaches only the computers
  around is unknown too and not offline: companies often forbid the question by which Windows finds the internet, and mail would stop there.
- **Only `https`, `http` and `mailto` are opened as links**, on every system: to `ShellExecuteExW` anything else may be a program.
- **Programs among attachments** are known by one list for all systems (`core/src/reading/files.rs`), as a file is carried from one to another.
- **One my-mail on macOS.** The system starts a bundle once and gives the running one its links as events, for which the bundle's `Info.plist` has to name
  `mailto` (`CFBundleURLTypes`) and mail messages (`CFBundleDocumentTypes`). A second one still starts from a terminal or from a copy of the bundle, and two would write to one database. So the
  running one holds a lock (`running.lock`) in the folder for its state, which is the user's alone, and the kernel lets it go however my-mail ends; who
  doesn't get it says at the socket beside it what it was started with. The lock decides and never the socket, which a crash leaves behind. macOS gives a link only once the
  event loop runs. So a start that is about to hand over runs one without a window first, for at most a second, and hands its link over with it; and a start by a link shows the main window as well as the writing window; Linux and Windows show the writing window alone.
- **The systems' spell checkers** say what is a word and what was meant; everything else is ours, as with Hunspell's files (§9.7): what a word is, the
  Turkish letters, the order of the suggestions, up to four languages at once and the user's words, which are not taught to the system. They don't say with which letters a language
  is written, which is what tells a foreign word from a mistake: that comes from Unicode's lists (`icu_locale`, Unicode-3.0). `NSSpellChecker` is
  asked on the main thread, a word at a time, as `AppKit` promises nothing for others; my-mail's thread waits for it, and the main thread never waits for that one.
- **Which system it is** is one word, `Session.system` (`linux`, `windows`, `macos`), for what QML draws in another way. A test build takes it from
  `MY_MAIL_TEST_SYSTEM`, so that the two other looks can be seen and tested on Linux.
- **Windows' title area.** The window has no frame for Qt. `title_bar` gives its style the frame back, for which Windows draws shadow and corners and runs
  its animations, while Qt still answers that nothing of it takes room. Whatever answers `HTMAXBUTTON` gets the snap layouts, and then Windows tells of the
  pointer there as of its own title bar: so the button's hover, press and click come from `WindowChrome` and not from Qt. Windows also said that the pointer
  had left while it rested there, which took clicks away: whether it left is asked of the pointer's place. A maximised window's frame is put beyond the
  screen's edges, as wide as the scaling makes it; ours draws only on what of it is on the screen (`title_bar::maximised`), with a pixel left free for
  a taskbar that hides itself.
- **The Mac's title area.** Qt lets the window reach under the title bar, and needs help with two things (6.12, `qcocoawindow.mm`). It makes such a window as
  high as if it had a title bar besides, above its place: so `WindowChrome.opening` asks for that much less, and for a place, because a window that nearly
  fills the screen would otherwise begin over the upper edge. And its flag for a bar without a ground does nothing on Intel, where Apple's `BOOL` has 8 bits:
  so `title_bar::draw` tells AppKit itself, and that no title is to be written.
- **The Mac's menu bar** is described in plain Rust, tested on every system against the table in DESIGN §3.46, and only put into `NSMenu` on a Mac. Its lines never
  change, their words and whether they can be done do, when a menu opens. **Keys stay the windows'**: each key has one owner, and what it does depends on where the
  keyboard is, which the bar can't know. So the bar shows the keys and answers them only while no window has the keyboard. "Copy", "Bold" and their like press
  their own key. A command of the main window that is chosen while another one is in front waits until the main one has come to the front, five seconds at most.
- **The tasks in Windows' taskbar** start `my-mail --new-mail` and `my-mail --search`. The option goes the way of a link: to the my-mail that runs, or into the start.
- **What is not real yet, and in no package before it is**, is listed in the plan of the ports.

### 9.18 The interface of keys (Settings → Encryption, and looking for a key)

Written on 2026-12-24 from board Sec3Keys (DESIGN §3.40, §3.41); `PeopleKeys` on 2026-12-25. The stand-ins in `app/qml/tests/mock/` have exactly this and
`tests/qml.rs` (`the_contract_of_keys_is_kept`) compares them; `tst_Keys` defines the behaviour. The commands and events behind it are
the core's `keys` (`crates/core/src/keys/view.rs`). Passphrases go into the core and never come back; no property holds one.
Names, addresses, issuers and file names are untrusted, plain text: a name out of a key or certificate is a `DisplayName` from the
moment it is read, one line without anything that turns text around.

**An answer belongs to one dialog** (2026-12-25). Every command has a number (`KeysTask`), which comes back with its answer, and only the
dialog that waits for that number is changed by it. What comes for a dialog that was closed is told in a toast where the user has to know it.
Closing the dialog while a key is made doesn't call it off, as half a key can't be: "Set up…" for the same account shows the same
wait again and makes no second one, and when the key is there its backup is offered (on the page as the next step, elsewhere in a toast).

**What was typed goes with its piece of work.** The open step, what the core or the file chooser does for it and what was typed are one
value (`keys_piece.rs`), and there is one way out of it, `Piece::turn`: "Later", Esc, another dialog, Settings or the window closed, the
account removed. It drops everything at once, and the answer of a file chooser that is still open then counts for nobody. In the window
every field for a passphrase is a `SecretField`, which is empty when `piece` changes and has no other rule. Rust wipes its copies;
Qt's own text in a field is freed but can't be wiped for certain.

**`KeyPage`** (`QObject`; not `Keys`, which is a type of Qt that a name of ours would hide): the page, and the one step that is open over it.

| Member | Kind | Meaning |
| --- | --- | --- |
| `rows`, `act(row)` | `var` property, invokable | A row for each account, then keys that fit none: `{ name, address, icon, text, warning, action }`. The button sets a key up, manages it, or brings it in again. |
| `people` | `QString` property | How many people's keys are here: "6 people". |
| `askWhen`, `setAskWhen(index)` | `int` property, invokable | Never, After 15 minutes, When my-mail starts, Every time. |
| `inside`, `findInside(on)` | `var` property, invokable | "Find encrypted mail by its text": `{ on, ready, text, problem }`. Between a change and its end it isn't `ready`, and nothing more is asked. |
| `signs`, `offers`, `setSignsAll(on)`, `setOffersEncryption(on)` | `bool` properties, invokables | "Sign every message" and "Offer to encrypt when everybody can read it" (`Settings::sign_mail`, `Settings::offer_encryption`). |
| `canWork`, `failure`, `failureDetails`, `copyDetails()` | `bool` and `QString` properties, invokable | Whether encryption works on this computer, and why not. |
| `open()`, `leave()` | invokables | The page is seen, or no longer. `open` also tries again. |
| `step` | `QString` property | What is open: `limits`, `start`, `passphrase`, `file`, `backup`, `ready`, `manage`, `remove`, `blocked`, `damaged`, `unlock`, or nothing. |
| `piece` | `int` property | Another number each time what was typed has done its duty: with another step, file or key, and when the core begins to work with it. Every field for a passphrase is a `SecretField` and empties itself then. |
| `turns` | `int` property | Another number for each step that begins, of the same kind too. A step can be opened while the dialog of the last still fades away: the end of that fade closes only the step it belongs to. |
| `title`, `message`, `notice` | `QString` properties | Its words. |
| `busy`, `busyText` | `bool` and `QString` properties | The core works on it; the words only for what can take a moment. |
| `problem`, `passphraseProblem` | `QString` properties | Why it wasn't done; the second stands at the field. |
| `fileName`, `fileNote`, `needsPassword` | `QString` and `bool` properties | The chosen file, or where the backup is; whether the file asks for a password. |
| `lines`, `press(line)` | `var` property, invokable | One's own key line by line, and what a file left out: `{ lineId, name, text, action, groups, spoken }`. |
| `firstKey` | `bool` property | The backup belongs to the first steps. |
| `sendAlong`, `setGoesAlong(on)`, `canPublish` | `bool` properties, invokable | The public key goes along with messages; whether it can be given to others at all. |
| `goOn()`, `begin(makes)` | invokables | From the limits to the start; then a new key, or a file. |
| `lookAtPassphrase(passphrase)`, `passphraseChanges(passphrase)`, `takePassphrase(passphrase, again)` | invokables | The field was left; it is typed on; the button. The last gives `false` when it isn't good enough. |
| `later()`, `chooseFile()`, `openFile(password)`, `finish(publishes)` | invokables | No backup now; the file chooser; the file with its password; the last step, which alone sends a key to the public list. |
| `askToRemove()`, `saveFirst()`, `remove()` | invokables | Removing asks first. While a damaged file with keys is kept, the step is `blocked` instead. How many messages need the key is asked when the question opens (`KeysCommand::CountMessages`, `Store::messages_opened_with`); it changes `message` when it comes, and nothing waits for it. |
| `damagedFiles` | `int` property | How many damaged files with keys are kept: the page has a notice about them. |
| `showDamaged()`, `askToDeleteDamaged()`, `deleteDamaged()` | invokables | Shows their folder; opens the step `damaged`; its answer. What is deleted are the files the question was about (`DamagedFile`: name, size, time and SHA-256). When one was replaced, came or went meanwhile, nothing is, and it is asked anew with another `piece`. |
| `unlock(passphrase, untilClosed)` | invokable | What waited for it goes on by itself. |
| `close()` | invokable | Closes the step and drops what was typed. What the core works on goes on. |

**`KeySearch`** (`QObject`): "Find a key for Paul Novak". Nothing is asked anywhere before `look()`.

| Member | Kind | Meaning |
| --- | --- | --- |
| `open(address, name)`, `close()` | invokables | For this person. |
| `title`, `message`, `places` | `QString` properties | Whose, what asking tells, and whom. |
| `look()`, `lookText`, `busy` | invokable, `QString` and `bool` properties | "Look", or "Look again" when nothing was found. |
| `result`, `resultNote`, `found`, `useFound()` | `QString` and `bool` properties, invokable | What came of it. A key that was found is only offered. |
| `chooseFile()`, `fileProblem` | invokable, `QString` property | A file they gave the user. |
| `finished()` | signal | The key is here: the panel closes. |

**`PeopleKeys`** (`QAbstractListModel`): "People's keys", the page inside Settings → Encryption, one person on it, and what is asked over it.
People come first, then the companies the user trusts, which open nothing. The page is told first without who vouches for whom, then with
it. **Nothing here asks a server.** The step over it also opens for a message (§9.5, "Compare the key…", "Show the key"): then the page is open
in the core only as long as the step is. A key that isn't on the page, since it belongs to somebody else than the sender, is shown as the
message has it, and can't be compared.

| Role | Type | Meaning |
| --- | --- | --- |
| `name`, `initials`, `address` | `QString` | Without a name the address stands in its place; `address` is empty then, and for a company. |
| `said`, `sign` | `QString` | What is known of the key, and its icon: `check`, `key`, `warning` or `close`. Both are empty while it isn't known yet. |
| `company` | `bool` | It is a company, with Remove in its row. |

| Member | Kind | Meaning |
| --- | --- | --- |
| `open()`, `leave()` | invokables | The list or a person is seen, or no longer. `open` also tries again. |
| `state`, `emptyText` | `QString` properties | `loading`, `rows`, `none`, `not-found` or `failed`; the words for `not-found`. |
| `canSearch`, `search(text)` | `bool` property, invokable | Shows those whose name or address has this in it. |
| `failure` | `QString` property | Why the page isn't complete: encryption doesn't work here, or the data can't be read. |
| `chooseFile()`, `adding`, `fileProblem` | invokable, `bool` and `QString` properties | Keys of others from a file, how many people it may be; why some of them, or all, couldn't be used. |
| `openRow(row)`, `leavePerson()` | invokables | Opens the person in this row, `false` for a company; back to the list. |
| `showPerson(address)` | invokable | The person with this address, as soon as the open page has the people: "Show both keys" at a message. |
| `removeRow(row)` | invokable | The company in this row isn't trusted any more. Undo in the toast. |
| `person`, `personInitials`, `personAddress`, `personNote` | `QString` properties | Who is shown; `person` is empty when nobody is, also after the keys were removed. |
| `personKeys`, `press(line)` | `var` property, invokable | The keys, the one that is used first: `{ name, text, icon, action }`. The button opens the step that compares it, or shows it. |
| `personHint` | `QString` property | What a new key means until it is compared. |
| `compare(address, key)` | invokable | "Compare the key…" where a mail is written: the same step over whatever is shown, without the page. |
| `always`, `alwaysText`, `setAlways(on)` | `bool` and `QString` properties, invokable | "Always encrypt to Mateo". |
| `save()`, `removePerson()` | invokables | The key that is used as a file; every key of this person goes, with Undo in the toast. |
| `wanted` | `QString` property | Whom "Find a key…" is for: this person, or the address that was typed and that nobody here has. It opens `KeySearch`. |
| `step`, `title`, `message`, `notice` | `QString` properties | What is over the page: `compare`, `show`, `trust`, or nothing. |
| `turn` | `int` property | Another number for each step that opens, 0 with none: as `KeyPage.turns`. |
| `groups`, `spoken`, `groupsNote` | `var`, `QStringList` and `QString` properties | The fingerprint line by line, for reading out, and a word about other programs for the long ones. |
| `busy`, `busyText`, `problem` | `bool` and `QString` properties | The step's own: each step has a number, and an answer to another one is told in a toast or dropped, never shown here. |
| `say(theyMatch)`, `trust()`, `closeStep()` | invokables | The answers. `closeStep` is "Later" and "Don't trust it": it decides nothing. With several companies in a file the next one is asked about. A question about a company waits while another step is open. |

## 10. Packaging

Packages are downloaded from the project's GitHub release page (ROADMAP, phase 4). For Linux there are four: a
`.deb` and an AppImage with a Qt of their own, an `.rpm` with Fedora's (DEVELOPMENT.md, "Packages"), and the
**Flatpak** (`io.github.dogusp.my-mail`), the sandboxed way. The Flatpak is not on Flathub, whose rules accept no manifest written with AI help
(2026-12-23). The KDE runtime
only supplies Qt, WebEngine included (6.12, DEVELOPMENT.md, "Flatpak"); nothing of KDE's look is used. Distribution packages (Fedora, Arch…) are welcome
from their packagers; `my-mail` itself needs nothing beyond `cargo` and Qt.

Every package has **three programs in one folder**: `my-mail`, and the two it starts without rights, `my-mail-seal` for signed and encrypted mail
and `my-mail-pst` for Outlook's files. They are found by standing beside my-mail and in no other way: a path from a setting or the
environment could name a stranger's program. In the `.rpm` that folder is `/usr/bin`; started by hand they do nothing. `my-mail-seal` alone has our own OpenSSL in it
(`packaging/openssl`), built with the package from a source with a checksum. Their lock (Landlock and seccomp) needs no privilege and no permission, and holds
**inside Flatpak's sandbox** as it does outside.

**Random numbers before the lock** (2026-12-25). Sequoia seeds a generator of its own from the system for each random number, so a locked helper has to
reach the system's. OpenSSL built for Windows without `_WIN32_WINNT` asks the old CryptoAPI (`CryptAcquireContextW`), which loads a
library for each seed. Ours is built for Windows 10 and asks BCrypt, and `my-mail-seal` draws one number of each kind before it is locked
in. A failure of a library is logged with its place in the helper, and a lack of random numbers has a reason of its own (`Why::Random`).

## 11. Quality

- `cargo fmt`, `cargo clippy -D warnings`, `cargo test` and the QML tests (headless) in CI, Linux.
- Graph responses are recorded as fixtures and replayed with `wiremock`, so CI needs no account.
- Live tests run against real test mailboxes for every provider operation, locally before every
  change that touches a provider (never in public CI); a provider feature is done only when its live
  test passed (the `testing` skill).
- Parsers and the sanitiser get fuzz targets (`cargo fuzz`).
- Logs (`tracing`) never contain tokens, message bodies or addresses beyond what a bug report needs.
