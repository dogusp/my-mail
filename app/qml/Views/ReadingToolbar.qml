pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The reading pane's toolbar (DESIGN §3.1): Reply, Reply all, Forward, then what is done with the
// message, and More. A button works when the core offers its command (ARCHITECTURE §9.3) and there
// is a message; the ones of later milestones are there and disabled. Flag and read show, in
// their icon and their name, what pressing them does. Narrow, the first three lose their words. In the
// list's place it begins with the way back.
Toolbar {
    id: bar

    required property var commands
    required property var reading

    readonly property bool hasMessage: reading.state === "message" || reading.state === "conversation"
    readonly property bool wide: width - (back.visible ? back.width + place.implicitWidth : 0)
                                   >= Theme.scaled(Theme.toolbarLabelsMinWidth)
    // What the arrow back says, and the name of what one goes back to; empty where the list stands beside it.
    property string backText
    property string placeName

    // Nothing can be done with a message that is not on this computer yet.
    readonly property bool canAct: hasMessage && !reading.onlyOnServer

    // A message that is a file is in no account: it can be answered, forwarded and copied into a folder (DESIGN §3.43).
    readonly property bool isFile: reading.fileName.length > 0

    function offers(command: string): bool {
        return canAct && commands.available.includes(command)
    }

    // A place for what the window opens under these buttons; empty where the window has its own.
    property alias menuSlot: menuSlot.sourceComponent
    signal backRequested()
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

    IconButton {
        id: back

        objectName: "backToList"
        visible: bar.backText.length > 0
        iconName: "chevron-left"
        text: bar.backText
        shortcut: "Esc"
        onClicked: bar.backRequested()
    }
    ToolbarPlace {
        id: place

        text: bar.backText.length > 0 ? bar.placeName : ""
        // Beside the arrow, the ten other buttons and their line, inside the margins.
        room: bar.width - 11 * (Theme.control + Theme.space2) - Theme.borderWidth - 2 * Theme.space8 - 2 * Theme.space12
              - Theme.space2
    }

    Written { objectName: "reply"; command: "reply"; iconName: "reply"; text: "Reply" }
    Written { objectName: "replyAll"; visible: bar.wide && !bar.isFile; command: "reply-all"; iconName: "reply-all"; text: "Reply all" }
    Written { objectName: "forward"; command: "forward"; iconName: "forward"; text: "Forward" }
    Drawn { objectName: "replyIcon"; visible: !bar.wide; command: "reply"; iconName: "reply"; text: "Reply" }
    Drawn { objectName: "replyAllIcon"; visible: !bar.wide && !bar.isFile; command: "reply-all"; iconName: "reply-all"; text: "Reply all" }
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

    ToolbarButton {
        objectName: "copyToFolder"
        readonly property string command: "move"

        visible: bar.isFile
        enabled: bar.offers(command)
        iconName: "move"
        text: "Copy to a folder…"
        shortcut: bar.commands.keysOf(command)
        onClicked: bar.commands.run(command)
    }

    Drawn { objectName: "archive"; visible: !bar.isFile; command: "archive"; iconName: "archive"; text: "Archive" }
    Drawn { objectName: "delete"; visible: !bar.isFile; command: "delete"; iconName: "delete"; text: "Delete" }
    Drawn { objectName: "move"; visible: !bar.isFile; command: "move"; iconName: "move"; text: "Move to folder" }
    Drawn { objectName: "snooze"; visible: !bar.isFile; command: "snooze"; iconName: "snooze"; text: "Snooze" }
    Drawn {
        objectName: "flag"
        visible: !bar.isFile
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
        visible: !bar.isFile
        command: bar.reading.unread ? "mark-read" : "mark-unread"
        iconName: bar.reading.unread ? "mail-open" : "mail"
        text: bar.reading.unread ? "Mark as read" : "Mark as unread"
    }

    trailing: IconButton {
        id: more

        objectName: "moreActions"
        visible: !bar.isFile
        iconName: "more"
        text: "More actions"
        enabled: bar.canAct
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
