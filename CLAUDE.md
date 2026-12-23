# my-mail

The owner's own mail client: **Rust core, Qt Quick interface, for Linux only** (any distribution,
any desktop). Windows and macOS are not targets and never will be. Phase 1 supports only Microsoft
365 and Outlook.com; every other provider follows. It stands on its own: no code is shared with the
owner's other projects.

Read `docs/ARCHITECTURE.md` and `docs/ROADMAP.md` before any work: they are the plan.

## Hard rules

- **Everything is written in English**: code, identifiers, comments and doc comments (docstrings),
  log and error messages, test names, file names, docs, commit messages, and the product itself. **The interface is English only, for good** (the owner's rule, 2026-12-15): no
  translations, no `.ts` files, no translation tooling.
- **Free and open source, forever** (the owner's rule, 2026-12-14): GPL-3.0-or-later. No paid tier,
  no paid features, no ads, no telemetry, no server of ours. Never add anything that phones home.
- **Linux only** (the owner's rule, 2026-12-15). No Windows or macOS code paths, builds, CI jobs,
  packages or docs; do not add `cfg(windows)`/`cfg(target_os = "macos")` branches or keep
  "portable" abstractions that exist only for them.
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
- **End to end, industry standard.** A milestone is built through every layer (core, bridge,
  interface, tests, docs, CI) to production quality, not as a prototype: typed errors, no panics in
  library code, documented public APIs, accessible and keyboard-operable interface, light and dark.
- **Tests always run.** Unit, integration (recorded fixtures), property, fuzz and QML tests, live
  tests against the test accounts, and running the app on Linux. Before every commit:
  `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`,
  the tests of what changed (next rule), plus the live tests when the change touches a provider. The `testing`
  skill has the details. Report real results only.
- **Test what changed, once** (the owner's rule, 2026-12-22). While working and before a commit, run only
  the tests of the crates, controls and views that changed (`cargo test -p <crate>`, a filter, or
  one QML file), once. Never the whole workspace, never the same green tests again "to be sure", no
  long fuzz runs or benchmarks for a change that does not touch them. CI runs the whole suite on
  every push, in another environment, and is the safety net: nobody waits for it, a red CI is fixed
  first. One green run here is enough to push. A test that fails now and then is
  repeated only to find out why. This goes into every agent's brief.
- **Work as a team of agents.** Plan the milestone, then hand independent parts to the agents in
  `.claude/agents/` in parallel: `rust-core`, `provider-api` for the core, `qml-ui` for the
  interface after `ux-designer` has decided how it works, `test-engineer` after every change,
  `code-reviewer` and `security-reviewer` on every diff before it is committed, `release-engineer`
  for CI and packages. Fix what the reviewers find before committing.
- **Skills** in `.claude/skills/`: `cxx-qt-bridge`, `qml-controls`, `testing`, `release`,
  `graph-mail`, `untrusted-content`. Read the relevant one before working in its area.
- **`main` only** (the owner's rule, 2026-12-15): the whole project is developed on `main`. No
  feature branches, no worktrees, no agent isolation; `.claude/settings.json` denies them and a
  hook refuses an agent started in a worktree. Agents work in the main checkout, one area each.
- **Agents always report.** A `SubagentStop` hook (`.claude/hooks/subagent-report.py`) sends an
  agent that stops without a final report back to write one; nobody waits on a silent agent.
- **Commit and push to `main` without asking**: the owner's standing approval for this repository
  (2026-12-14). Small commits, each passing the checks above; no AI attribution trailers in commit
  messages. CI must stay green; a red CI is fixed first.
- **Never release on your own.** No version tag, no GitHub release, no package published
  (Flathub) until the product is complete, the owner has tested it on real accounts and says to
  release (the owner's rules, 2026-12-14 and 2026-12-15: no early releases). Until then, prepare
  everything a release needs (changelog, packaging, CI) and stop there. Commits and pushes to
  `main` need no permission.

## Working conventions

- Development and testing happen on the owner's Fedora machine (2026-12-15).
- Small, tested steps that follow the roadmap's milestones; mark a milestone done in ROADMAP.md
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
- **Linux only** (2026-12-15): Windows and macOS dropped for good, by the owner.
- **English only** (2026-12-15): the interface has one language, English; no translations.
- **Packaging** (2026-12-15): Flatpak, published on Flathub; nothing else.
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
