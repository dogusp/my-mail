pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The sender row opened (DESIGN §3.1): From, To, Cc and Date in a box, each address whole and with
// its own Copy, which says "Copied" for a moment.
Rectangle {
    id: details

    required property var people

    // A press on a name asks for the small card (DESIGN §3.38).
    property bool opensPeople: false

    signal copyRequested(int person)
    signal personRequested(string address, string name, Item place, Item asker, bool byKeyboard)

    implicitHeight: rows.implicitHeight + 2 * Theme.space10
    radius: Theme.radiusCard
    color: Theme.none
    border.width: Theme.borderWidth
    border.color: Theme.border

    Column {
        id: rows

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.leftMargin: Theme.space12
        anchors.rightMargin: Theme.space12
        anchors.topMargin: Theme.space10
        spacing: Theme.space4

        Repeater {
            model: details.people
            delegate: Item {
                id: person

                required property int index
                required property string label
                required property string who
                required property string address
                readonly property real room: width - whoText.x - (copy.visible ? copy.width + Theme.space4 : 0)

                objectName: "detailsRow"
                width: rows.width
                implicitHeight: Math.max(whoText.implicitHeight, copy.visible ? copy.height : 0)

                Label {
                    width: Theme.scaled(Theme.detailsLabelWidth)
                    y: whoText.y
                    textStyle: Label.Md
                    tone: Label.Muted
                    text: person.label
                }

                AnyScriptLabel {
                    id: whoText

                    objectName: "detailsWho"
                    x: Theme.scaled(Theme.detailsLabelWidth) + Theme.space12
                    y: Math.round((person.height - height) / 2)
                    width: Math.min(implicitWidth, person.room)
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Md
                    tone: Label.Soft
                    text: person.who
                    wrapMode: Text.Wrap
                }

                PersonPress {
                    id: whoPress

                    objectName: "detailsPerson"
                    visible: details.opensPeople && person.address.length > 0
                    anchors.fill: whoText
                    who: person.who
                    onCardRequested: (byKeyboard) => {
                        const written = " <" + person.address + ">"
                        const name = person.who.endsWith(written) ? person.who.slice(0, -written.length) : ""
                        details.personRequested(person.address, name, whoText, whoPress, byKeyboard)
                    }
                }

                TextButton {
                    id: copy

                    objectName: "detailsCopy"
                    x: whoText.x + whoText.width + Theme.space4
                    anchors.verticalCenter: parent.verticalCenter
                    visible: person.address.length > 0
                    implicitHeight: Theme.scaled(Theme.space24)
                    font.pixelSize: Theme.textSm
                    text: copied.running ? "Copied" : "Copy"
                    Accessible.name: copied.running ? "Copied" : "Copy " + person.address
                    onClicked: {
                        details.copyRequested(person.index)
                        copied.restart()
                    }

                    Timer {
                        id: copied

                        interval: Theme.copiedFeedback
                    }
                }
            }
        }
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: "Details"
}
