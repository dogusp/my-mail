pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// When: flagging with a date and snoozing (DESIGN §3.13). First a menu whose lines say exactly
// when each is, then, for "Choose a date…", a month to pick the day in, with a time when snoozing.
// The core (`TimeChoices`) says which times there are, what they are called, and what the date and
// time chosen mean; the button that confirms waits until they are a moment that can be.
Item {
    id: times

    required property var picker

    readonly property bool engaged: menu.engaged || panel.engaged
    readonly property bool snoozing: picker.kind === "snooze"
    property Item anchorItem: null

    // `kind` is "flag" or "snooze"; the menu opens under `anchor`, or at the top of the window.
    function show(kind: string, anchor: Item, fromKeyboard: bool) {
        picker.open(kind)
        anchorItem = anchor
        showMenu(fromKeyboard)
    }

    // The second step alone: the palette has shown the first.
    function showDate(kind: string, anchor: Item, fromKeyboard: bool) {
        picker.open(kind)
        anchorItem = anchor
        picker.startDate()
        panel.returnFocusTo = null
        panel.openUnder(anchor, fromKeyboard)
    }

    function showMenu(fromKeyboard: bool) {
        const place = anchorItem && anchorItem.visible ? anchorItem : T.Overlay.overlay
        menu.parent = place
        menu.x = Math.round((place.width - menu.width) / 2)
        menu.y = place === anchorItem ? place.height + Theme.space6 : Theme.paletteTop
        if (fromKeyboard)
            menu.openFromKeyboard()
        else
            menu.open()
    }

    // From one step to the other: the focus goes back to where it was before the first when the
    // second closes.
    function chooseDate() {
        const byKeyboard = menu.openedFromKeyboard
        panel.returnFocusTo = menu.returnFocusTo
        menu.returnFocusTo = null
        picker.startDate()
        panel.openUnder(anchorItem, byKeyboard)
    }

    function back() {
        const byKeyboard = panel.openedFromKeyboard
        const target = panel.returnFocusTo
        panel.returnFocusTo = null
        panel.close()
        picker.back()
        if (target)
            target.forceActiveFocus(Qt.OtherFocusReason)
        showMenu(byKeyboard)
    }

    Connections {
        target: times.picker

        function onFinished() {
            panel.close()
        }
    }

    Menu {
        id: menu

        objectName: "timesMenu"
        name: times.snoozing ? "Snooze" : "Flag"
        width: Math.max(times.snoozing ? Theme.snoozeMenuWidth : Theme.flagMenuWidth, implicitWidth)
        margins: Theme.space6

        Instantiator {
            model: times.picker.choices
            onObjectAdded: (index, object) => menu.insertItem(index, object as Item)
            onObjectRemoved: (index, object) => menu.removeItem(object as Item)

            delegate: MenuItem {
                required property int index
                required property var modelData

                objectName: "time-" + modelData.id
                text: modelData.text
                note: modelData.when
                onTriggered: times.picker.choose(modelData.id)
            }
        }

        // Snoozing has its line before the last step, flagging after it, as drawn.
        MenuSeparator {
            visible: times.snoozing
            height: visible ? implicitHeight : 0
        }

        MenuItem {
            objectName: "timeDate"
            text: times.snoozing ? "Choose a date and time…" : "Choose a date…"
            onTriggered: times.chooseDate()
        }

        MenuSeparator {
            height: visible ? implicitHeight : 0
        }

        MenuItem {
            objectName: "timeNoDate"
            visible: !times.snoozing
            enabled: visible
            height: visible ? implicitHeight : 0
            text: "No date"
            onTriggered: times.picker.choose("no-date")
        }

        MenuItem {
            objectName: "timeClear"
            visible: !times.snoozing && times.picker.canClear
            enabled: visible
            height: visible ? implicitHeight : 0
            text: "Clear flag"
            shortcut: times.picker.clearKeys
            onTriggered: times.picker.choose("clear")
        }

        MenuNote {
            visible: times.snoozing
            height: visible ? implicitHeight : 0
            text: "my-mail brings it back while it is open, or the next time it starts."
        }
    }

    PickerPopup {
        id: panel

        objectName: "datePanel"
        name: times.snoozing ? "Choose a date and time" : "Flag with a date"
        width: times.snoozing ? Theme.dateTimePickerWidth : Theme.datePickerWidth
        padding: Theme.space14
        initialFocusItem: dates

        contentItem: Column {
            spacing: Theme.space12

            Keys.onEscapePressed: (event) => {
                event.accepted = true
                times.back()
            }

            PickersHeader {
                width: parent.width
                title: panel.name
                onBackRequested: times.back()
            }

            DatePicker {
                id: dates

                objectName: "dates"
                width: parent.width
                dates: times.picker
                onConfirmed: times.picker.confirm()
            }

            Item {
                visible: times.snoozing
                width: parent.width
                implicitHeight: timeRow.implicitHeight

                Label {
                    anchors.verticalCenter: timeRow.verticalCenter
                    width: Math.max(0, timeRow.x - Theme.space8)
                    textStyle: Label.Md
                    tone: Label.Muted
                    text: "Time"
                    elide: Text.ElideRight
                    Accessible.ignored: true
                }

                Row {
                    id: timeRow

                    anchors.right: parent.right
                    spacing: Theme.space8

                    ChipGroup {
                        objectName: "usualTimes"
                        anchors.verticalCenter: parent.verticalCenter
                        labels: times.picker.usualTimes
                        currentIndex: times.picker.usualTimes.indexOf(times.picker.time)
                        onChosen: (index) => times.picker.setTime(times.picker.usualTimes[index])
                        Accessible.name: "Usual times"
                    }

                    TimeField {
                        objectName: "timeField"
                        value: times.picker.time
                        invalid: times.picker.timeProblem.length > 0
                        problem: times.picker.timeProblem
                        onTyped: (text) => times.picker.setTime(text)
                        onAccepted: times.picker.confirm()
                    }
                }
            }

            Item {
                width: parent.width
                implicitHeight: Math.max(summary.implicitHeight, confirm.implicitHeight)

                Label {
                    id: summary

                    objectName: "dateSummary"
                    anchors.left: parent.left
                    anchors.right: confirm.left
                    anchors.rightMargin: Theme.space8
                    anchors.verticalCenter: parent.verticalCenter
                    textStyle: Label.Md
                    tone: times.picker.timeProblem.length > 0 ? Label.Negative : Label.Muted
                    text: times.picker.timeProblem.length > 0 ? times.picker.timeProblem : times.picker.summary
                    wrapMode: Text.Wrap
                }

                Button {
                    id: confirm

                    objectName: "dateConfirm"
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    size: Button.Small
                    variant: Button.Primary
                    text: times.snoozing ? "Snooze" : "Flag"
                    enabled: times.picker.ready
                    onClicked: times.picker.confirm()
                }
            }
        }
    }
}
