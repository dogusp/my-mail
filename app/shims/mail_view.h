// The engine that shows a message's HTML, Qt WebEngine, locked down (docs/ARCHITECTURE.md §7.2). Qt
// has no Rust API for it and lets QML reach only part of it. Every decision about a request is
// Rust's (app/src/bridge/mail_page.rs); this only carries the questions there and the answers back.
#pragma once

#include <cstdint>

#include <QtCore/QObject>

#include "rust/cxx.h"

namespace mymail {

// What the engine needs before the QGuiApplication exists: a shared OpenGL context, and the names
// of our two schemes. Starts nothing.
void prepareMailEngine();

// Whether the system lets the engine put its page process in a sandbox: a user namespace of its own,
// with the right to give up the file system in it. In Flatpak the engine asks Flatpak for one
// instead, which it always gets. Costs one short-lived child process, the first time.
bool mailEngineSandboxWorks();

// The one profile every message is shown with, made (and the engine started) on the first call: no
// storage, no cache, no cookies, no permissions, no downloads, no scripts, and every request put to
// Rust first. It lives as long as the application object.
QObject* mailEngineProfile();

// Ends the engine, if it was started: when the last view is gone and before the application object is.
void closeMailEngine();

// Turns everything off that a `WebEngineView` could do besides showing the page, before it has loaded
// one, and hands what it does not use itself (keys, the wheel) on to the items it is in. False when
// a setting is missing, and the view must not be used.
bool lockMailView(QObject* view);

// Looks whether the engine has drawn its page in `view` at the size it has now, and says so with the
// view's signal `looked(bool)`. After a change of size what it shows has nothing in it for a while,
// not even a colour; a page always has a solid ground.
void lookAtMailView(QObject* view);

// Scrolls the page in `view` by this many pixels, as a touchpad would: scripts are off, so it has
// no other way.
void scrollMailView(QObject* view, double x, double y);

// Answers a request that waits for a remote picture. One that is over is ignored.
void giveMailPicture(std::uint64_t request, rust::Str mediaType, rust::Slice<const std::uint8_t> bytes);
void refuseMailPicture(std::uint64_t request);

} // namespace mymail
