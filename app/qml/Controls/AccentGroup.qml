pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Shapes
import MyMail

// The accents (DESIGN §2.3, §3.9): 18 px dots in 32 px cells, the current one with a 2 px `accent` ring
// 2 px away from it. The colours are the core's; an empty one is the desktop's own, drawn as a wheel of
// four. The name of the current one is written beside the group, so the colour is never the only
// sign. See ChoiceGroup for the keys.
ChoiceGroup {
    id: accents

    // In the order of `labels`; empty for the desktop's.
    required property list<string> colours

    spacing: 0

    choice: Item {
        id: cell

        required property int index
        required property string modelData
        readonly property bool current: index === accents.currentIndex
        readonly property string colour: accents.colours[index] ?? ""

        implicitWidth: Theme.space32
        implicitHeight: Theme.control

        Rectangle {
            visible: hover.hovered && !cell.current
            anchors.fill: parent
            radius: Theme.radiusControl
            color: Theme.hover
        }

        Rectangle {
            objectName: "accentRing"
            visible: cell.current
            anchors.centerIn: parent
            width: dot.width + 4 * Theme.focusRingWidth
            height: width
            radius: width / 2
            color: Theme.none
            border.width: Theme.focusRingWidth
            border.color: Theme.accent
        }

        Rectangle {
            id: dot

            objectName: "accentDot"
            anchors.centerIn: parent
            width: Theme.colourDot
            height: Theme.colourDot
            radius: width / 2
            color: cell.colour.length > 0 ? cell.colour : Theme.none
        }

        // The desktop's: four quarters.
        Repeater {
            model: cell.colour.length > 0 ? [] : [Theme.wheelFirst, Theme.wheelSecond, Theme.wheelThird, Theme.wheelFourth]

            Shape {
                id: quarter

                required property int index
                required property color modelData

                anchors.fill: dot
                preferredRendererType: Shape.CurveRenderer

                ShapePath {
                    strokeWidth: -1
                    fillColor: quarter.modelData
                    startX: dot.width / 2
                    startY: dot.height / 2

                    PathAngleArc {
                        moveToStart: false
                        centerX: dot.width / 2
                        centerY: dot.height / 2
                        radiusX: dot.width / 2
                        radiusY: dot.height / 2
                        startAngle: -90 + 90 * quarter.index
                        sweepAngle: 90
                    }
                }
            }
        }

        FocusRing {
            shown: cell.current && accents.visualFocus
            inside: true
        }

        HoverHandler {
            id: hover
        }
        TapHandler {
            onTapped: accents.clicked(cell.index)
        }

        Accessible.role: Accessible.RadioButton
        Accessible.name: modelData
        Accessible.checkable: true
        Accessible.checked: current
        Accessible.focusable: true
        Accessible.focused: current && accents.activeFocus
        Accessible.onPressAction: accents.choose(index)
    }

    Accessible.role: Accessible.Grouping
}
