pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The reading pane's toolbar (DESIGN §3.1): Reply, Reply all, Forward, then what is done with the
// message, and More. A button works when the core offers its command (ARCHITECTURE §9.3) and there
// is a message; the ones of later milestones are there and disabled. Flag and read show, in
// their icon and their name, what pressing them does. Narrow, the first three lose their words.
Toolbar {
    id: bar

    required property var commands
    required property var reading

    readonly property bool hasMessage: reading.state === "message" || reading.state === "conversation"
    readonly property bool wide: width >= Theme.scaled(Theme.toolbarLabelsMinWidth)

    function offers(command: string): bool {
        return hasMessage && commands.available.includes(command)
    }

    // A place for what the window opens under these buttons; empty where the window has its own.
    property alias menuSlot: menuSlot.sourceComponent
    // The More menu, and the dates on a right-click of the flag, open under these buttons.
    signal moreRequested(Item button, bool byKeyboard)
    signal datesRequested(Item button, bool byKeyboard)

    // The button that runs `command`, as it is shown now; null when it has none.
    function buttonOf(command: string): Item {
        return buttons.find(button => button.visible && button["command"] === command) ?? null
    }

    name: "Message"

    component Written: ToolbarButton {
        required property string command

        visible: bar.wide
        enabled: bar.offers(command)
        shortcut: bar.commands.keysOf(command)
        onClicked: bar.commands.run(command)
    }

    component Drawn: IconButton {
        required property string command

        enabled: bar.offers(command)
        shortcut: bar.commands.keysOf(command)
        onClicked: bar.commands.run(command)
    }

    Written { objectName: "reply"; command: "reply"; iconName: "reply"; text: "Reply" }
    Written { objectName: "replyAll"; command: "reply-all"; iconName: "reply-all"; text: "Reply all" }
    Written { objectName: "forward"; command: "forward"; iconName: "forward"; text: "Forward" }
    Drawn { objectName: "replyIcon"; visible: !bar.wide; command: "reply"; iconName: "reply"; text: "Reply" }
    Drawn { objectName: "replyAllIcon"; visible: !bar.wide; command: "reply-all"; iconName: "reply-all"; text: "Reply all" }
    Drawn { objectName: "forwardIcon"; visible: !bar.wide; command: "forward"; iconName: "forward"; text: "Forward" }

    Item {
        objectName: "toolbarSeparator"
        implicitWidth: Theme.borderWidth + 2 * Theme.space8
        implicitHeight: Theme.control

        Rectangle {
            anchors.centerIn: parent
            width: Theme.borderWidth
            height: Theme.space18
            color: Theme.border
        }
    }

    Drawn { objectName: "archive"; command: "archive"; iconName: "archive"; text: "Archive" }
    Drawn { objectName: "delete"; command: "delete"; iconName: "delete"; text: "Delete" }
    Drawn { objectName: "move"; command: "move"; iconName: "move"; text: "Move to folder" }
    Drawn { objectName: "snooze"; command: "snooze"; iconName: "snooze"; text: "Snooze" }
    Drawn {
        objectName: "flag"
        command: "toggle-flag"
        iconName: "flag"
        idleColor: bar.reading.flagged ? Theme.warning : Theme.muted
        activeColor: bar.reading.flagged ? Theme.warning : Theme.text
        text: bar.reading.flagged ? "Clear flag" : "Flag"

        TapHandler {
            acceptedButtons: Qt.RightButton
            onTapped: bar.datesRequested(parent as Item, false)
        }
    }
    Drawn {
        objectName: "markRead"
        command: bar.reading.unread ? "mark-read" : "mark-unread"
        iconName: bar.reading.unread ? "mail-open" : "mail"
        text: bar.reading.unread ? "Mark as read" : "Mark as unread"
    }

    trailing: IconButton {
        id: more

        objectName: "moreActions"
        iconName: "more"
        text: "More actions"
        enabled: bar.hasMessage
        onClicked: bar.moreRequested(more, visualFocus)
        Accessible.role: Accessible.ButtonMenu
    }

    Loader {
        id: menuSlot

        objectName: "menuSlot"
        parent: bar
    }

    Rectangle {
        objectName: "toolbarLine"
        parent: bar
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        height: Theme.borderWidth
        color: Theme.border
    }
}
