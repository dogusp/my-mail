pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The reading pane without a message (DESIGN §3.1, "States"): an invitation to choose one with the
// folder's counts, or how many are selected with what can be done with them together. Those
// buttons work when the core offers their commands (M4).
Item {
    id: nothing

    required property var reading
    required property var commands
    // Teaches the keys in the first days (DESIGN §3.24); null where nothing does.
    property var notices: null

    signal shortcutsRequested()

    readonly property bool several: reading.state === "several"

    // "Flag" becomes "Clear flag", and all the buttons are made anew.
    KeyboardKeeper { place: rows }

    component Action: Button {
        required property string command

        implicitHeight: Theme.selectionActionHeight
        size: Button.Small
        leftPadding: Theme.space16
        rightPadding: Theme.space16
        enabled: nothing.commands.available.includes(command)
        shortcut: nothing.commands.keysOf(command)
        onClicked: nothing.commands.run(command)
    }

    Column {
        width: Math.max(0, parent.width - 2 * Theme.space40)
        x: Theme.space40
        // Centred in what is left above the lift, as the list's empty states are.
        y: Math.max(0, Math.round((parent.height - Theme.emptyStateLift - height) / 2))
        spacing: Theme.space8

        Label {
            objectName: "nothingTitle"
            visible: !nothing.several
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            textStyle: Label.Lg
            weight: Theme.weightMedium
            text: "Select a message to read it"
        }

        Label {
            objectName: "nothingCounts"
            visible: !nothing.several && text.length > 0
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            textStyle: Label.Md
            tone: Label.Muted
            text: nothing.reading.folderText
        }

        Item {
            visible: !nothing.several && firstDays.active
            width: parent.width
            implicitHeight: firstDays.height + Theme.space16

            Loader {
                id: firstDays

                objectName: "firstDays"
                active: nothing.notices?.teachKeys ?? false
                anchors.horizontalCenter: parent.horizontalCenter
                y: Theme.space16
                width: Math.min(implicitWidth, parent.width)
                sourceComponent: ReadingFirstDays {
                    notices: nothing.notices
                    onShortcutsRequested: nothing.shortcutsRequested()
                }
            }
        }

        Label {
            objectName: "severalTitle"
            visible: nothing.several
            width: parent.width
            bottomPadding: Theme.space8
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            textStyle: Label.Xl
            text: nothing.reading.countText
        }

        Item {
            objectName: "severalActions"
            visible: nothing.several
            width: parent.width
            implicitHeight: rows.implicitHeight

            // Centred lines of buttons: a Flow only fills from one side.
            Column {
                id: rows

                readonly property real room: Math.min(parent.width, Theme.scaled(Theme.selectionActionsWidth))

                anchors.horizontalCenter: parent.horizontalCenter
                spacing: Theme.space8

                Repeater {
                    model: nothing.lines
                    delegate: Row {
                        id: line

                        required property var modelData

                        anchors.horizontalCenter: parent ? parent.horizontalCenter : undefined
                        spacing: Theme.space8

                        Repeater {
                            model: line.modelData
                            delegate: Action {
                                required property var modelData

                                objectName: modelData.command
                                command: modelData.command
                                iconName: modelData.icon
                                text: modelData.text
                            }
                        }
                    }
                }
            }
        }
    }

    readonly property var actions: [
        { command: "archive", icon: "archive", text: "Archive" },
        { command: "delete", icon: "delete", text: "Delete" },
        { command: "move", icon: "move", text: "Move to…" },
        { command: reading.unread ? "mark-read" : "mark-unread", icon: "mail",
          text: reading.unread ? "Mark as read" : "Mark as unread" },
        { command: "toggle-flag", icon: "flag", text: reading.flagged ? "Clear flag" : "Flag" },
        { command: "snooze", icon: "snooze", text: "Snooze" }
    ]

    FontMetrics {
        id: measure

        font.family: Theme.fontFamily
        font.pixelSize: Theme.buttonSmallFont
        font.weight: Theme.buttonSmallWeight
    }

    // The buttons, line by line, as many on each as fit.
    readonly property var lines: {
        const found = []
        let line = []
        let used = 0
        for (const action of actions) {
            const width = Math.ceil(measure.advanceWidth(action.text)) + Theme.icon + Theme.space8 + 2 * Theme.space16
            if (line.length > 0 && used + Theme.space8 + width > rows.room) {
                found.push(line)
                line = []
                used = 0
            }
            used += (line.length > 0 ? Theme.space8 : 0) + width
            line.push(action)
        }
        found.push(line)
        return found
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: several ? reading.countText : "Select a message to read it"
}
