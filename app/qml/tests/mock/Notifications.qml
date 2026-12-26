import QtQml

// A stand-in for the core's `Notifications` (ARCHITECTURE §9.10): Settings → Notifications.
QtObject {
    id: notifications

    property bool showNotifications: true
    property string level: "full"
    property bool showNextMeeting: true
    property bool showReminders: true
    property bool showIconNumber: true
    property int unread: 0
    property bool isRefused: false

    property var calls: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function setShowNotifications(show: bool) {
        record("setShowNotifications " + show)
        showNotifications = show
    }
    function setShowNextMeeting(show: bool) {
        record("setShowNextMeeting " + show)
        showNextMeeting = show
    }
    function setShowReminders(show: bool) {
        record("setShowReminders " + show)
        showReminders = show
    }
    function setShowIconNumber(show: bool) {
        record("setShowIconNumber " + show)
        showIconNumber = show
    }
    function askRefused() {
        record("askRefused")
    }
    function openSystemSettings() {
        record("openSystemSettings")
    }
    function setLevel(level: string) {
        record("setLevel " + level)
        notifications.level = level
    }
}
