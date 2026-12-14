# my-mail

The owner's own mail client: **Rust core, Qt Quick interface, the same product on every platform**
(any Linux distribution and desktop, Windows, macOS). Phase 1 supports only Microsoft 365 and
Outlook.com; every other provider follows. A sister project, `my-drive` (OneDrive, Google Drive and
more), is built the same way in its own repository, and `my-kde` is the owner's KDE theme.

Read `docs/ARCHITECTURE.md` and `docs/ROADMAP.md` before any work: they are the plan.

## Hard rules

- **Everything is written in English**: code, comments, file names, docs, commit messages.
- **Free and open source, forever** (the owner's rule, 2026-12-14): GPL-3.0-or-later. No paid tier,
  no paid features, no ads, no telemetry, no server of ours. Never add anything that phones home.
- **The same product everywhere.** No dependency on KDE, GNOME or any desktop: no Kirigami, no
  desktop styles, no KDE Frameworks. Our own controls draw everything; fonts are bundled. Only
  freedesktop standards and portals are used on Linux (notifications, Secret Service, file chooser,
  light/dark preference), never something one desktop alone has.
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
- **Visual decisions belong to the owner**: propose options (a design canvas), never settle the look
  alone. Record each decision with its date below.
- **Verification is real.** Something works only after it ran; say which platforms it ran on.

## Working conventions

- Development happens on Windows; Linux is tested in a Fedora VM. Build and run on both.
- Small, tested steps that follow the roadmap's milestones; mark a milestone done in ROADMAP.md
  in the change that finishes it.
- Code shared with `my-drive` (sign-in, the Graph client, the controls and the theme) is written
  to be extracted into a shared crate and QML module later: no mail-specific names in it.

## Design decisions

- **Rust + Qt Quick, `cxx-qt` bridge** (2026-12-14): chosen over Slint, egui, Flutter, GTK and web
  stacks for a native look that is identical everywhere, with rich-text editing and HTML rendering
  ready in Qt.
- **Name: `my-mail`** (2026-12-14), a technical name in the family of `my-kde` and `my-drive`.
- **Microsoft 365 first** (2026-12-14), through Microsoft Graph; the rest in later phases.
- **Packaging** (2026-12-14): Flatpak on Linux, an installer on Windows, an app bundle on macOS.
- **The look**: not decided yet. Three directions were drawn on 2026-12-14 (three panes,
  commander, conversations); the owner picks.
