pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// "Something else…" of the repeat menu (DESIGN §3.29): how often, on which days and until when, and in a sentence what that means.
// The core (`repeat`) counts and writes. Esc changes nothing.
PickerPopup {
    id: panel

    required property var repeat
    // The month of the last day.
    required property var untilDay
    readonly property real labelWidth: Theme.scaled(Theme.composeLabelInline * 2)

    function show(anchor: Item, fromKeyboard: bool) {
        openUnder(anchor, fromKeyboard)
    }

    objectName: "repeatPanel"
    name: "Repeat"
    width: Math.min(Theme.scaled(Theme.repeatPanelWidth), (parent?.Window.width ?? Theme.repeatPanelWidth) - 2 * margins)
    padding: Theme.space16
    initialFocusItem: every

    Connections {
        target: panel.repeat

        function onFinished() {
            panel.close()
        }
    }

    component Name: Label {
        width: panel.labelWidth
        height: Theme.control
        verticalAlignment: Text.AlignVCenter
        tone: Label.Muted
        elide: Text.ElideRight
        Accessible.ignored: true
    }

    contentItem: Column {
        id: column

        spacing: Theme.space10

        Label {
            textStyle: Label.Base
            weight: Theme.weightSemiBold
            text: "Repeat"
            Accessible.role: Accessible.Heading
        }
        Row {
            spacing: Theme.space8

            Name { text: "Every" }
            EventChoice {
                id: every

                objectName: "repeatEvery"
                name: "Every"
                text: panel.repeat.everyText
                choices: panel.repeat.everies
                onPicked: (index) => panel.repeat.setEvery(index)
            }
            EventChoice {
                objectName: "repeatUnit"
                name: "Unit"
                text: panel.repeat.unitText
                choices: panel.repeat.units
                onPicked: (index) => panel.repeat.setUnit(index)
            }
        }
        Row {
            visible: panel.repeat.daysShown
            width: parent.width
            spacing: Theme.space8

            Name { text: "On" }
            Flow {
                width: parent.width - panel.labelWidth - parent.spacing
                spacing: Theme.space4

                Repeater {
                    // Their number: a day that is pressed stays the same item and keeps the keyboard.
                    model: panel.repeat.days.length

                    DayToggle {
                        required property int index
                        readonly property var day: panel.repeat.days[index]

                        objectName: "repeatDay" + index
                        letter: day.letter
                        name: day.name
                        current: day.on
                        onClicked: panel.repeat.toggleDay(index)
                    }
                }
            }
        }
        Row {
            width: parent.width
            spacing: Theme.space8

            Name { text: "Until" }
            Flow {
                width: parent.width - panel.labelWidth - parent.spacing
                spacing: Theme.space8

                EventChoice {
                    id: until

                    objectName: "repeatUntil"
                    name: "Until"
                    text: panel.repeat.untilText
                    glyph: panel.repeat.ends === "on" ? "calendar" : "chevron-down"
                    choices: panel.repeat.untils
                    invalid: panel.repeat.problem.length > 0
                    problem: panel.repeat.problem
                    onPicked: (index) => {
                        const id = panel.repeat.untils[index].id
                        panel.repeat.setEnds(id)
                        if (id === "on") {
                            panel.untilDay.open()
                            dayPanel.openUnder(until, until.visualFocus)
                        }
                    }
                }
                Stepper {
                    objectName: "repeatTimes"
                    visible: panel.repeat.ends === "after"
                    name: "Times"
                    text: String(panel.repeat.times)
                    value: panel.repeat.times
                    minimumValue: 1
                    maximumValue: panel.repeat.mostTimes
                    stepSize: 1
                    lessText: "Once less often"
                    moreText: "Once more often"
                    canLess: value > minimumValue
                    canMore: value < maximumValue
                    onStepped: (step) => panel.repeat.setTimes(panel.repeat.times + step)
                }
            }
        }
        Label {
            id: summary

            objectName: "repeatSummary"
            width: parent.width
            tone: panel.repeat.problem.length > 0 ? Label.Negative : Label.Muted
            text: panel.repeat.problem || panel.repeat.summary
            wrapMode: Text.Wrap
            onTextChanged: if (panel.opened) Accessible.announce(summary.text)
        }
        Row {
            anchors.right: parent.right
            spacing: Theme.space8

            Button {
                objectName: "repeatClear"
                size: Button.Small
                text: "Doesn't repeat"
                onClicked: panel.repeat.clear()
            }
            Button {
                objectName: "repeatDone"
                size: Button.Small
                variant: Button.Primary
                text: "Done"
                enabled: panel.repeat.problem.length === 0
                onClicked: panel.repeat.confirm()
            }
        }
    }

    PickerPopup {
        id: dayPanel

        objectName: "repeatDayPanel"
        name: "The last day"
        width: Theme.datePickerWidth
        padding: Theme.space14
        initialFocusItem: month
        contentItem: DatePicker {
            id: month

            dates: panel.untilDay
            onConfirmed: panel.untilDay.takeDay()
        }

        Connections {
            target: panel.untilDay

            function onFinished() {
                dayPanel.close()
            }
        }
    }
}
