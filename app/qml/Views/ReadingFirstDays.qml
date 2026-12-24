pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The five keys that make the most difference, in the empty reading pane of the first days (DESIGN §3.24).
// It goes for good after "Got it", or once most of them were used: the core (`notices`) counts.
Rectangle {
    id: card

    required property var notices

    signal shortcutsRequested()

    implicitWidth: Theme.scaled(Theme.firstDaysWidth)
    implicitHeight: column.implicitHeight
    radius: Theme.radiusCard
    color: Theme.window
    border.width: Theme.borderWidth
    border.color: Theme.border

    Column {
        id: column

        width: parent.width
        topPadding: Theme.space12
        bottomPadding: Theme.space10
        leftPadding: Theme.space16
        rightPadding: Theme.space16

        readonly property real room: width - leftPadding - rightPadding

        Label {
            width: column.room
            bottomPadding: Theme.space4
            textStyle: Label.Sm
            weight: Theme.weightMedium
            tone: Label.Muted
            text: "Faster with the keyboard"
            Accessible.role: Accessible.Heading
        }

        Repeater {
            model: card.notices.taughtKeys

            Item {
                id: line

                required property var modelData

                objectName: "taughtKey"
                width: column.room
                implicitHeight: Math.max(Theme.control, name.implicitHeight)

                Label {
                    id: name

                    anchors.left: parent.left
                    anchors.right: keys.left
                    anchors.rightMargin: Theme.space8
                    anchors.verticalCenter: parent.verticalCenter
                    textStyle: Label.Base
                    wrapMode: Text.Wrap
                    text: line.modelData.name
                    Accessible.ignored: true
                }

                Row {
                    id: keys

                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    spacing: Theme.space6

                    Repeater {
                        model: line.modelData.keys

                        Kbd {
                            required property string modelData

                            keys: modelData
                        }
                    }
                }

                Accessible.role: Accessible.ListItem
                Accessible.name: modelData.name + ": " + modelData.keys.join(", ")
            }
        }

        Item {
            width: column.room
            implicitHeight: got.implicitHeight + Theme.space6

            TextButton {
                objectName: "allShortcuts"
                x: -leftPadding
                y: Theme.space6
                text: "All shortcuts"
                onClicked: card.shortcutsRequested()
            }

            TextButton {
                id: got

                objectName: "gotIt"
                x: parent.width - width + rightPadding
                y: Theme.space6
                text: "Got it"
                Accessible.description: "Don't show these keys again"
                onClicked: card.notices.gotIt()
            }
        }
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: "Faster with the keyboard"
}
