pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// One person on "People's keys" (DESIGN §3.41): the keys that are here, each with what is known of it, "Always encrypt to…", and what
// can be done with them. Words and state are the core's (`PeopleKeys`, ARCHITECTURE §9.18); comparing opens over it (PeopleKeyDialog).
SettingsPage {
    id: page

    required property var people

    signal findRequested(address: string, name: string, fromKeyboard: bool)

    title: people.person
    ownTitle: true
    backText: "People's keys"

    Item {
        width: parent.width
        implicitHeight: Math.max(picture.height, names.height) + Theme.space8

        Avatar {
            id: picture

            initials: page.people.personInitials
            size: Theme.personAvatar
            textSize: Theme.textHeading
        }

        Column {
            id: names

            x: picture.width + Theme.space12
            y: Math.max(0, Math.round((picture.height - height) / 2))
            width: parent.width - x

            AnyScriptLabel {
                objectName: "sectionTitle"
                width: parent.width
                textStyle: Label.Heading
                weight: Theme.weightSemiBold
                wrapMode: Text.Wrap
                text: page.people.person
                Accessible.role: Accessible.Heading
            }
            AnyScriptLabel {
                objectName: "personAddress"
                visible: text.length > 0
                width: parent.width
                textStyle: Label.Note
                tone: Label.Muted
                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                text: page.people.personAddress
            }
            Label {
                objectName: "personNote"
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Note
                tone: Label.Muted
                text: page.people.personNote
            }
        }
    }

    Column {
        width: parent.width

        Repeater {
            // Rows that change stay the same items: the step gives the keyboard back to the button it was opened with.
            model: page.people.personKeys.length

            SettingRow {
                id: row

                required property int index
                readonly property var modelData: page.people.personKeys[index] ?? { name: "", text: "", icon: "", action: "" }

                objectName: "personKey"
                width: parent ? parent.width : 0
                iconName: modelData.icon
                name: modelData.name
                note: modelData.text

                Button {
                    objectName: "personKeyAct"
                    size: Button.Small
                    text: row.modelData.action
                    Accessible.name: text + ", " + row.modelData.name
                    onClicked: page.people.press(row.index)
                }
            }
        }

        SettingRow {
            width: parent.width
            name: page.people.alwaysText
            last: true

            Switch {
                objectName: "personAlways"
                text: page.people.alwaysText
                on: page.people.always
                onToggleRequested: (on) => page.people.setAlways(on)
            }
        }
    }

    Label {
        objectName: "personHint"
        visible: text.length > 0
        width: parent.width
        topPadding: Theme.space10
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: page.people.personHint
    }

    Flow {
        width: parent.width
        topPadding: Theme.space8
        spacing: Theme.space8

        Button {
            objectName: "personFind"
            size: Button.Small
            iconName: "search"
            text: "Find a key…"
            onClicked: page.findRequested(page.people.wanted, page.people.person, visualFocus)
        }
        Button {
            objectName: "personSave"
            size: Button.Small
            text: "Save as a file…"
            onClicked: page.people.save()
        }
        Button {
            objectName: "personRemove"
            size: Button.Small
            iconName: "delete"
            text: "Remove"
            Accessible.name: "Remove " + page.people.person
            onClicked: page.people.removePerson()
        }
    }
}
