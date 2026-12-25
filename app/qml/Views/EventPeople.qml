pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Who is in a meeting and what they answered (DESIGN §3.28): "You invited 5 people · 2 accepted", a row for each, what they wrote
// under it, and the way to remind those who haven't answered.
Column {
    id: list

    required property var details
    // A press on a name asks for the small card (DESIGN §3.38).
    property bool opensPeople: false

    signal personRequested(string address, string name, Item place, Item asker, bool byKeyboard)

    visible: details.peopleText.length > 0

    Label {
        objectName: "peopleHeading"
        width: parent.width
        bottomPadding: Theme.space6
        horizontalAlignment: Text.AlignLeft
        wrapMode: Text.Wrap
        textStyle: Label.Sm
        weight: Theme.weightMedium
        tone: Label.Muted
        text: list.details.peopleText
        Accessible.role: Accessible.Heading
    }

    Repeater {
        model: list.details.people

        Item {
            id: person

            required property int index
            required property var modelData
            readonly property string answer: modelData.answer

            objectName: "person" + index
            width: list.width
            implicitHeight: Theme.control + (said.visible ? said.height + Theme.space6 : 0)

            Avatar {
                id: picture

                y: Math.round((Theme.control - height) / 2)
                size: Theme.avatarCard
                textSize: Theme.textXs
                textColor: Theme.muted
                initials: person.modelData.initials
            }
            Row {
                id: answerRow

                anchors.right: parent.right
                height: Theme.control
                spacing: Theme.space6

                Icon {
                    objectName: "answerIcon"
                    anchors.verticalCenter: parent.verticalCenter
                    glyph: ({ "organiser": "person", "accepted": "check", "tentative": "info", "declined": "window-close",
                              "none": "clock" })[person.answer] ?? ""
                    size: Theme.iconRow
                    color: person.answer === "accepted" ? Theme.positive : person.answer === "declined" ? Theme.negative
                                                                                                         : Theme.muted
                }
                Label {
                    anchors.verticalCenter: parent.verticalCenter
                    textStyle: Label.Md
                    tone: Label.Soft
                    text: person.modelData.answerText
                    Accessible.ignored: true
                }
            }
            AnyScriptLabel {
                id: personName

                objectName: "personName"
                x: picture.width + Theme.space10
                width: Math.min(Math.ceil(implicitWidth),
                                Math.max(0, answerRow.x - x - Theme.space8 - (optional.visible ? optional.implicitWidth : 0)))
                height: Theme.control
                verticalAlignment: Text.AlignVCenter
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Base
                text: person.modelData.name
                elide: Text.ElideRight
                maximumLineCount: 1
                Accessible.ignored: true
            }
            PersonPress {
                id: personPress

                objectName: "personPress"
                visible: list.opensPeople && (person.modelData.address ?? "").length > 0
                anchors.left: personName.left
                anchors.right: personName.right
                anchors.verticalCenter: personName.verticalCenter
                height: Theme.space24
                who: person.modelData.spokenName
                onCardRequested: (byKeyboard) =>
                    list.personRequested(person.modelData.address, person.modelData.name, personName, personPress, byKeyboard)
            }
            Label {
                id: optional

                visible: person.modelData.optional ?? false
                anchors.left: personName.right
                height: Theme.control
                verticalAlignment: Text.AlignVCenter
                textStyle: Label.Md
                tone: Label.Muted
                text: " · optional"
                Accessible.ignored: true
            }
            AnyScriptLabel {
                id: said

                objectName: "personWords"
                visible: text.length > 0
                x: personName.x
                y: Theme.control
                width: parent.width - x
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Md
                tone: Label.Muted
                text: person.modelData.words ?? ""
                wrapMode: Text.Wrap
                Accessible.ignored: true
            }

            Accessible.role: Accessible.StaticText
            Accessible.name: modelData.spokenName
        }
    }

    TextButton {
        objectName: "remindThem"
        visible: text.length > 0
        leftPadding: 0
        small: true
        text: list.details.remindText
        onClicked: list.details.act("remind")
    }
}
