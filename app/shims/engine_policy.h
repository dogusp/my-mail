// The QML engine's security policy and the window system's name: the few things Qt offers no
// other way to reach from Rust (docs/ARCHITECTURE.md §2).
#pragma once

#include <QtCore/QString>
#include <QtCore/QStringList>
#include <QtQml/QQmlApplicationEngine>

namespace mymail {

// Locks the engine down before anything is loaded:
// - every URL QML resolves is checked first: only the application's own `qrc:` resources,
//   `image:` providers (backed by Rust) and the QML, JavaScript and qmldir files of Qt's own
//   modules load; any other file, `data:`, `http:` or `https:` URL fails without being read;
// - every network request QML could still make (`XMLHttpRequest`) is refused before a
//   connection is opened;
// - QML modules are imported only from the application's resources (`qrc:/qt/qml`) and from
//   Qt's own QML directory, never from `QML_IMPORT_PATH`, `QML2_IMPORT_PATH` or the working
//   directory; QML plugins load only next to those modules.
void secureEngine(QQmlApplicationEngine& engine);

// The import paths `secureEngine` sets, in order.
QStringList allowedImportPaths();

// The name of the window system Qt uses: "wayland", "xcb", "offscreen"...
QString platformName();

} // namespace mymail
