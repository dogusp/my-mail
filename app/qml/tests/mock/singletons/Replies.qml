pragma Singleton

import QtQml
import ".." as Core

// The stand-in `Replies` (../Replies.qml) with its parts, as the `MyMail` singleton Main.qml uses in the QML
// tests.
Core.Replies {
    day: Core.RepliesDay {}
    times: Core.RepliesTimes {}
    zones: Core.RepliesZones {}
}
