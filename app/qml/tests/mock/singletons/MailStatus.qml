pragma Singleton

import QtQml
import ".." as Core

// The stand-in `MailStatus` (../MailStatus.qml, the status bar) as the `MyMail` singleton Main.qml uses in the QML
// tests.
Core.MailStatus {}
