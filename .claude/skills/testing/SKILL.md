---
name: testing
description: How my-mail is tested: unit, integration with recorded fixtures, property and fuzz tests, QML tests, live tests against test accounts, and running the app. Read before claiming anything works and before every commit.
---

# Testing

Nothing is "done" until it ran. Report real results, with output when something fails.

## The owner's rule (2026-12-15): no shortcuts

- Never solve a task the quick way. No stub, `todo!()`, hard-coded answer or "for now" path stands in
  for the real implementation, and none is committed as if it were finished.
- Tests are **complete**: every branch of logic, every error path the code handles, the edge cases
  (empty, huge, unicode, malformed, timeouts, throttling, offline). A happy-path test alone is not
  a test suite.
- **Live tests always run** for anything that talks to a provider. Fixtures prove the code reads what
  it was given; only a live run proves the provider still sends that. A provider feature is done only
  when its live test ran against a real test account and passed.

## Layers
| Layer | What | Command |
| --- | --- | --- |
| Unit | each crate's logic, no network, no Qt | `cargo test --workspace` |
| Keys, with the program that ships | what is signed and encrypted, by `my-mail-seal` itself | `packaging/openssl/helper.sh system build`, then `MY_MAIL_SEAL=$PWD/target/debug/my-mail-seal cargo test -p my-mail-core --features my-mail-core/real-helper --lib -- keys protection` |
| Integration | provider clients against recorded responses (`wiremock`), crates together | `cargo test --workspace` |
| Property | invariants with random input (`proptest`) | part of `cargo test`; more cases with `PROPTEST_CASES=10000` |
| Fuzz | parsers of untrusted input (`cargo fuzz`) | `cargo +nightly fuzz run <target> -- -max_total_time=120` |
| QML | views and controls (Qt Quick Test), headless | `QT_QPA_PLATFORM=offscreen` with the app's QML test runner |
| Live | real provider, test accounts only | `MY_MAIL_LIVE=1 cargo test --workspace -- --ignored` |
| App | the built app, run and used | `cargo run -p my-mail` on Linux, Wayland and X11 |

**When they run** ("Write first, build once" in `CLAUDE.md`, the owner's permanent rule, 2026-12-25): agents write tests and
run none. When all parts are in and the owner has said so, the main session runs `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`
and every row above except the live tests once, before the push. Independent suites run side by side as long as the computer
carries it. What falls the main session mends itself, never an agent, and only that and what the mend touched runs again. Live tests come at
the end, before the release.

## Live tests
- Marked `#[ignore]` and gated on `MY_MAIL_LIVE=1`, so public CI and contributors without accounts
  skip them. That is the only reason they are ignored; locally they are run, not skipped.
- They use **test accounts only** (a Microsoft 365 work mailbox and an Outlook.com personal mailbox,
  both created for testing), signed in once through the app; the refresh token is read from the OS
  credential store. Account details are never written in the repository.
- Each provider operation has a live test: sign-in and refresh, folder and message delta, read,
  flag, move, delete, drafts, send with and without attachments (an upload session over 3 MB),
  invitation answers, search, throttling behaviour.
- They create what they need, check it on the server, and clean up after themselves; they tolerate
  leftovers from a crashed run.
- When no test account exists yet, say so in the report: the work is **not done**, it stays open in
  ROADMAP until the live run passes.

## Recording fixtures
Capture a real response once from a test account, then scrub it: tokens, tenant and user ids, names,
addresses, file names and content become placeholders. Commit only scrubbed fixtures. Refresh them
when a live test shows the provider's answer changed.

## Running the app
Build and run it on this Fedora machine, **on its own screen** (the owner's rule, 2026-12-25), on Wayland and on X11, in light and dark. The
tests with a desk show it there with `MY_MAIL_SCREEN=$XDG_RUNTIME_DIR/$WAYLAND_DISPLAY`; without it they run hidden, as in CI. Exercise the changed
screens with mouse and with keyboard only, and say where it ran. Screenshots go to a scratch folder,
not the repository.

## Never
Never weaken an assertion, mark a test ignored or delete a test to make it pass; fix the cause. Never
run tests against a personal account with real data.
