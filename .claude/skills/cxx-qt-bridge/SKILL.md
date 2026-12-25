---
name: cxx-qt-bridge
description: How my-mail connects its Rust core to Qt Quick with cxx-qt: QObjects, properties, invokables, signals, list models, threading, the build. Read before touching app/src or adding anything QML calls.
---

# The cxx-qt bridge

`cxx-qt` (by KDAB) generates Qt objects from Rust. Its API changes between minor versions: pin one
version in `Cargo.toml` and check every pattern below against **the book of that version**
(https://kdab.github.io/cxx-qt/book/) before using it.

## Shape of the bridge
- One `#[cxx_qt::bridge]` module per exposed object, in `app/src/bridge/`, registered as a QML
  singleton of the `MyMail` module (`#[qml_element]` + `#[qml_singleton]`); `Main.qml` passes the
  singletons to the views as `required property` values (ARCHITECTURE §9.1).
- QObjects (`#[qobject]`) hold what the view binds: properties (`#[qproperty(...)]`; fixed words
  are `CONSTANT`), invokables (`#[qinvokable]`) that turn a user action into a core **command**,
  and signals (`#[qsignal]`) for one-off notices.
- Each object has a plain-Rust **view module** next to it (`sign_in_view.rs`, `accounts_view.rs`,
  `toast_view.rs`, `session_view.rs`): what its properties show, computed from the core's events,
  and what its invokables send. The QObject only copies the view into properties (emitting a
  change signal only for what changed) and sends what the view returns. View modules are
  unit-tested without Qt.
- What the objects share (the last sign-in started, what keeps the accounts on screen) is
  `hub::Shared` in `app/src/bridge/hub.rs`: plain Rust, thread-local on Qt's thread, unit-tested.
- Lists are list models: a QObject whose base is `QAbstractListModel`, overriding `rowCount`,
  `data` and `roleNames`; rows change only through `beginInsertRows`/`endInsertRows` and the other
  begin/end pairs, never by resetting the whole model for a small change.
- Models are **windows** onto the store: they hold the rows near the viewport and ask the core for
  more; they never hold a whole folder.

## Threads
- The Qt main thread owns every QObject. The core runs on Tokio threads.
- Core **events** reach a QObject through the dispatcher (`app/src/dispatch.rs`) and its
  `qt_thread()` handle: `queue(|qobject| ...)` runs the closure on the Qt thread. Never touch a
  QObject from another thread.
- Order: each event is queued to every attached object in attach order; what an object queues
  while handling it runs after all of them. Decide a screen from the event every object sees
  (the `Accounts` list), not from a later one (`Status`), or it lags an event behind.
- Invokables never block: they send a command over a channel and return at once.

## Build
- `build.rs` uses `cxx_qt_build::CxxQtBuilder` with a QML module (URI, the Rust bridge files and the
  `.qml` files). Qt is found through `qmake` (`QMAKE` env var when several Qt versions exist).
- `cargo build` builds everything; no CMake.

## Rules
- Decisions about mail, accounts and the provider live in `crates/core`. Decisions about what the
  interface shows (which state, which words carrying data, which screen, which command a button
  sends, what is held while the core answers) live in the bridge's view modules, never in QML.
- Words the user may copy are written once, in Rust, and the view draws the same property (or
  its constant parts) that the copy invokable copies.
- Every QML stand-in in `app/qml/tests/mock/` has exactly the real object's members;
  `tests/qml.rs` fails otherwise.
- Rust strings cross as `QString`, ids as plain integers or strings, never pointers.
- A bridge change names what of it has to be seen in the running app; that happens in the one build ("Write first, build once"
  in `CLAUDE.md`).
