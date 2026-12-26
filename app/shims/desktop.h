// What the bridge needs from the desktop through Qt: the clipboard, the window's id for the portals,
// the main window coming to the front and how the system writes dates. Qt offers no other way to reach them from Rust (docs/ARCHITECTURE.md §2).
#pragma once

#include <cstdint>

#include <QtCore/QObject>
#include <QtCore/QRectF>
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

// Whether a screen reader, or another program that reads what is on the screen, asks for it now.
bool screenReaderActive();

// Calls `changed` on the GUI thread whenever one begins to or none does any more. To be called once.
void followScreenReader(rust::Fn<void(bool)> changed);

// Takes the main window out of the taskbar and above the others, and asks for the keyboard focus for it:
// on Wayland with the desktop's permission `token` (an XDG activation token; empty for none), elsewhere
// when `activate` is set. Returns the window's X11 id, 0 on any other window system or without the window.
std::uint64_t raiseMainWindow(const QString& token, bool activate);

// Keeps the desktop's permission `token` (an XDG activation token) for the next window that is shown.
void allowNewWindow(const QString& token);

// How the system writes dates and times (LC_TIME), as Qt's format strings: "dd/MM/yyyy", "h:mm AP".
QString systemDateFormat();
QString systemTimeFormat();

// What the system writes between the thousands of a number (LC_NUMERIC): "," or "." or a space, or nothing.
QString systemGroupSeparator();

// Where a window can be on the screen that `window` opens on, beside the taskbar and the like, in its own pixels; empty where
// there is no screen.
QRectF windowRoom(QObject* window);

// Puts `number` on the application's icon where the system shows its windows; 0 takes it away.
void setIconNumber(int number);

// The name of the window that has the keyboard; "window" for one without, empty when none of ours has it.
QString frontWindow();

// Whether the main screen takes keys: no dialog is over it, and somebody is signed in.
bool mainScreenListens();

// What the keyboard writes in: 0 nothing, 1 plain text, 2 the text of a mail.
std::int32_t keyboardWritesIn();

// my-mail goes on when its last window is closed, and the main one comes back when the user turns to my-mail: what a Mac's
// programs do. Whoever ends it (⌘Q, logging out) then finds what is written kept (`settleForQuit` in Main.qml). To be called once.
void stayWithoutWindows();

// Shows the main window again when it was closed.
void showMainWindow();

// The system's handle of `window` (an HWND, an NSView*), which is made if there is none yet; 0 for what is no window.
std::uint64_t windowHandle(QObject* window);

// Makes `svg` the picture of every window, for a desktop that finds no icon of ours in its theme (we are
// not installed, or it asks the window: X11). False when it cannot be drawn.
bool setWindowIcon(rust::Slice<const std::uint8_t> svg);

// Icons are never looked for in the desktop's themes; false when Qt would still find one there. Call it once the application object is there.
bool useNoIconTheme();

// Qt's version, as it runs.
QString qtVersion();

// The first day of the week there: 1 is Monday, 7 Sunday.
int systemFirstDayOfWeek();

} // namespace mymail
