pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The time zone of the automatic replies (DESIGN §3.22): a field that finds a city, what matches, and always
// this computer's and the mailbox's zone. The core (`zones`, ARCHITECTURE §9.13) finds and marks; the focus
// stays in the field.
PickerPopup {
    id: popup

    required property var zones

    function show(anchor: Item, fromKeyboard: bool) {
        zones.open()
        find.clear()
        openUnder(anchor, fromKeyboard)
    }

    name: "Time zone"
    width: Theme.scaled(Theme.zonePickerWidth)
    initialFocusItem: find

    Connections {
        target: popup.zones

        function onFinished() {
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

                objectName: "zoneField"
                width: parent.width
                placeholderText: "Find a city or time zone"
                onTextEdited: popup.zones.search(text)

                Keys.onPressed: (event) => list.press(event)
            }
        }

        Label {
            objectName: "zoneNone"
            visible: text.length > 0
            width: parent.width
            leftPadding: Theme.space10
            rightPadding: Theme.space10
            bottomPadding: Theme.space8
            tone: Label.Muted
            wrapMode: Text.Wrap
            text: popup.zones.emptyText
        }

        PickerList {
            id: list

            objectName: "zoneList"
            width: parent.width
            picker: popup.zones
            onChosen: (row) => popup.zones.choose(row)
            Accessible.name: "Time zones"

            delegate: Column {
                id: entry

                required property int index
                required property string heading
                required property bool separated
                required property string city
                required property string marks
                required property string note

                width: ListView.view.width

                Rectangle {
                    visible: entry.separated
                    width: parent.width
                    height: Theme.borderWidth
                    color: Theme.border
                }

                Label {
                    visible: text.length > 0
                    width: parent.width
                    leftPadding: Theme.space10
                    topPadding: Theme.space4
                    bottomPadding: Theme.space4
                    textStyle: Label.Sm
                    weight: Theme.weightMedium
                    tone: Label.Muted
                    text: entry.heading
                    Accessible.role: Accessible.Heading
                }

                PickerRow {
                    objectName: "zone" + entry.index
                    width: parent.width
                    text: entry.city
                    marks: entry.marks
                    trailing: entry.note
                    marked: popup.zones.markedRow === entry.index
                    onActivated: popup.zones.choose(entry.index)
                }
            }
        }
    }
}
