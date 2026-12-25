import QtQuick
import MyMail

// "Go to a date" (DESIGN §3.27, Ctrl+G): a field that reads "4 jan", "tomorrow" or "week 2", and the day it understood under it. The
// core (`date`) reads it.
PickerPopup {
    id: panel

    required property var date

    function show(button: Item, byKeyboard: bool) {
        date.openWith()
        field.text = ""
        openUnder(button, byKeyboard)
    }

    objectName: "calendarDatePanel"
    name: "Go to a date"
    width: Theme.scaled(Theme.viewMenuWidth)
    padding: Theme.space14
    initialFocusItem: field.input

    Connections {
        target: panel.date

        function onFinished() {
            panel.close()
        }
    }

    contentItem: Column {
        spacing: Theme.space8

        Label {
            width: parent.width
            textStyle: Label.Base
            weight: Theme.weightSemiBold
            text: panel.name
            Accessible.role: Accessible.Heading
        }
        TextField {
            id: field

            objectName: "dateField"
            width: parent.width
            name: "Date"
            input.onTextEdited: panel.date.setText(input.text)
            onAccepted: if (panel.date.canGo) panel.date.go()
        }
        Label {
            id: understood

            objectName: "dateUnderstood"
            width: parent.width
            visible: text.length > 0
            textStyle: Label.Md
            tone: panel.date.problem.length > 0 ? Label.Negative : Label.Muted
            text: panel.date.problem || panel.date.understood
            wrapMode: Text.Wrap
            // The keyboard stays in the field, so it is said.
            onTextChanged: if (panel.opened && understood.text.length > 0) Accessible.announce(understood.text)
        }
        Item {
            width: parent.width
            implicitHeight: go.height

            Label {
                anchors.left: parent.left
                anchors.right: go.left
                anchors.rightMargin: Theme.space8
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Sm
                tone: Label.Muted
                text: "Also “tomorrow” or “week 2”"
                wrapMode: Text.Wrap
            }
            Button {
                id: go

                objectName: "dateGo"
                anchors.right: parent.right
                size: Button.Small
                variant: Button.Primary
                text: "Go"
                enabled: panel.date.canGo
                onClicked: panel.date.go()
            }
        }
    }
}
