pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The 25 category colours to choose from (DESIGN §3.13): 18 px circles in 32 px cells, nine in a
// row; the chosen one has a 2 px `text` outline and its name is written above by whoever shows
// this. One Tab stop: the arrows choose, Home and End go to the ends. A radio group for screen
// readers.
T.Control {
    id: swatches

    // The colours in Outlook's order: `{ colour, name }`, from the core.
    required property var colours
    property string current
    readonly property int currentIndex: colours.findIndex(one => one.colour === current)
    property bool byKeyboard: false

    signal chosen(string colour)

    function choose(index: int) {
        if (index >= 0 && index < colours.length)
            chosen(colours[index].colour)
    }

    implicitWidth: implicitContentWidth
    implicitHeight: implicitContentHeight
    padding: 0
    focusPolicy: Qt.StrongFocus

    contentItem: Grid {
        columns: Theme.swatchColumns
        columnSpacing: Theme.space2
        rowSpacing: Theme.space4

        Repeater {
            model: swatches.colours

            Item {
                id: cell

                required property int index
                required property var modelData
                readonly property bool current: index === swatches.currentIndex

                objectName: "swatch-" + modelData.colour
                width: Theme.control
                height: Theme.control

                Rectangle {
                    objectName: "swatchOutline"
                    anchors.fill: parent
                    radius: Theme.radiusControl
                    color: press.pressed ? Theme.press : hover.hovered ? Theme.hover : Theme.none
                    border.width: cell.current ? Theme.focusRingWidth : 0
                    border.color: Theme.text
                }

                CategoryDot {
                    anchors.centerIn: parent
                    size: Theme.swatch
                    sample: true
                    colour: cell.modelData.colour
                }

                FocusRing {
                    shown: cell.current && swatches.visualFocus
                    targetRadius: Theme.radiusControl
                }

                HoverHandler {
                    id: hover
                }

                TapHandler {
                    id: press

                    onTapped: {
                        swatches.forceActiveFocus(Qt.MouseFocusReason)
                        swatches.focusReason = Qt.MouseFocusReason
                        swatches.byKeyboard = false
                        swatches.choose(cell.index)
                    }
                }

                Accessible.role: Accessible.RadioButton
                Accessible.name: modelData.name
                Accessible.checkable: true
                Accessible.checked: current
                Accessible.focusable: true
                Accessible.focused: current && swatches.activeFocus
                Accessible.onPressAction: swatches.choose(index)
            }
        }
    }

    Keys.onPressed: (event) => {
        if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
            return
        const at = currentIndex
        let next = at
        if (event.key === Qt.Key_Left)
            next = Math.max(0, at - 1)
        else if (event.key === Qt.Key_Right)
            next = Math.min(colours.length - 1, at + 1)
        else if (event.key === Qt.Key_Up)
            next = at - Theme.swatchColumns
        else if (event.key === Qt.Key_Down)
            next = at + Theme.swatchColumns
        else if (event.key === Qt.Key_Home)
            next = 0
        else if (event.key === Qt.Key_End)
            next = colours.length - 1
        else
            return
        event.accepted = true
        focusReason = Qt.TabFocusReason
        byKeyboard = true
        if (next !== at)
            choose(next)
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: "Colour"
}
