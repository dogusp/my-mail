---
name: release
description: How my-mail is versioned, built in CI and released: GitHub Actions on Linux, the Flatpak, changelog, tags. Read before changing CI or cutting a release.
---

# CI and releases

## CI (`.github/workflows/ci.yml`)
- Triggers: every push and pull request.
- Linux (Windows and macOS have `ports.yml`, started by hand and by changes to itself): install Qt (pinned version) and Rust, then
  `cargo fmt --check`, `cargo clippy -- -D warnings`, `cargo test --workspace`, and the QML tests
  under a headless display (`QT_QPA_PLATFORM=offscreen`).
- `cargo deny check` (advisories, licences: all GPL-3.0 compatible, bans) on Linux.
- A Flatpak build on Linux.
- Cache cargo and Qt downloads. CI must be green; a red CI is fixed before anything else.

## Who releases
Only the owner decides when a release goes out, after testing the build on real accounts. Without
their word: no `vX.Y.Z` tag, no GitHub release, nothing published. Everything else in this file can
be prepared in advance.

## Versions
- Semantic Versioning, one version for the workspace. `CHANGELOG.md` in Keep a Changelog form:
  user-facing words, `Unreleased` on top.
- Release: move `Unreleased` under the new version and date, bump `Cargo.toml`, commit
  "Release X.Y.Z: <headline>", tag `vX.Y.Z`, push, create the GitHub release with that changelog
  section as notes, attach the packages and their SHA-256 checksums.

## Packages
- Linux: Flatpak (`packaging/flatpak/`; from GitHub, **never submitted to Flathub**: it accepts no manifest made with AI help), AppImage, `.deb`, `.rpm`.
- Windows (`.exe`, no `.msi`) and macOS (`.dmg`). No app stores and no paid signing (the owner,
  2026-12-23): the guide says how to allow the app once. Checksums for every file.
- Windows' and macOS' are built and tried by `ports.yml` (`packaging/windows`, `packaging/macos`), which `release.yml` calls for them.
- `.deb`, AppImage and `.rpm`: `packaging/build-packages.sh`, then `packaging/test-packages.sh` (clean systems in
  containers) and `packaging/collect-sources.sh` (Qt's source, which has to be published beside them).
  DEVELOPMENT.md, "Packages", has the rest, with what only a virtual machine can show (AppArmor on Ubuntu).
- **The `.deb` and the AppImage carry Qt WebEngine**: every security release of it is followed by one of ours within
  days. New versions go into `packaging/bundle/qt.txt` and `packaging/sources.txt` together.
- `release.yml` builds and tries all of them from the tag and drafts the release; it publishes nothing.
- **Try it before the tag:** `gh workflow run release.yml --ref main` does the same for a commit, without a draft; its files are an artifact for 3 days.
- `packaging/assemble-release.sh` decides which files a release has. A new package is added there, in its test and in DEVELOPMENT.md, "Releases".
