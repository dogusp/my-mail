# my-mail

The owner's own mail client: **Rust core, Qt Quick interface, for Linux** (any distribution,
any desktop). Windows and macOS follow from the same code (2026-12-23). Phase 1 supports only Microsoft
365 and Outlook.com; every other provider follows. It stands on its own: no code is shared with the
owner's other projects.

Read `docs/ARCHITECTURE.md` and `docs/ROADMAP.md` before any work: they are the plan.

## Hard rules

- **Everything is written in English**: code, identifiers, comments and doc comments (docstrings),
  log and error messages, test names, file names, docs, commit messages, and the product itself. **The interface is English only, for good** (the owner's rule, 2026-12-15): no
  translations, no `.ts` files, no translation tooling.
- **Free and open source, forever** (the owner's rule, 2026-12-14): GPL-3.0-or-later. No paid tier,
  no paid features, no ads, no telemetry, no server of ours. Never add anything that phones home.
- **Linux, Windows and macOS** (the owner's decision, 2026-12-23; it replaces "Linux only" of 2026-12-15). Linux is
  developed and tested first; the other two follow from the same code. What belongs to one system (credential
  store, notifications, file chooser, folders, light/dark, sandbox, packages) lives behind a small interface in a
  file of its own, one per system, never scattered as `cfg` branches through logic. New code uses nothing that
  exists on Linux alone unless it is behind such an interface. A system counts as supported only after my-mail ran on it.
- **The same product on every Linux desktop.** No dependency on KDE, GNOME or any desktop: no
  Kirigami, no desktop styles, no KDE Frameworks. Our own controls draw everything; fonts are
  bundled. Only freedesktop standards and portals are used (notifications, Secret Service, file
  chooser, light/dark preference), never something one desktop alone has. Wayland first, X11 too.
- **The boundary.** All logic and state live in Rust (`crates/`); QML only draws and reports input.
  C++ only for the few shims Qt offers no other way to reach (ARCHITECTURE §2).
- **Mail is untrusted input.** HTML is sanitised in Rust and shown with JavaScript off and remote
  content blocked; nothing in a message runs or loads on its own; attachments never open by
  themselves.
- **Secrets.** Refresh tokens only in the OS credential store; never in files, logs, test fixtures
  or commits. The app is a public client and has no client secret.
- **The repository is public** (github.com/dogusp/my-mail). Nothing private goes in: no real mail,
  addresses, tenant ids of real organisations, host names, IPs or credentials. Check the diff
  before every commit. The commit email is the GitHub noreply address (set in this repo's config).
- **Decisions are recorded**: each one with its date in the list below and its reasoning in the
  docs (see "How to work").
- **Verification is real.** Something works only after it ran; say where it ran (desktop, Wayland
  or X11).
- **No shortcuts** (the owner's rule, 2026-12-15). Never solve a task the quick way: no stubs,
  hard-coded answers or "for now" paths in place of the real thing. Tests are complete (every
  branch, every error path, the edge cases), and **live tests run** against the test accounts for
  everything that talks to a provider. A provider feature without a passing live run is not done
  (the `testing` skill).

## How to work (the owner's standing instructions, 2026-12-14)

- **Do not ask; decide and continue.** Every decision, technical or visual, is taken by industry
  standards and by what is easiest for the user, written down with its reason (`docs/DESIGN.md` for
  the interface, ARCHITECTURE or this file for the rest) and the work goes on. The owner reviews
  afterwards. Only what truly needs the owner's own hands (an account in their name, a payment, a
  registration in their Microsoft or Google account) is listed under "Things the owner has to do by
  hand" in ROADMAP; everything else continues meanwhile, with fixtures and fakes where needed.
  **One exception: the look** (the owner's rule, 2026-12-15). Screens are drawn on the design canvas
  first; no interface code is written for a screen until the owner has approved its drawing.
  **Words are not part of that exception** (the owner's permanent rule, 2026-12-25): sentences, labels, button names and what screen readers
  say are never asked about again. Whoever writes a part words them in the voice of `docs/DESIGN.md`, from approved parts of the interface,
  puts them on screen with their tests and writes them into `docs/DESIGN.md` in the same change. The reviewers check them, and the owner
  reads them there. New screens and a new look are still drawn and approved first.
- **End to end, industry standard.** A milestone is built through every layer (core, bridge,
  interface, tests, docs, CI) to production quality, not as a prototype: typed errors, no panics in
  library code, documented public APIs, accessible and keyboard-operable interface, light and dark.
- **Write first, build once** (the owner's permanent rule, 2026-12-25; it replaces "test what changed" of 2026-12-22 and the
  checks before every commit). In this order:
  1. **Agents write** their whole part: code, screens, docs and its complete tests. **No agent compiles or runs anything**: no
     `cargo build`, `check`, `clippy`, `test` or `run`, no QML run, no test desk. `cargo fmt` is fine. As no compiler tells them,
     they read the types and signatures they use at their source, and their own diff from start to end.
  2. **Agents review** every part by reading, without building either. The writer mends what is found.
  3. **Everybody works in the repository itself** (the owner's permanent rule, 2026-12-25): agents write straight into the files of this
     checkout, each in an area of its own. No copies of the code, no patches to join, no second build folder. Two parts that need the same
     file come one after the other. Agents never commit, stash, reset or check out; the main session looks through the whole and commits.
  4. When every part is in, **the main session builds once and runs the whole suite once**, in the repository and its own `target/`: fmt,
     clippy, all tests, the QML and desk tests, and the app itself. **It starts only on the owner's word** (2026-12-25); a commit and push
     may come before it and then say that nothing was built. Always before a release. **What falls, the main session mends itself**, never an agent (the owner's permanent rule, 2026-12-25);
     after the mend only what fell and what the mend touched runs again.
  Nothing is left out for speed: no test skipped, weakened or made smaller. A part says plainly that it is **not built** until
  that build was green; nobody writes "works" before. Live tests against the test accounts come at the end, before the release.
  CI runs the whole suite on every push, in another environment: nobody waits for it, a red CI is fixed first. This goes into
  every agent's brief.
- **On the computer's own screen** (the owner's permanent rule, 2026-12-25): every test that opens the application, and every run to look at
  it, happens on the screen of this computer, where the owner can watch, never on a hidden one. The tests with a desk of their own keep their
  private keyring, bus, folders and keys, and show it as a window there: `MY_MAIL_SCREEN=$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY`. Only what has no
  window at all stays without one, and CI, which has no screen. Made-up data only, never the owner's own accounts or files.
- **At most five agents at the same time** (the owner's permanent rule, 2026-12-25), writers and reviewers counted together. What
  is left waits in a queue; a message to a finished agent wakes it and counts.
- **Work as a team of agents.** Plan the milestone, then hand independent parts to the agents in
  `.claude/agents/`: `rust-core`, `provider-api` for the core, `qml-ui` for the
  interface after `ux-designer` has decided how it works, `test-engineer` for the tests a part lacks,
  `code-reviewer` and `security-reviewer` on every part before it is committed, `release-engineer`
  for CI and packages. What the reviewers find is mended before the commit.
- **Skills** in `.claude/skills/`: `cxx-qt-bridge`, `qml-controls`, `testing`, `release`,
  `graph-mail`, `untrusted-content`. Read the relevant one before working in its area.
- **`main` only** (the owner's rule, 2026-12-15): the whole project is developed on `main`. No
  feature branches, no worktrees, no agent isolation; `.claude/settings.json` denies them and a
  hook refuses an agent started in a worktree. Agents work in the main checkout, one area each.
- **Nothing is left lying** (the owner, 2026-12-25): scratch files go into `target/tmp` and are deleted when the part is done.
- **Agents always report.** A `SubagentStop` hook (`.claude/hooks/subagent-report.py`) sends an
  agent that stops without a final report back to write one; nobody waits on a silent agent.
- **Commit and push to `main` without asking**: the owner's standing approval for this repository
  (2026-12-14). Small commits, each passing the checks above; no AI attribution trailers in commit
  messages. CI must stay green; a red CI is fixed first.
- **Never release on your own.** No version tag, no GitHub release, no package published
  until the product is complete, the owner has tested it on real accounts and says to
  release (the owner's rules, 2026-12-14 and 2026-12-15: no early releases). Until then, prepare
  everything a release needs (changelog, packaging, CI) and stop there. Commits and pushes to
  `main` need no permission.

## Working conventions

- Development and testing happen on the owner's Fedora machine (2026-12-15).
- Parts that follow the roadmap's milestones; mark a milestone done in ROADMAP.md
  in the change that finishes it.
- **Self-contained.** This project shares no code with the owner's other projects (`my-drive`,
  `my-kde`): its backend and its interface are its own. No shared crates or QML modules; what looks
  similar elsewhere is written here again, the way this project needs it.

## Design decisions

- **Rust + Qt Quick, `cxx-qt` bridge** (2026-12-14): chosen over Slint, egui, Flutter, GTK and web
  stacks for a native look that is identical on every desktop, with rich-text editing and HTML
  rendering ready in Qt.
- **Name: `my-mail`** (2026-12-14), a technical name.
- **Microsoft 365 first** (2026-12-14), through Microsoft Graph; the rest in later phases.
- **Linux only** (2026-12-15): replaced on 2026-12-23, see the last entries.
- **English only** (2026-12-15): the interface has one language, English; no translations.
- **Packaging** (2026-12-15): Flatpak on Flathub only; widened on 2026-12-23, see the last entries.
- **Complete tests and live tests, no shortcuts** (2026-12-15), the owner's rule (see Hard rules).
- **The look**: drawn on the owner's design canvas ("Mail client main screen", private to the owner)
  in the my-kde visual language (Ubuntu Sans, the my-kde graphite palette, Ubuntu's accent colours,
  thin stroke icons). Three directions drawn on 2026-12-14 (A three panes, B commander,
  C conversations); a proposal (D) drawn on 2026-12-15.
- **Design D approved by the owner** (2026-12-15); tokens, screens, keys and wording in
  `docs/DESIGN.md`: Outlook's three panes and shortcuts in my-kde's graphite and Ubuntu accents,
  WCAG AA in every state, undo instead of confirmation, English only; undrawn parts (palette,
  snooze, Focused/Other, compact, undo send) are drawn and approved before they are built.
- **M1 screens approved by the owner** (2026-12-15): the sign-in card's waiting and error states
  (browser, cancelled, already added, offline, blocked by policy, other errors with details, locked
  or missing keyring), Settings → Accounts (reorder, sign in again, remove) and the undo toast
  (removing an account asks nothing and offers Undo).
- **More sign-in states approved by the owner** (2026-12-15): signed in with a different account,
  the account removed meanwhile, the keyring refused the sign-in, my-mail couldn't write its data,
  and offline without an automatic retry.
- **M2 and M3 screens approved by the owner** (2026-12-22): the message list's states (Focused/Other,
  compact, an open conversation, first load, empty folders and filters with "Show all", an account
  that needs sign-in), the folder pane's, the status bar's, and the reading pane's twelve states.
- **M4, M5 and D1 screens approved by the owner** (2026-12-22): actions on messages and folders with
  their menus, pickers and undo toasts, the command palette and the shortcuts sheet; the writing
  window, undo send, Outbox and signatures; the agenda, the next-meeting card, search and
  notifications. With them: a **reply opens in the reading pane**, above the message, and can be moved
  to its own window (new mail and forward open their own window); an **empty subject** is asked about
  once, in a bar with "Send anyway"; snooze works while my-mail runs, or at its next start.
- **M7 screens approved by the owner** (2026-12-22): Settings (Appearance, Mail, Keyboard, About),
  automatic replies with their reminder, `mailto:` links, menus, draft recovery, the narrow window and
  long conversations. With them: a **double click opens a message in its own window**; **no sorting by
  size**; a message counts as **read when it is opened** (a setting changes it); text and files are
  **kept 3 months** on this computer (a setting changes it); automatic replies cannot be changed offline
  and their reminder stays while they are on. Every screen of phase 1 is now approved.
- **Two search parts approved by the owner** (2026-12-22) that the D1 board did not show: "Between two
  dates…" in the date menu, with the pickers' calendar, and "Best match first" in the results' sort menu.
- **Two more settings approved by the owner** (2026-12-22), on the Notifications page: "Show
  notifications" and "Show the next meeting", both on at first (board M7Notifications, drawn after the
  approval from the approved Settings rows).
- **Spell checking and the Cut, Copy, Paste menu while writing approved by the owner without a drawing**
  (2026-12-22), on the condition that they follow the approved design: the menus and tokens of
  `docs/DESIGN.md`, nothing new in the look.
- **Removing an account with changes that have not reached the server asks first** (approved by the owner
  without a drawing, 2026-12-22), in the approved confirmation dialog, as with unsent mail: it says how many
  changes would be lost, with "Remove anyway" and "Cancel". With nothing waiting it asks nothing, as before.
- **A message that draws its own boxes is shown on the white paper too** (approved by the owner without a
  drawing, 2026-12-23), as messages with their own colours are: drawn on our own ground, a message could
  imitate one of our bars. Plain messages stay on the theme's ground.
- **Three small parts approved by the owner without a drawing** (2026-12-23), built from approved parts only:
  a draft that exists only on this computer is shown in Drafts with small faint words "On this computer",
  replaced once it is saved to the server; **"Propose a new time"** on an invitation uses the approved
  date-and-time picker, with a "free / conflicts with…" line and an optional note; and while a file is still
  being copied the writing window says "Will send when photos.zip is attached".
- **Messages with colours of their own are darkened in the dark theme** (approved by the owner without a drawing, 2026-12-26; it changes the
  white paper of 2026-12-22 and 2026-12-23): by the web engine's own dark mode, on dark paper, with a button in the sender's row for the original
  colours and the switch "Darken messages" in Settings → Appearance.
- **App icon chosen by the owner** (2026-12-23, board AppIcon, idea C): a letter coming out of its envelope, in
  the default blue; the first-start screen shows the same mark.
- **The whole product before the first release** (the owner, 2026-12-23): after phase 1's work, every other
  provider (Gmail and Google Workspace, IMAP and SMTP for Yahoo, iCloud, Fastmail and any server), the full
  calendar with meetings, and contacts, built together on one common base; and S/MIME and OpenPGP, rules, import
  and export beside them. Nothing is left for after the release, and the release is one. Live tests stay at the
  very end.
- **The calendar's screens approved by the owner** (2026-12-23, boards Cal1Views, Cal2Event, Cal3Editing,
  Cal4States): mail and calendar in one window, work week first, the agenda as the fifth view, invitations and
  changes waiting for Undo like mail, every drag with a keyboard way. With them: the next-meeting card can turn
  into a reminder, Settings gets a Calendar page; events take **their calendar's colour**; Microsoft's extra
  permission for colleagues' calendars is **asked for only when it is used**; **no company room list**, rooms used
  before are suggested.
- **The screens for adding any account approved by the owner** (2026-12-23, boards Acc1Adding, Acc2Servers,
  Acc3Living): the address first, the provider's kinds below; app passwords explained step by step; no connection
  without encryption; Gmail's labels as categories; an account's own settings page; "We don't know if this was
  sent" for servers that prove nothing. With them: Gmail offers the **app password first** (mail only) and the
  user's **own Google client** second, which is in the first release because Google's calendar and contacts need
  it; Gmail's bin is **named as the server gives it**.
- **The contacts screens approved by the owner** (2026-12-23, boards Con1People, Con2Everywhere): contacts as the
  third place beside Mail and Calendar, one person in two accounts as one row, a small card from any sender,
  nobody saved without being asked. With them: the bottom switch shows **the word of the place one is in and signs
  for the others**; a click on a sender's name opens the card and the address details move to the row's arrow; the
  **company directory is in the first release**, its permission asked for only when it is used.
- **The screens for signed and encrypted mail approved by the owner** (2026-12-23, boards Sec1Reading, Sec2Writing,
  Sec3Keys): one "Encrypt" switch that also signs, nothing goes out readable by accident, the backup right after
  making a key, the limits in plain words; removing a key **asks first**, as nothing can bring it back. With them:
  **no smart cards or security keys** in the first release (they can't be tested without the hardware); keys are
  looked for at the other side's server and keys.openpgp.org **only when the user presses the button**.
- **The screens for rules, import and export approved by the owner** (2026-12-23, boards Rul1Rules, Rul2Import): a rule
  reads as a sentence and says where it runs; imports go into a new folder, can be paused and name every loss.
  With them: old mail is brought **only into an account**, not into a place on this computer alone; **no
  forwarding rules** are made in my-mail, those made elsewhere are shown. Every screen of the product is now
  approved.
- **Every system, downloaded directly** (the owner, 2026-12-23): packages for Linux (Flatpak, AppImage, `.deb`,
  `.rpm`), Windows (`.exe`) and macOS (`.dmg`), offered on the project's GitHub releases. No app store of
  Microsoft or Apple and no paid signing: the user allows the app once, and the guide says how. All of them belong to
  the first release. The Flatpak stays the sandboxed way on Linux.
- **Packages, settled with the owner** (2026-12-23, after `target/plans/ports.md`): the Flatpak is offered on GitHub
  and **not on Flathub**, whose rules accept no manifest written with AI help; that rule is respected, never worked
  around. Windows gets an **`.exe` only**, no `.msi` for now. It is **not signed**: the free signing by SignPath
  Foundation, planned here at first, was dropped by the owner (2026-12-26).
- **The screens for macOS, Windows, new versions and small corrections approved by the owner** (2026-12-23, boards
  Mac1Window, Win1Window, AboutUpdates, Small1Corrections): the Mac's own window buttons and menu bar, Windows 11's
  title bar with snap layouts and contrast themes; "Check for a new version" asks GitHub **only when the user presses
  it**, and my-mail downloads and installs nothing by itself. With them: **Close turns red on Windows only**; the number
  of unread mail on the **Dock and taskbar icon**, with a switch; the smallest window is **500 wide, one pane at a time
  below about 740**, on every system; the Mac's keys follow **Outlook for Mac**, after Apple's reserved ones; a **note
  when a version is three months old**, in About and once a month at the foot of the window.
- **The last undrawn parts approved by the owner** (2026-12-23, boards Last1Questions, Last2SharedAndMac, Last3Narrow):
  the question before "this one and all later ones" at Google, a company's own mail server inside the network (entered by
  the user, never followed on a domain's word), the keyring locked at the start, opening a colleague's calendar, the Mac's
  keys for calendar, contacts, rules and Encrypt, and every place in a narrow window. With them: a narrow **month shows
  marks in place of titles**; on a Mac **⌘T is Today in the calendar and Mark as read in mail**; pictures left out for
  lack of room say **"Some pictures are not shown because there are too many."** Every screen of the product is drawn and
  approved.
- **Four small parts accepted by the owner without a drawing** (2026-12-23), built from approved parts only: the question on
  the import page about Google Takeout's labels in a language my-mail doesn't know for certain (its guess is filled in, the
  user confirms or changes it); a signature made for somebody else ("Mateo signed this for somebody else, not for you.");
  choosing a key when a message hides its recipients ("This message doesn't say which of your keys it is for. Which one
  should my-mail try?"); and a calendar server that doesn't say who sends the invitations: the user chooses between
  saving without telling anybody and inviting by mail, nothing is chosen silently.
- **Moving an event to another calendar, and which calendars can be deleted, approved by the owner without a drawing**
  (2026-12-23), built from approved parts only: by menu, drag or `Ctrl+Shift+V`; without guests and losses it asks nothing and
  can be undone; a meeting that has to be made anew asks first ("4 people get two mails", "Move and tell them", "Go back"); a
  move that is cut off goes on by itself; an account's main calendar can't be deleted, only hidden.
- **The header and my-kde 2.9's colours approved by the owner** (2026-12-23, boards Header 1 and Header 2; the owner's own
  wish): round window buttons as in my-kde (on Linux; Windows and macOS keep the system's), a button that hides the reading
  pane (`Ctrl+Shift+B`) and a main menu (`F10`); the search field stays in the middle and becomes a magnifier only where there
  is no room. Neutral greys in place of the cool graphite, my-kde's eight accents in place of Ubuntu's ten. With them: the
  reading pane stands on the list's ground; the selected message takes the accent in full with white words, folders a tint; the
  gear and the "Press ?" hint move into the main menu; an accent that no longer exists becomes the nearest one without asking.
- **Boards Small 2, Small 3 and Small 4, and the sentences without a board, approved by the owner** (2026-12-24): the small
  parts of Small 2, invitations by mail (Small 3), import and saving (Small 4). With them: calendars and contacts are also
  brought in from files and saved to files (`.ics`, `.vcf`, Google Takeout, `.pst`); a "Choose a folder…" button; messages
  that are already in other folders of the account come in again. Without a drawing, worded in `docs/DESIGN.md`: the spelling
  hints for Windows and macOS, Gmail's automatic replies and rules, bringing old mail into Microsoft, the results and losses of
  an import, search over several accounts, what is lost when a calendar or an account is removed, and the calendar's rare
  states (clock changes, repetitions that can't be shown in full or worked out).
- **Changing a whole series at Microsoft asks first when single meetings would lose what is different in them** (approved by
  the owner, 2026-12-24; it changes what was approved before): "Change the whole series?" with their number; with none it asks
  nothing. A hidden calendar of one's own still reminds, a colleague's or a subscribed one never does.
- **The rare states of encrypted mail, and the rest of deleting a calendar, approved by the owner without a drawing**
  (2026-12-24), worded in `docs/DESIGN.md` §3.39 to §3.41 and §3.27: why a message can't be opened (no "Open anyway"), what a
  doubtful signature means, nothing sent readable in place of encrypted, a server that doesn't answer is not "no key", and
  passphrases that are easy to guess are refused.
- **The small texts that had no approval noted, approved by the owner without a drawing** (2026-12-24), worded in
  `docs/DESIGN.md`: an invitation that may not have been sent and earlier meetings changed by Microsoft (§3.29), a key part kept
  elsewhere, no Encrypt button for an account without a key, sixteen groups for keys of version 6, a passphrase gone from the
  keyring (§3.39 to §3.41), and the "not drawn" rows of §6. Two texts still to be written follow the same voice: the "Contacts"
  switch of an account (§3.35) and what encryption doesn't do in the first release (§3.41).
- **The words shown when my-mail is removed from Windows, approved by the owner without a drawing** (2026-12-24), in
  `docs/DESIGN.md` §3.45: mail, settings and sign-ins stay on the computer unless the user answers "Yes" to the one question.
- **Three sentences approved by the owner without a drawing** (2026-12-24), in `docs/DESIGN.md`: both names when a domain says that
  its incoming and outgoing mail are at different domains (§3.34), and the two of the Windows Setup for a wrong folder (§3.45).
- **Two more sentences approved by the owner without a drawing** (2026-12-24), in `docs/DESIGN.md`: my-mail's copy of an attached file
  is damaged or gone (§6), and removing my-mail from Windows also deletes the keys for encrypted mail (§3.45, only when there are any).
- **Five small parts approved by the owner without a drawing** (2026-12-24), worded in `docs/DESIGN.md`: the panels "Groups…" and
  "Add people…" (from the approved category picker) and the contacts' sentences (§3.38), guests who may have got mail for later
  meetings (§3.29), a calendar the organisation forbids (§3.30), the rules' conditions that no board shows (§3.42), and a text too
  long to show in full (§6).
- **More words for an import approved by the owner without a drawing** (2026-12-24), in `docs/DESIGN.md` §3.43: messages nobody could
  look for, what is lost from events and contacts, and a server after which an import can't be taken out again by itself.
- **The new words of four groups approved by the owner without a drawing** (2026-12-25), as long as they follow the approved design's voice:
  the rules' screens (§3.42), import and saving (§3.43), contacts (§3.36 to §3.38, with "Add a number") and keys (§3.41, with people's keys
  and a damaged file with keys). Each is written into `docs/DESIGN.md` with the change that shows it. The open questions about invitations by
  mail are not among them.
- **The words of six more groups approved by the owner without a drawing** (2026-12-25): the calendar's sentences (why a change couldn't be saved,
  too late to take back, an event that is gone, reminders and the event's window); a change of "this one and all later ones" that was cut off; invitations by
  mail (a change that comes from somebody other than the organiser gets a warning and no buttons; where the sender can't be checked, a button writes a
  guest's answer into the calendar; mails to others have plain subjects such as "Accepted: Q1 planning"); setting up Gmail's calendar and contacts ("Not just
  yet", "Your other calendars leave my-mail"); labels ("Find a label", "Show all", "Hide all"); and the changed words of an import ("Contacts into your
  address book"). Each is written into `docs/DESIGN.md` with the change that shows it.
- **More words approved by the owner without a drawing** (2026-12-25): saving calendars and contacts as files (with the losses named, and the warning kept
  when the server doesn't give out the contacts' pictures; no extra entries for it in the menus of contacts and calendars); a reminder's first line far ahead
  ("Starts tomorrow at 10:00") and "Opens the event in the calendar"; the two toasts of labels ("Labelled Travel/Norway, out of Spam", a label in another
  account); and "Stop here" while an import waits for a permission.
- **The words for writing encrypted mail approved by the owner without a drawing** (2026-12-25), in `docs/DESIGN.md` §3.40: more cases of the approved
  bars, the Outbox's reasons, the dialog "What does encrypting do?", the toasts, what is read aloud, and "This draft was encrypted by another program, so
  my-mail can't open it for writing."
- **Nine more texts of the event's window approved by the owner without a drawing** (2026-12-25): what a calendar can't keep, a text too long for an event,
  what was changed elsewhere, "Couldn't open “Offsite”.", people who can't be shown, an Undo that comes too late ("Too late to take that back: “Design
  review” is cancelled.") and "Nobody can say whether “Design review” was cancelled." Each is written into `docs/DESIGN.md` with the change that shows it.
- **Eight more texts of the calendar approved by the owner without a drawing** (2026-12-25): the choices of "Remind me" ("None", "When it starts", "5 minutes
  before" to "1 day before"), "The end is before the start.", "From your mailbox, me@example.com", "There are more. Type another word, or choose fewer days.",
  a time moved to another day, "Couldn't open this event.", "In your calendar it repeats in another way." and "the organiser" where an invitation names nobody.
  Each is written into `docs/DESIGN.md` with the change that shows it.
- **Five texts about who is free approved by the owner without a drawing** (2026-12-25): "Mara Lindqvist may be busy until 16:00", more than two people in one
  line ("… and 2 more can't", "3 aren't known"), "Jonas Weber is busy until Friday, 09:00", "Taken until 14:30" for a room, and what screen readers say about a
  person's day. Each is written into `docs/DESIGN.md` with the change that shows it.
- **Six texts for opening a colleague's calendar approved by the owner without a drawing** (2026-12-25): "Work has to be signed in again first.", "The keyring
  is locked. Unlock it and try again.", "Your organisation doesn't let my-mail open calendars of others.", "Microsoft doesn't answer. Try again in a moment.",
  "Couldn't save this on your computer. Try again." and "Changes in Mara's calendar aren't saved online yet. Try again when they are."
- **Four small variants for setting up Gmail's calendar and contacts approved by the owner without a drawing** (2026-12-25): "Your other contacts leave my-mail",
  the sentence for calendars and contacts at two servers, "A change to your calendar or contacts hasn't reached dav.example.org yet. my-mail changes nothing
  until that is done.", and "2 stars that are only on this computer go with them."
- **More words approved by the owner without a drawing** (2026-12-25): for encrypted mail the question before a key is removed that drafts need ("Remove this key?",
  "Remove anyway"), the limit "What you wrote before you switched Encrypt on may stay on this computer's disk for a while, though my-mail deletes it." and
  "“Lunch” wasn't sent: my-mail was closed before it knew whether to encrypt it. It is in Drafts."; "2 more may be busy"; the sentences about a colleague's
  calendar where nobody knows the name, with the mail that asks for it; and "1 star that is only on this computer goes with them."
- **Small words of the event's form, and one of saving, approved by the owner without a drawing** (2026-12-25): "Give the event a title.", "Choose a day.", "Once
  less often", "Once more often", "Last day", "Couldn't save “Lunch with Sam”.", "Sending…" and "Saving…" beside Discard, and "the name each contact is filed
  under is missing".
- **Six texts of invitations by mail approved by the owner without a drawing** (2026-12-25): "2 people have no mail address and weren't told.", "2 people couldn't be
  told of “Offsite”.", "Cancelled “Offsite”. my-mail told nobody.", "my-mail isn't sure the cancellation of “Offsite” was sent.", "Couldn't write the mail about
  “Offsite”. Nobody was told." and "It may have told them already, or not." Each is written into `docs/DESIGN.md` with the change that shows it.
- **Mails about meetings to somebody marked "Always encrypt" ask first, approved by the owner without a drawing** (2026-12-25): they can't be encrypted, so nothing goes
  out readable by itself. "Send this without encryption?" ("Send anyway", "Don't send"), "Mateo Silva wasn't told of “Offsite”. You always encrypt to them, and mails
  about meetings can't be encrypted.", and the limit "Mails about meetings, such as invitations and answers, can't be encrypted." With them: "5 more reminders" with
  "Open", one notification for what is left when more than three reminders come within a minute.
- **Three texts about the files of an event approved by the owner without a drawing** (2026-12-25): "This calendar can't keep the attached files.", "Couldn't save “Offsite”.
  my-mail's copy of an attached file is damaged or gone. Attach the file again." and "Can't be opened from here". With them the owner's rule that words are not asked about
  any more (see "How to work").
- **JMAP comes after the first release** (the owner, 2026-12-25): Fastmail works through IMAP, SMTP, CalDAV and CardDAV in the first one.
