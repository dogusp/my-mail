pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The month in the calendar's left pane (DESIGN §3.27): the days on screen are one band, today is in the accent with a line under it.
// A click shows that day in the view that is open. What the days are is the core's (`month`).
//
// The days are one Tab stop: the arrows go a day or a week, Home and End to the ends of the week, Page Up and Page Down a month; Enter
// or Space shows the day.
FocusScope {
    id: small

    required property var month

    // It was chosen: the pane closes where it lies over the grid.
    signal chosen(bool byKeyboard)

    // The lines of it that the keyboard is on, for a pane that is too low for all of them.
    readonly property real focusTop: grid.activeFocus ? grid.y + (1 + Math.floor(month.cursor / 7)) * Theme.smallMonthRow : 0
    readonly property real focusBottom: grid.activeFocus ? focusTop + Theme.smallMonthRow : grid.y

    function focusDays(reason: int) {
        grid.forceActiveFocus(reason)
    }

    readonly property bool numbered: month.weeks.length > 0
    readonly property int columns: numbered ? 8 : 7
    readonly property real cellWidth: Math.floor(width / columns)

    implicitWidth: 8 * Theme.smallMonthColumn
    implicitHeight: column.implicitHeight

    Column {
        id: column

        width: parent.width

        Item {
            width: parent.width
            implicitHeight: Math.max(title.implicitHeight, previous.height)

            Label {
                id: title

                objectName: "smallMonthTitle"
                anchors.left: parent.left
                anchors.leftMargin: Theme.space8
                anchors.right: previous.left
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Md
                weight: Theme.weightSemiBold
                text: small.month.title
                elide: Text.ElideRight
                Accessible.role: Accessible.Heading
            }

            component Step: IconButton {
                implicitWidth: Theme.smallMonthColumn
                implicitHeight: Theme.smallMonthColumn
                iconSize: Theme.iconSm
                anchors.verticalCenter: parent.verticalCenter
            }
            Step {
                id: previous

                objectName: "smallMonthPrevious"
                anchors.right: next.left
                iconName: "chevron-left"
                text: "Previous month"
                onClicked: small.month.goMonth(-1)
            }
            Step {
                id: next

                objectName: "smallMonthNext"
                anchors.right: parent.right
                iconName: "chevron-right"
                text: "Next month"
                onClicked: small.month.goMonth(1)
            }
        }

        T.Control {
            id: grid

            objectName: "smallMonthDays"
            width: parent.width
            implicitHeight: implicitContentHeight
            padding: 0
            focus: true
            focusPolicy: Qt.StrongFocus

            component Word: Text {
                horizontalAlignment: Text.AlignHCenter
                verticalAlignment: Text.AlignVCenter
                width: small.cellWidth
                height: Theme.smallMonthRow
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textXs
                color: Theme.muted
                // Each day says its weekday and its week itself.
                Accessible.ignored: true
            }

            contentItem: Item {
                implicitHeight: (1 + Math.ceil(small.month.cells.length / 7)) * Theme.smallMonthRow

                Repeater {
                    model: small.month.weekdays

                    Word {
                        required property int index
                        required property string modelData

                        x: (index + small.columns - 7) * small.cellWidth
                        font.weight: Theme.weightMedium
                        text: modelData
                    }
                }
                Repeater {
                    model: small.month.weeks

                    Word {
                        required property int index
                        required property string modelData

                        objectName: "smallMonthWeek" + index
                        y: (index + 1) * Theme.smallMonthRow
                        text: modelData
                    }
                }
                Repeater {
                    model: small.month.cells

                    Item {
                        id: day

                        required property int index
                        required property var modelData
                        readonly property bool atCursor: index === small.month.cursor
                        // The band has round ends in each week.
                        readonly property bool first: modelData.shown && (index % 7 === 0 || !small.month.cells[index - 1].shown)
                        readonly property bool last: modelData.shown && (index % 7 === 6 || !(small.month.cells[index + 1]?.shown ?? false))

                        objectName: "smallMonthDay" + index
                        x: (index % 7 + small.columns - 7) * small.cellWidth
                        y: (1 + Math.floor(index / 7)) * Theme.smallMonthRow
                        width: small.cellWidth
                        height: Theme.smallMonthRow

                        Rectangle {
                            objectName: "smallMonthBand"
                            anchors.fill: parent
                            visible: day.modelData.shown
                            topLeftRadius: day.first ? Theme.radiusControl : 0
                            bottomLeftRadius: topLeftRadius
                            topRightRadius: day.last ? Theme.radiusControl : 0
                            bottomRightRadius: topRightRadius
                            color: Theme.contrast ? Theme.accentFill : Theme.selection
                        }
                        Rectangle {
                            anchors.fill: parent
                            radius: Theme.radiusControl
                            color: press.pressed ? Theme.press : hover.hovered ? Theme.hover : Theme.none
                        }
                        Text {
                            objectName: "smallMonthNumber"
                            anchors.centerIn: parent
                            text: day.modelData.number
                            textFormat: Text.PlainText
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.textSm
                            font.weight: day.modelData.today ? Theme.weightSemiBold : Theme.weightRegular
                            // On the band the accent and the grey would be too faint for words this small.
                            color: Theme.contrast && day.modelData.shown ? Theme.accentOn
                                 : day.modelData.today ? (day.modelData.shown ? Theme.text : Theme.accent)
                                 : day.modelData.outside ? (day.modelData.shown ? Theme.textSoft : Theme.muted) : Theme.text
                        }
                        Rectangle {
                            objectName: "smallMonthToday"
                            visible: day.modelData.today
                            anchors.bottom: parent.bottom
                            width: parent.width
                            height: Theme.nowLineHeight
                            color: Theme.contrast && day.modelData.shown ? Theme.accentOn : Theme.accent
                        }
                        FocusRing {
                            shown: day.atCursor && grid.visualFocus
                            inside: true
                            onAccent: Theme.contrast && day.modelData.shown
                        }
                        HoverHandler {
                            id: hover
                        }
                        TapHandler {
                            id: press

                            onTapped: {
                                grid.forceActiveFocus(Qt.MouseFocusReason)
                                grid.focusReason = Qt.MouseFocusReason
                                small.choose(day.index, false)
                            }
                        }

                        Accessible.role: Accessible.Cell
                        Accessible.name: modelData.spoken
                        Accessible.selectable: true
                        Accessible.selected: modelData.shown
                        Accessible.focusable: true
                        Accessible.focused: atCursor && grid.activeFocus
                        Accessible.onPressAction: small.choose(index, false)
                    }
                }
            }

            Keys.onPressed: (event) => {
                if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
                    return
                const inWeek = small.month.cursor % 7
                const days = {
                    [Qt.Key_Left]: -1, [Qt.Key_Right]: 1, [Qt.Key_Up]: -7, [Qt.Key_Down]: 7, [Qt.Key_Home]: -inWeek,
                    [Qt.Key_End]: 6 - inWeek
                }[event.key]
                if (days !== undefined)
                    small.month.moveCursor(days)
                else if (event.key === Qt.Key_PageUp)
                    small.month.goMonth(-1)
                else if (event.key === Qt.Key_PageDown)
                    small.month.goMonth(1)
                else if ([Qt.Key_Return, Qt.Key_Enter, Qt.Key_Space].includes(event.key))
                    small.choose(small.month.cursor, true)
                else
                    return
                event.accepted = true
                grid.focusReason = Qt.TabFocusReason
            }

            Accessible.role: Accessible.Table
            Accessible.name: small.month.title
        }
    }

    function choose(cell: int, byKeyboard: bool) {
        month.choose(cell)
        chosen(byKeyboard)
    }

    Connections {
        target: small.month

        function onAnnouncement(text: string) {
            // Also on the arrows beside the title.
            if (small.activeFocus)
                grid.Accessible.announce(text)
        }
    }
}
