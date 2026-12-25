pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The categories of an event (DESIGN §3.28): a dot and a name each, on a pill.
Flow {
    id: row

    // `[{ name, colour }]`
    required property var categories

    visible: categories.length > 0
    spacing: Theme.space6

    Repeater {
        model: row.categories

        Rectangle {
            id: pill

            required property var modelData

            objectName: "category-" + modelData.name
            implicitWidth: Math.min(row.width, Math.ceil(words.implicitWidth) + words.x + Theme.space10)
            implicitHeight: Theme.controlSm
            radius: height / 2
            color: Theme.selectionInactive
            border.width: Theme.contrast ? Theme.borderWidth : 0
            border.color: Theme.border

            CategoryDot {
                id: dot

                x: Theme.space10
                anchors.verticalCenter: parent.verticalCenter
                colour: pill.modelData.colour
            }
            AnyScriptLabel {
                id: words

                x: dot.x + dot.width + Theme.space6
                width: parent.width - x - Theme.space10
                anchors.verticalCenter: parent.verticalCenter
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Sm
                weight: Theme.weightMedium
                tone: Label.Soft
                text: pill.modelData.name
                elide: Text.ElideRight
                maximumLineCount: 1
            }
        }
    }
}
