//! The `cxx-qt` bridge: Qt objects that expose the core to QML, and nothing else.
//!
//! Each object lives in its own file and is registered in the `MyMail` QML module by
//! `build.rs`. The code `cxx-qt` generates for them needs `unsafe` (the C++ boundary); it is
//! allowed here and nowhere else in the application.

// The generated code also declares `pub` items that the binary cannot export, and boxes the
// Rust side of each object for C++ (`unnecessary_box_returns`), which it must.
#![allow(unsafe_code, unreachable_pub, clippy::unnecessary_box_returns)]
// An invokable is a method of its object for QML even when it needs nothing of the object.
#![allow(clippy::unused_self)]

pub(crate) mod accounts;
mod accounts_view;
pub(crate) mod desktop;
pub(crate) mod engine_policy;
mod hub;
pub(crate) mod session;
mod session_view;
pub(crate) mod settings;
pub(crate) mod sign_in;
mod sign_in_view;
mod toast_view;
pub(crate) mod toasts;
