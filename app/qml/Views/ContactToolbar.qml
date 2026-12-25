pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// What can be done with a person or a group, over their page (DESIGN §3.37, §3.44). The core says what is offered: `kind` is `words` at
// the left or `icon` at the far edge. In the list's place it begins with the way back and the name of what one goes back to, and
// "Groups…" is its icon alone.
Toolbar {
    id: bar

    // `[{ id, text, icon, kind }]`
    required property var entries
    property bool narrow: false
    property string placeName

    signal chosen(string id, Item button, bool byKeyboard)
    signal backRequested(int reason)

    readonly property string editKey: Session.placeKey("contacts", "edit")
    readonly property var keys: ({ "edit": editKey, "rename": editKey, "delete": Session.placeKey("contacts", "delete") })
    readonly property var words: entries.filter(one => one.kind !== "icon")
    readonly property var signs: entries.filter(one => one.kind === "icon")

    function buttonOf(id: string): Item {
        return buttons.find(button => button.visible && button.objectName === "contactTool-" + id) ?? null
    }

    name: "Contact"

    component Sign: IconButton {
        id: sign

        required property var entry

        objectName: "contactTool-" + entry.id
        iconName: entry.icon
        text: entry.text
        shortcut: bar.keys[entry.id] ?? ""
        onClicked: bar.chosen(entry.id, sign, visualFocus)
        Accessible.role: entry.id === "more" ? Accessible.ButtonMenu : Accessible.Button
    }

    IconButton {
        id: back

        objectName: "backToContacts"
        visible: bar.narrow
        iconName: "chevron-left"
        text: "Back to " + bar.placeName
        shortcut: "Esc"
        onClicked: bar.backRequested(visualFocus ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }
    ToolbarPlace {
        text: bar.narrow ? bar.placeName : ""
        // Beside the arrow and the other buttons, inside the margins.
        room: bar.width - 2 * Theme.space12 - (back.width + Theme.space2) - bar.signs.length * (Theme.control + Theme.space2)
              - bar.words.length * Theme.scaled(Theme.fieldLabelWidth)
    }
    Repeater {
        model: bar.words

        ToolbarButton {
            id: word

            required property var modelData

            objectName: "contactTool-" + modelData.id
            visible: !(bar.narrow && modelData.id === "groups")
            iconName: modelData.icon
            text: modelData.text
            shortcut: bar.keys[modelData.id] ?? ""
            onClicked: bar.chosen(modelData.id, word, visualFocus)
        }
    }
    Repeater {
        model: bar.narrow ? bar.words.filter(one => one.id === "groups") : []

        Sign {
            required property var modelData

            entry: modelData
        }
    }
    trailing: Repeater {
        model: bar.signs

        Sign {
            required property var modelData

            entry: modelData
        }
    }

    Rectangle {
        parent: bar
        anchors.bottom: parent.bottom
        width: parent.width
        height: Theme.borderWidth
        color: Theme.border
    }
}
