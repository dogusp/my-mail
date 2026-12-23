pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// From when until when automatic replies go out (DESIGN §3.22): a day and a time each, and the time zone at the
// far edge. A day opens the month, a time the half hours of the day with a field for any other. The core
// (`replies`, `day`, `times`, ARCHITECTURE §9.13) knows the days that can be chosen and what is wrong.
Column {
    id: dates

    required property var replies
    readonly property bool bad: replies.dateProblem.length > 0
    readonly property Item untilButton: until.dayButton
    readonly property alias dayPopup: dayPopup
    readonly property alias timePopup: timePopup
    readonly property alias zonePopup: zonePopup

    spacing: Theme.space6

    component Moment: Row {
        id: moment

        required property string name
        required property string end
        required property string dayText
        required property string timeText
        property bool invalid: false
        readonly property alias dayButton: dayButton

        spacing: Theme.space8

        Label {
            width: Theme.replyLabelWidth
            height: Theme.control
            verticalAlignment: Text.AlignVCenter
            tone: Label.Muted
            text: moment.name
            Accessible.ignored: true
        }

        SelectButton {
            id: dayButton

            objectName: moment.end + "Day"
            // In a narrow dialog the day gives way, not the time.
            width: Math.min(Theme.replyDateWidth, dates.width - Theme.replyLabelWidth - timeButton.width
                                                  - 2 * moment.spacing)
            small: true
            glyph: "calendar"
            text: moment.dayText
            spokenName: moment.name + ", day: " + text
            invalid: moment.invalid
            problem: moment.invalid ? dates.replies.dateProblem : ""
            open: dayPopup.visible && dayPopup.parent === dayButton
            onClicked: {
                dates.replies.day.open(moment.end)
                dayPopup.openUnder(dayButton, visualFocus)
            }
        }

        SelectButton {
            id: timeButton

            objectName: moment.end + "Time"
            width: Math.max(Theme.replyTimeWidth, implicitWidth)
            small: true
            text: moment.timeText
            spokenName: moment.name + ", time: " + text
            open: timePopup.visible && timePopup.parent === timeButton
            onClicked: {
                dates.replies.times.open(moment.end)
                timePopup.openUnder(timeButton, visualFocus)
            }
        }
    }

    Moment {
        name: "From"
        end: "from"
        dayText: dates.replies.fromDay
        timeText: dates.replies.fromTime
    }

    Item {
        width: parent.width
        implicitHeight: beside ? until.implicitHeight : until.implicitHeight + zone.height

        readonly property bool beside: until.implicitWidth + Theme.space12 + zone.implicitWidth <= width

        Moment {
            id: until

            name: "Until"
            end: "until"
            dayText: dates.replies.untilDay
            timeText: dates.replies.untilTime
            invalid: dates.bad
        }

        TextButton {
            id: zone

            objectName: "zoneButton"
            x: parent.beside ? parent.width - width : Theme.replyLabelWidth + Theme.space8 - leftPadding
            y: parent.beside ? 0 : until.implicitHeight
            tone: TextButton.Muted
            font.pixelSize: Theme.textMd
            font.weight: Theme.weightRegular
            iconName: "chevron-down"
            iconSize: Theme.iconSm
            iconLast: true
            text: dates.replies.zoneText
            Accessible.role: Accessible.ButtonMenu
            Accessible.name: "Time zone: " + text
            onClicked: zonePopup.show(zone, visualFocus)
        }
    }

    Label {
        objectName: "dateProblem"
        visible: dates.bad
        x: Theme.replyLabelWidth + Theme.space8
        width: parent.width - x
        textStyle: Label.Sm
        tone: Label.Negative
        wrapMode: Text.Wrap
        text: dates.replies.dateProblem
        onVisibleChanged: if (visible) Accessible.announce(text)
        Accessible.role: Accessible.AlertMessage
    }

    PickerPopup {
        id: dayPopup

        objectName: "dayPopup"
        name: "Choose a day"
        width: Theme.scaled(Theme.datePickerWidth)
        padding: Theme.space14
        initialFocusItem: month

        Connections {
            target: dates.replies.day

            function onFinished() {
                dayPopup.close()
            }
        }

        contentItem: DatePicker {
            id: month

            objectName: "replyMonth"
            dates: dayPopup.days
            onConfirmed: dayPopup.days.takeDay()
        }

        readonly property var days: dates.replies.day
    }

    PickerPopup {
        id: timePopup

        objectName: "timePopup"
        name: "Choose a time"
        width: Math.max(Theme.scaled(Theme.replyTimesWidth), field.implicitWidth + 2 * padding)
        initialFocusItem: field

        readonly property var times: dates.replies.times

        onOpened: {
            field.selectAll()
            Qt.callLater(hours.showMiddle)
        }

        Connections {
            target: timePopup.times

            function onFinished() {
                timePopup.close()
            }
        }

        contentItem: Column {
            spacing: Theme.space6

            TimeField {
                id: field

                objectName: "replyTimeField"
                width: parent.width
                value: timePopup.times.value
                invalid: timePopup.times.problem.length > 0
                problem: timePopup.times.problem
                onTyped: (text) => timePopup.times.type(text)
                onAccepted: timePopup.times.take()

                Keys.onPressed: (event) => {
                    if (event.key !== Qt.Key_Return && event.key !== Qt.Key_Enter)
                        hours.press(event)
                }
            }

            PickerList {
                id: hours

                objectName: "replyTimes"
                width: parent.width
                picker: timePopup.times
                maximumHeight: Theme.replyTimesRows * (Theme.menuRowHeight + Theme.menuGap)

                function showMiddle() {
                    forceLayout()
                    positionViewAtIndex(timePopup.times.markedRow, ListView.Center)
                }

                onChosen: (row) => timePopup.times.choose(row)
                Accessible.name: "Times"

                delegate: PickerRow {
                    required property int index
                    required property string time

                    width: ListView.view.width
                    text: time
                    marked: timePopup.times.markedRow === index
                    onActivated: timePopup.times.choose(index)
                }
            }
        }
    }

    RepliesZonePicker {
        id: zonePopup

        objectName: "zonePopup"
        zones: dates.replies.zones
    }
}
