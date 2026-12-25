pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// "Where do rules run?" (DESIGN §3.42): a note under the words that ask it.
PickerPopup {
    id: note

    readonly property var places: [
        ["Microsoft 365, Outlook.com", "At Microsoft. Always, and for your phone too."],
        ["Gmail, Google Workspace",
         "At Google. What Google can't do runs on this computer. Names, and rules that are off, are only on this computer."],
        ["Every other account",
         "On this computer, while my-mail is running. Mail that came meanwhile is sorted at the next start."]
    ]

    objectName: "rulesWhereNote"
    name: "Where rules run"
    width: Theme.rulesWhereWidth
    padding: Theme.space16
    initialFocusItem: words

    contentItem: FocusScope {
        implicitHeight: column.implicitHeight

        Column {
            id: column

            width: parent.width
            spacing: Theme.space10

            Label {
                width: parent.width
                textStyle: Label.Base
                weight: Theme.weightSemiBold
                wrapMode: Text.Wrap
                text: note.name
                Accessible.role: Accessible.Heading
            }

            Repeater {
                model: note.places

                Column {
                    id: place

                    required property var modelData

                    width: column.width

                    Label {
                        width: parent.width
                        textStyle: Label.Md
                        weight: Theme.weightMedium
                        wrapMode: Text.Wrap
                        text: place.modelData[0]
                    }

                    Label {
                        width: parent.width
                        textStyle: Label.Md
                        tone: Label.Soft
                        wrapMode: Text.Wrap
                        text: place.modelData[1]
                    }
                }
            }

            Label {
                width: parent.width
                textStyle: Label.Md
                tone: Label.Muted
                wrapMode: Text.Wrap
                text: "Rules look at new mail in the Inbox. Junk is sorted out before, and stays so."
            }
        }

        // There is nothing to press in it: the keyboard stands on the whole, and hears all of it.
        Item {
            id: words

            anchors.fill: parent
            focus: true
            activeFocusOnTab: true
            Accessible.role: Accessible.StaticText
            Accessible.focusable: true
            Accessible.name: note.places.map(place => place.join(": ")).join(" ")
                             + " Rules look at new mail in the Inbox. Junk is sorted out before, and stays so."

            FocusRing {
                shown: words.activeFocus && note.openedFromKeyboard
                targetRadius: Theme.radiusControl
            }
        }
    }
}
