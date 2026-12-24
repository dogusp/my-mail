pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The quick actions of the message row under the pointer (DESIGN §3.12): three 28 px buttons over
// its time and marks. They act on this row alone, whatever is selected, and are for the pointer
// only: the keys and the row's menu do the same, so they are no Tab stops and screen readers hear
// the row's menu instead.
Row {
    id: bar

    // `command`, `text`, `keys`, `icon` and `on` (the flag is set) of each, from the core.
    required property var actions
    // The row is a chosen one, filled with `accentFill`.
    property bool onAccent: false

    signal chosen(string command)

    spacing: Theme.space2

    Repeater {
        model: bar.actions

        IconButton {
            required property var modelData

            objectName: "quick-" + modelData.command
            implicitWidth: Theme.rowAction
            implicitHeight: Theme.rowAction
            focusPolicy: Qt.NoFocus
            iconName: modelData.icon
            text: modelData.text
            shortcut: modelData.keys
            idleColor: bar.onAccent ? Theme.accentOn : modelData.on ? Theme.warning : Theme.muted
            activeColor: bar.onAccent ? Theme.accentOn : modelData.on ? Theme.warning : Theme.text
            onClicked: bar.chosen(modelData.command)
        }
    }

    Accessible.ignored: true
}
