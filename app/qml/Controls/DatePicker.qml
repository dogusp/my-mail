pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// A month to pick a day in (DESIGN §3.13): its name with the two month buttons, the weekdays, and
// the days in 32 px cells. Today is `accent`, the chosen day is filled with `accentFill`, days of the next
// month are `muted`, days gone by are `faint` and cannot be chosen. What the days are, which week
// day comes first and what each is called are the core's (`dates`); this draws them.
//
// The grid is one Tab stop: the arrows go a day or a week, Home and End to the ends of the week,
// Page Up and Page Down a month; Enter confirms.
FocusScope {
    id: picker

    // The core's object: `monthTitle`, `weekdays`, `days`, `date`, `canGoBack`, `canGoForward`,
    // `stepMonth(step)`, `chooseDate(date)`, `moveDate(days)`, `moveInWeek(toEnd)`,
    // `moveMonth(step)`.
    required property var dates

    signal confirmed()
    signal announced(string text)

    implicitWidth: column.implicitWidth
    implicitHeight: column.implicitHeight

    Column {
        id: column

        width: parent.width
        spacing: Theme.space12

        Item {
            width: parent.width
            implicitHeight: previous.height + Theme.space4

            Label {
                objectName: "monthTitle"
                anchors.left: parent.left
                anchors.leftMargin: Theme.space8
                anchors.right: previous.left
                height: previous.height
                textStyle: Label.Base
                weight: Theme.weightSemiBold
                text: picker.dates.monthTitle
                elide: Text.ElideRight
                Accessible.role: Accessible.Heading
            }

            IconButton {
                id: previous

                objectName: "previousMonth"
                anchors.right: next.left
                iconName: "chevron-left"
                text: "Previous month"
                enabled: picker.dates.canGoBack
                onClicked: picker.dates.stepMonth(-1)
            }

            IconButton {
                id: next

                objectName: "nextMonth"
                anchors.right: parent.right
                iconName: "chevron-right"
                text: "Next month"
                enabled: picker.dates.canGoForward
                onClicked: picker.dates.stepMonth(1)
            }
        }

        T.Control {
            id: grid

            objectName: "dayGrid"
            width: parent.width
            implicitHeight: implicitContentHeight
            padding: 0
            focus: true
            focusPolicy: Qt.StrongFocus

            readonly property real cellWidth: width / 7

            contentItem: Column {
                Row {
                    Repeater {
                        model: picker.dates.weekdays

                        Text {
                            required property string modelData

                            width: grid.cellWidth
                            height: Theme.weekdayHeight
                            horizontalAlignment: Text.AlignHCenter
                            verticalAlignment: Text.AlignVCenter
                            text: modelData
                            textFormat: Text.PlainText
                            font.family: Theme.fontFamily
                            font.pixelSize: Theme.textXs
                            font.weight: Theme.weightMedium
                            color: Theme.muted
                            // Each day says its weekday itself.
                            Accessible.ignored: true
                        }
                    }
                }

                Grid {
                    columns: 7

                    Repeater {
                        model: picker.dates.days

                        Item {
                            id: day

                            required property var modelData
                            readonly property bool chosen: modelData.date === picker.dates.date

                            objectName: "day-" + modelData.date
                            // Said to be unavailable, too.
                            enabled: modelData.available
                            width: grid.cellWidth
                            height: Theme.control

                            Rectangle {
                                id: cell

                                anchors.centerIn: parent
                                width: Theme.control
                                height: Theme.control
                                radius: Theme.radiusControl
                                color: day.chosen ? Theme.accentFill
                                     : !day.modelData.available ? Theme.none
                                     : press.pressed ? Theme.press : hover.hovered ? Theme.hover : Theme.none

                                Text {
                                    objectName: "dayNumber"
                                    anchors.centerIn: parent
                                    text: day.modelData.label
                                    textFormat: Text.PlainText
                                    font.family: Theme.fontFamily
                                    font.pixelSize: Theme.textMd
                                    font.weight: day.chosen || day.modelData.today ? Theme.weightSemiBold
                                                                                   : Theme.weightRegular
                                    color: day.chosen ? Theme.accentOn
                                         : !day.modelData.available ? Theme.faint
                                         : day.modelData.today ? Theme.accent
                                         : day.modelData.outside ? Theme.muted : Theme.text
                                }

                                FocusRing {
                                    shown: day.chosen && grid.visualFocus
                                    targetRadius: Theme.radiusControl
                                }
                            }

                            HoverHandler {
                                id: hover
                            }

                            TapHandler {
                                id: press

                                enabled: day.modelData.available
                                onTapped: {
                                    grid.forceActiveFocus(Qt.MouseFocusReason)
                                    grid.focusReason = Qt.MouseFocusReason
                                    picker.dates.chooseDate(day.modelData.date)
                                }
                            }

                            Accessible.role: Accessible.Cell
                            Accessible.name: modelData.spoken
                            Accessible.selectable: modelData.available
                            Accessible.selected: chosen
                            Accessible.focusable: modelData.available
                            Accessible.focused: chosen && grid.activeFocus
                            Accessible.onPressAction: if (modelData.available) picker.dates.chooseDate(modelData.date)
                        }
                    }
                }
            }

            Keys.onPressed: (event) => {
                if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
                    return
                if (event.key === Qt.Key_Left)
                    picker.dates.moveDate(-1)
                else if (event.key === Qt.Key_Right)
                    picker.dates.moveDate(1)
                else if (event.key === Qt.Key_Up)
                    picker.dates.moveDate(-7)
                else if (event.key === Qt.Key_Down)
                    picker.dates.moveDate(7)
                else if (event.key === Qt.Key_Home)
                    picker.dates.moveInWeek(false)
                else if (event.key === Qt.Key_End)
                    picker.dates.moveInWeek(true)
                else if (event.key === Qt.Key_PageUp)
                    picker.dates.moveMonth(-1)
                else if (event.key === Qt.Key_PageDown)
                    picker.dates.moveMonth(1)
                else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                    // Held, it may be the one that opened this.
                    if (!event.isAutoRepeat)
                        picker.confirmed()
                } else
                    return
                event.accepted = true
                grid.focusReason = Qt.TabFocusReason
            }

            Accessible.role: Accessible.Table
            Accessible.name: picker.dates.monthTitle
        }
    }

    // Moving the chosen day with the keys says it.
    Connections {
        target: picker.dates

        function onDateChanged() {
            if (grid.activeFocus && picker.dates.dateSpoken.length > 0)
                grid.Accessible.announce(picker.dates.dateSpoken)
        }
        // The buttons turn to a month and stay where they are.
        function onMonthTitleChanged() {
            if (!previous.activeFocus && !next.activeFocus)
                return
            grid.Accessible.announce(picker.dates.monthTitle)
            picker.announced(picker.dates.monthTitle)
        }
    }
}
