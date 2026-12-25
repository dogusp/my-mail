pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A key in groups of four letters, as two people read them to each other (DESIGN §3.41): two lines of five, or four of four. A
// line never breaks; with large text the groups move closer together. A screen reader reads line by line.
Rectangle {
    id: box

    required property var groups
    required property var spoken

    implicitHeight: lines.implicitHeight + 2 * Theme.space14
    radius: Theme.radiusCard
    color: Theme.window
    border.width: Theme.borderWidth
    border.color: Theme.border

    Column {
        id: lines

        x: Theme.space8
        y: Theme.space14
        width: parent.width - 2 * x

        Repeater {
            model: box.groups

            Row {
                id: line

                required property int index
                required property var modelData

                objectName: "keyLine"
                width: lines.width

                Repeater {
                    model: line.modelData

                    Label {
                        required property string modelData

                        objectName: "keyGroup"
                        width: line.width / line.modelData.length
                        horizontalAlignment: Text.AlignHCenter
                        textStyle: Label.KeyGroups
                        text: modelData
                        Accessible.ignored: true
                    }
                }

                Accessible.role: Accessible.StaticText
                Accessible.name: box.spoken[index] ?? ""
            }
        }
    }
}
