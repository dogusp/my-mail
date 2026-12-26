pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A message's categories under its subject (DESIGN §3.13): a chip for each, 26 tall, with its dot,
// its name and a button that takes it off.
Flow {
    id: chips

    // `name` and `colour` of each, in the core's order.
    required property var categories
    // They are Gmail's labels (DESIGN §3.36).
    property bool labels: false

    signal removeRequested(string name)
    signal addRequested()

    // The last one was taken off: the chip before it has the keyboard then.
    KeyboardKeeper { place: chips }

    spacing: Theme.space8

    Repeater {
        // By their number: the list is a new one with each change, and the button with the keyboard would go with its chip.
        model: chips.categories.length

        Rectangle {
            id: chip

            required property int index
            readonly property var category: chips.categories[index] ?? ({ name: "", colour: "" })

            // The circle is as far from the end as from the top.
            readonly property real inset: Math.round((height - Theme.controlXs) / 2) - remove.reach

            objectName: "categoryChip"
            width: Math.min(chips.width, name.x + name.implicitWidth + Theme.space6 - remove.reach + remove.width + inset)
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
                colour: chip.category.colour
            }

            AnyScriptLabel {
                id: name

                objectName: "chipName"
                x: dot.x + dot.width + Theme.space6
                width: remove.x + remove.reach - Theme.space6 - x
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Sm
                weight: Theme.weightMedium
                text: chip.category.name
                elide: Text.ElideRight
                horizontalAlignment: Text.AlignLeft
                Accessible.ignored: true
            }

            RemoveButton {
                id: remove

                objectName: "chipRemove"
                anchors.right: parent.right
                anchors.rightMargin: chip.inset
                anchors.verticalCenter: parent.verticalCenter
                text: (chips.labels ? "Remove the label " : "Remove ") + chip.category.name
                onClicked: chips.removeRequested(chip.category.name)
            }

            Accessible.role: Accessible.ListItem
            Accessible.name: category.name
        }
    }

    // One more, from the picker.
    Button {
        objectName: "chipAdd"
        visible: chips.labels
        size: Button.Small
        iconName: "plus"
        text: "Label"
        height: Theme.controlSm
        onClicked: chips.addRequested()
    }

    Accessible.role: Accessible.List
    Accessible.name: labels ? "Labels" : "Categories"
}
