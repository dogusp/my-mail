pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A postal address of a contact being written (DESIGN §3.37): its parts as the core names and orders them, its kind, and a × to take
// it away.
Column {
    id: postal

    // `{ id, parts: [{ id, label, value }], kinds: [{ id, text, chosen }] }`
    required property var address
    property bool narrow: false

    signal typed(string part, string text)
    signal kindChosen(string kind)
    signal removed(bool byKeyboard)

    function focusStart() {
        focusFirst(Qt.OtherFocusReason)
    }
    function focusFirst(reason: int) {
        const first = parts.itemAt(0) as TextField
        first?.input.forceActiveFocus(reason)
    }
    function hasKeys(): bool {
        for (let at = Window.activeFocusItem; at; at = at.parent) {
            if (at === postal)
                return true
        }
        return false
    }

    spacing: Theme.space8

    Item {
        width: parent.width
        implicitHeight: Theme.controlLg

        Label {
            anchors.verticalCenter: parent.verticalCenter
            width: (kind.visible ? kind.x : remove.x) - Theme.space8
            textStyle: Label.Md
            weight: Theme.weightSemiBold
            text: "Postal address"
            elide: Text.ElideRight
            Accessible.role: Accessible.Heading
        }
        EventChoice {
            id: kind

            objectName: "postalKind"
            visible: postal.address.kinds.length > 0
            x: remove.x - Theme.space8 - width
            width: Theme.scaled(Theme.contactKindWidth)
            height: Theme.controlLg
            name: "Kind"
            text: postal.address.kinds.find(one => one.chosen)?.text ?? ""
            choices: postal.address.kinds
            menuWidth: Theme.scaled(Theme.contactKindWidth)
            onPicked: (index) => postal.kindChosen(postal.address.kinds[index].id)
        }
        IconButton {
            id: remove

            objectName: "postalRemove"
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            iconName: "window-close"
            iconSize: Theme.iconSm
            text: "Remove"
            Accessible.name: "Remove the postal address"
            onClicked: postal.removed(visualFocus)
        }
    }
    Flow {
        id: grid

        readonly property real half: Math.floor((width - spacing) / 2)

        width: parent.width
        spacing: Theme.space10

        Repeater {
            id: parts

            model: postal.address.parts.length

            TextField {
                id: part

                required property int index
                readonly property var piece: postal.address.parts[index] ?? ({ id: "", label: "", value: "" })

                objectName: "postal-" + piece.id
                // The first line has the width.
                width: postal.narrow || index === 0 ? grid.width : grid.half
                label: piece.label
                text: piece.value

                Connections {
                    target: part.input

                    function onTextEdited() {
                        postal.typed(part.piece.id, part.text)
                    }
                }
            }
        }
    }
}
