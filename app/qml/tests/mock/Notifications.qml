import QtQml

// A stand-in for the core's `Notifications` (ARCHITECTURE §9.10): Settings → Notifications.
QtObject {
    id: notifications

    property bool showNotifications: true
    property string level: "full"
    property bool showNextMeeting: true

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
    function setLevel(level: string) {
        record("setLevel " + level)
        notifications.level = level
    }
}
