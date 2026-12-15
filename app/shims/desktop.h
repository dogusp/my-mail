// What the bridge needs from the desktop through Qt: the clipboard and the window's id for the
// portals. Qt offers no other way to reach them from Rust (docs/ARCHITECTURE.md §2).
#pragma once

#include <cstdint>

#include <QtCore/QString>

namespace mymail {

// Puts `text` on the clipboard, whole. Nothing clears it later.
void copyToClipboard(const QString& text);

// The X11 id of the application's active window (else its first visible one), for the portals'
// `parent_window` ("x11:<id>"); 0 on any other window system or without a window. On Wayland the
// handle would come from xdg-foreign, which Qt does not expose (ARCHITECTURE §9.2).
std::uint64_t x11WindowId();

} // namespace mymail
