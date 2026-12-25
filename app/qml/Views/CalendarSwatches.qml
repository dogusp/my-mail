pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The colours of a calendar as one line of its menu (DESIGN §3.27): "Colour: teal" over eight dots, the one in use with a ring. Up and
// Down come to it as to any line, Left and Right choose there; the calendar changes at once and the menu stays open for another try.
T.MenuItem {
    id: control

    required property var swatches
    required property string current

    signal colourChosen(string colour)

    readonly property int currentIndex: swatches.findIndex(one => one.colour === current)

    function choose(index: int) {
        if (index >= 0 && index < swatches.length && index !== currentIndex) {
            colourChosen(swatches[index].colour)
            Accessible.announce(swatches[index].name)
        }
    }

    objectName: "calendarSwatches"
    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    leftPadding: Theme.space10
    rightPadding: Theme.space10
    topPadding: Theme.space6
    bottomPadding: Theme.space8
    text: "Colour: " + (swatches[currentIndex]?.name ?? "").toLowerCase()

    contentItem: Column {
        spacing: Theme.space4

        Label {
            objectName: "swatchesName"
            textStyle: Label.Sm
            weight: Theme.weightMedium
            tone: Label.Muted
            text: control.text
            Accessible.ignored: true
        }
        Row {
            x: -Theme.space6
            Repeater {
                model: control.swatches

                Item {
                    id: cell

                    required property int index
                    required property var modelData
                    readonly property bool chosen: index === control.currentIndex

                    objectName: "swatch-" + modelData.colour
                    implicitWidth: Theme.controlSm
                    implicitHeight: Theme.controlSm

                    Rectangle {
                        objectName: "swatchRing"
                        anchors.fill: parent
                        radius: Theme.radiusControl
                        color: hover.hovered ? Theme.hover : Theme.none
                        border.width: cell.chosen ? Theme.focusRingWidth : 0
                        border.color: control.visualFocus ? Theme.focusRing : Theme.text
                    }
                    CategoryDot {
                        anchors.centerIn: parent
                        size: Theme.swatch
                        colour: cell.modelData.colour
                        sample: true
                    }
                    HoverHandler {
                        id: hover
                    }

                    Accessible.role: Accessible.RadioButton
                    Accessible.name: modelData.name
                    Accessible.checkable: true
                    Accessible.checked: chosen
                    Accessible.onPressAction: control.choose(index)
                }
            }
        }
    }

    background: Rectangle {
        radius: Theme.radiusControl
        color: control.visualFocus ? Theme.hover : Theme.none
        // A contrast theme has no overlay to see (§3.45), so the line has a frame, as every menu's has.
        border.width: Theme.contrast && control.visualFocus ? Theme.borderWidth : 0
        border.color: Theme.accent
    }

    // Over the whole line, so that no press on it closes the menu.
    MouseArea {
        id: press

        parent: control
        anchors.fill: parent
        onClicked: (mouse) => {
            const row = control.contentItem.children[1] as Item
            const at = mapToItem(row, mouse.x, mouse.y)
            const cell = row.childAt(at.x, at.y)
            if (cell)
                control.choose(control.swatches.findIndex(one => cell.objectName === "swatch-" + one.colour))
        }
    }

    Keys.onPressed: (event) => {
        if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
            return
        if (event.key === Qt.Key_Left)
            choose(currentIndex - 1)
        else if (event.key === Qt.Key_Right)
            choose(currentIndex + 1)
        else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_Space)
            (menu as Menu)?.close()
        else
            return
        event.accepted = true
    }

    Accessible.role: Accessible.MenuItem
    Accessible.name: text
    Accessible.description: "Left and Right change it"
}
