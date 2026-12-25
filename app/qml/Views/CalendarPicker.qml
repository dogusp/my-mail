pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// "Move to a calendar…" (DESIGN §3.29, Ctrl+Shift+V): the calendars that can take the chosen event, by account, with a field that
// finds one, as "Move to…" has for folders. Which there are and what is marked is the core's (`picker`); the focus stays in the field.
PickerPopup {
    id: popup

    required property var picker
    // Which window it is in: an event's own, by its name, or the calendar.
    property string owner

    function show(anchor: Item, fromKeyboard: bool) {
        picker.open()
        find.clear()
        openUnder(anchor, fromKeyboard)
    }

    name: "Move to a calendar"
    width: Theme.pickerWidth
    initialFocusItem: find

    Connections {
        target: popup.picker

        function onFinished() {
            popup.close()
        }
        // There is one list of them: another window has it now.
        function onOwnerChanged() {
            if (popup.visible && popup.picker.owner !== popup.owner)
                popup.close()
        }
    }

    contentItem: Column {
        spacing: Theme.menuGap

        Item {
            width: parent.width
            implicitHeight: find.height + Theme.space8

            PickerField {
                id: find

                objectName: "targetField"
                width: parent.width
                placeholderText: "Find a calendar"
                onTextEdited: popup.picker.search(text)

                Keys.onPressed: (event) => list.press(event)
            }
        }

        Label {
            objectName: "targetNone"
            visible: text.length > 0
            width: parent.width
            leftPadding: Theme.space10
            rightPadding: Theme.space10
            bottomPadding: Theme.space8
            tone: Label.Muted
            wrapMode: Text.Wrap
            text: popup.picker.emptyText
        }

        PickerList {
            id: list

            objectName: "targetList"
            width: parent.width
            picker: popup.picker
            onChosen: (row) => popup.picker.choose(row)
            Accessible.name: "Calendars"

            delegate: Column {
                id: entry

                required property int index
                required property string heading
                required property string name
                required property string marks
                required property string shape
                required property string colour

                width: ListView.view.width

                Label {
                    visible: text.length > 0
                    width: parent.width
                    leftPadding: Theme.space10
                    topPadding: Theme.space8
                    bottomPadding: Theme.space4
                    textStyle: Label.Sm
                    weight: Theme.weightMedium
                    tone: Label.Muted
                    text: entry.heading
                    elide: Text.ElideRight
                    Accessible.role: Accessible.Heading
                }
                PickerRow {
                    objectName: "target" + entry.index
                    width: parent.width
                    leading: CalendarMark {
                        shape: entry.shape
                        colour: entry.colour
                    }
                    text: entry.name
                    marks: entry.marks
                    marked: popup.picker.markedRow === entry.index
                    onActivated: popup.picker.choose(entry.index)
                }
            }
        }
    }
}
