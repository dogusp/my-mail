import QtQuick
import MyMail

// Settings → Notifications (DESIGN §3.17): whether there are notifications and how much of a new message
// they tell, and whether the next meeting has its card. Everything applies at once; the core keeps it
// (`notifications`, ARCHITECTURE §9.10).
SettingsPage {
    id: page

    required property var notifications

    readonly property list<string> levels: ["full", "sender", "hidden"]

    // Whether it is refused is asked when the page comes, and again when the user comes back from the system's settings. On the Mac alone.
    readonly property bool asks: Session.system === "macos" && visible && Window.active

    title: "Notifications"
    onAsksChanged: {
        if (asks)
            page.notifications.askRefused()
    }
    Component.onCompleted: {
        if (asks)
            page.notifications.askRefused()
    }

    SettingsNotice {
        objectName: "notificationsRefused"
        visible: Session.system === "macos" && page.notifications.isRefused && page.notifications.showNotifications
        width: parent.width
        title: "macOS doesn't let my-mail show notifications"
        textName: "notificationsRefusedText"
        text: "Until they are allowed you see new mail only here, in my-mail."
        buttons: Button {
            objectName: "openSystemSettings"
            size: Button.Small
            text: "Open System Settings"
            onClicked: page.notifications.openSystemSettings()
        }
    }

    SettingsHeading {
        gap: Theme.space10
        text: "New mail"
    }

    SettingRow {
        width: parent.width
        settingId: "notifications"
        name: "Show notifications"
        note: "For new mail, and for a message that couldn't be sent."
        last: !iconNumber.visible

        Switch {
            objectName: "showNotifications"
            text: "Show notifications"
            note: "For new mail, and for a message that couldn't be sent."
            on: page.notifications.showNotifications
            onToggleRequested: (on) => page.notifications.setShowNotifications(on)
        }
    }

    SettingRow {
        id: iconNumber

        readonly property string words: Session.system === "macos" ? "Number on the Dock icon" : "Number on the taskbar icon"
        readonly property string said: "Unread mail in the inboxes, " + page.notifications.unread + " now."

        objectName: "iconNumberRow"
        width: parent.width
        // No Linux desktop has one that every other has too.
        visible: Session.system !== "linux"
        settingId: "icon-number"
        name: words
        note: said
        last: true

        Switch {
            objectName: "showIconNumber"
            text: iconNumber.words
            note: iconNumber.said
            on: page.notifications.showIconNumber
            onToggleRequested: (on) => page.notifications.setShowIconNumber(on)
        }
    }

    SettingsHeading {
        objectName: "notificationsHeading"
        text: "What notifications show"
    }

    RadioList {
        objectName: "notificationLevel"
        width: parent.width
        enabled: page.notifications.showNotifications
        labels: ["Sender, subject and first line", "Sender only", "Only that there is new mail"]
        notes: ["The most useful on your own desk", "For a shared screen",
                "Nothing about the message or the account"]
        currentIndex: page.levels.indexOf(page.notifications.level)
        onChosen: (index) => page.notifications.setLevel(page.levels[index])
        Accessible.name: "What notifications show"
    }

    SettingsHeading {
        text: "Calendar"
    }

    SettingRow {
        width: parent.width
        settingId: "reminders"
        name: "Show reminders"
        note: "At the time each event asks for."

        Switch {
            objectName: "showReminders"
            text: "Show reminders"
            note: "At the time each event asks for."
            on: page.notifications.showReminders
            onToggleRequested: (on) => page.notifications.setShowReminders(on)
        }
    }

    SettingRow {
        width: parent.width
        settingId: "next-meeting"
        name: "Show the next meeting"
        note: "A small card under the folders. The calendar keeps every meeting either way."
        last: true

        Switch {
            objectName: "showNextMeeting"
            text: "Show the next meeting"
            note: "A small card under the folders. The calendar keeps every meeting either way."
            on: page.notifications.showNextMeeting
            onToggleRequested: (on) => page.notifications.setShowNextMeeting(on)
        }
    }
}
