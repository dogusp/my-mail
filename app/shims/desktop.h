// What the bridge needs from the desktop through Qt: the clipboard, the window's id for the portals,
// the main window coming to the front and how the system writes dates. Qt offers no other way to reach them from Rust (docs/ARCHITECTURE.md §2).
#pragma once

#include <cstdint>

#include <QtCore/QString>

#include "rust/cxx.h"

namespace mymail {

// Puts `text` on the clipboard, whole. Nothing clears it later.
void copyToClipboard(const QString& text);

// The X11 id of the application's active window (else its first visible one), for the portals'
// `parent_window` ("x11:<id>"); 0 on any other window system or without a window. On Wayland the
// handle would come from xdg-foreign, which Qt does not expose (ARCHITECTURE §9.2).
std::uint64_t x11WindowId();

// Calls `changed` on the GUI thread whenever the main window (the one named "mainWindow") becomes or
// stops being the active one; also with what was so before, when another window did.
void followActiveWindow(rust::Fn<void(bool)> changed);

// Takes the main window out of the taskbar and above the others, and asks for the keyboard focus for it:
// on Wayland with the desktop's permission `token` (an XDG activation token; empty for none), elsewhere
// when `activate` is set. Returns the window's X11 id, 0 on any other window system or without the window.
std::uint64_t raiseMainWindow(const QString& token, bool activate);

// Keeps the desktop's permission `token` (an XDG activation token) for the next window that is shown.
void allowNewWindow(const QString& token);

// How the system writes dates and times (LC_TIME), as Qt's format strings: "dd/MM/yyyy", "h:mm AP".
QString systemDateFormat();
QString systemTimeFormat();

// Qt's version, as it runs.
QString qtVersion();

// The first day of the week there: 1 is Monday, 7 Sunday.
int systemFirstDayOfWeek();

} // namespace mymail
