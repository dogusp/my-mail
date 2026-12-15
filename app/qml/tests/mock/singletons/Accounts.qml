pragma Singleton

import QtQml
import MyMail
import ".." as Core

// The stand-in `Accounts` (../Accounts.qml) as the `MyMail` singleton Main.qml uses in the QML
// tests; its removal toasts go to the stand-in `Toasts` singleton.
Core.Accounts {
    toasts: Toasts
}
