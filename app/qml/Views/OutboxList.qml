pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The Outbox in place of the message list (DESIGN §3.8): the messages of all accounts that wait to go
// out, first those that need the user. One Tab stop: Up, Down, Home and End choose, Enter or a double
// click takes the message back to be edited, Delete deletes it. Without the reading pane a click or Enter
// opens it first.
FocusScope {
    id: root

    required property var outbox
    property bool windowActive: true
    // There is no reading pane beside the list.
    property bool inPlace: false

    signal rowClicked(point at)
    signal openRequested()

    Row {
        id: title

        x: Theme.space18
        height: Theme.scaled(Theme.actionBarHeight)
        spacing: Theme.space8

        Label {
            objectName: "outboxTitle"
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Title
            text: "Outbox"
            Accessible.role: Accessible.Heading
        }
        Label {
            objectName: "outboxCount"
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Md
            tone: Label.Muted
            text: root.outbox.countText
        }
    }

    T.Control {
        id: control

        objectName: "outboxRows"
        anchors.top: title.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        focus: true
        focusPolicy: Qt.StrongFocus

        contentItem: ListView {
            id: rows

            model: root.outbox
            currentIndex: root.outbox.currentRow
            keyNavigationEnabled: false
            boundsBehavior: Flickable.StopAtBounds
            highlightFollowsCurrentItem: false
            clip: true
            onCurrentIndexChanged: positionViewAtIndex(currentIndex, ListView.Contain)

            T.ScrollBar.vertical: ScrollBar {}

            delegate: OutboxRow {
                objectName: "outboxRow" + index
                width: ListView.view.width
                heading: ListView.previousSection !== ListView.section || index === 0 ? section : ""
                selected: index === root.outbox.currentRow
                windowActive: root.windowActive
                focusShown: selected && control.visualFocus
                onPressed: {
                    control.forceActiveFocus(Qt.MouseFocusReason)
                    control.focusReason = Qt.MouseFocusReason
                    root.outbox.selectRow(index)
                }
                onClicked: (at) => {
                    root.rowClicked(at)
                    root.outbox.openRow(index)
                }
                onEditRequested: root.outbox.act("edit")
            }

            section.property: "section"
        }

        Keys.onPressed: (event) => {
            const at = root.outbox.currentRow
            const last = rows.count - 1
            const steps = { [Qt.Key_Up]: Math.max(0, at - 1), [Qt.Key_Down]: Math.min(last, at + 1),
                            [Qt.Key_Home]: 0, [Qt.Key_End]: last }
            if (event.modifiers & ~Qt.KeypadModifier)
                return
            if (event.key in steps) {
                if (steps[event.key] !== at && last >= 0)
                    root.outbox.selectRow(steps[event.key])
            } else if (at >= 0 && (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)) {
                if (root.inPlace)
                    root.openRequested()
                else
                    root.outbox.act("edit")
            } else if (at >= 0 && event.key === Qt.Key_Delete) {
                root.outbox.act("delete")
            } else {
                return
            }
            event.accepted = true
        }

        Accessible.role: Accessible.List
        Accessible.name: "Outbox, " + root.outbox.countText
    }

    Connections {
        target: root.outbox

        function onAnnouncement(text: string) {
            control.Accessible.announce(text)
        }
    }
}
