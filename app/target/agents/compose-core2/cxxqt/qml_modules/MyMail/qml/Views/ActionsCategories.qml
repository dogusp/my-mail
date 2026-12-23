pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A message's categories under its subject (DESIGN §3.13): a chip for each, 26 tall, with its dot,
// its name and a button that takes it off.
Flow {
    id: chips

    // `name` and `colour` of each, in the core's order.
    required property var categories

    signal removeRequested(string name)

    spacing: Theme.space8

    Repeater {
        model: chips.categories

        Rectangle {
            id: chip

            required property var modelData

            objectName: "categoryChip"
            width: Math.min(chips.width, name.x + name.implicitWidth + Theme.space4 + remove.width + Theme.space4)
            height: Theme.controlSm
            radius: height / 2
            color: Theme.none
            border.width: Theme.borderWidth
            border.color: Theme.border

            CategoryDot {
                id: dot

                x: Theme.space10
                anchors.verticalCenter: parent.verticalCenter
                size: Theme.categoryDotSmall
                colour: chip.modelData.colour
            }

            AnyScriptLabel {
                id: name

                objectName: "chipName"
                x: dot.x + dot.width + Theme.space6
                width: remove.x - Theme.space4 - x
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Sm
                weight: Theme.weightMedium
                text: chip.modelData.name
                elide: Text.ElideRight
                horizontalAlignment: Text.AlignLeft
                Accessible.ignored: true
            }

            IconButton {
                id: remove

                objectName: "chipRemove"
                anchors.right: parent.right
                anchors.rightMargin: Theme.space4
                anchors.verticalCenter: parent.verticalCenter
                implicitWidth: Theme.controlXs
                implicitHeight: Theme.controlXs
                iconName: "window-close"
                iconSize: Theme.iconRemove
                text: "Remove " + chip.modelData.name
                onClicked: chips.removeRequested(chip.modelData.name)
            }

            Accessible.role: Accessible.ListItem
            Accessible.name: modelData.name
        }
    }

    Accessible.role: Accessible.List
    Accessible.name: "Categories"
}
