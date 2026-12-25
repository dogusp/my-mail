pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// What can still be added to a contact (DESIGN §3.37): a chip with a plus sign for each field.
Flow {
    id: row

    // `[{ id, text }]`
    required property var chips

    signal chosen(string id)

    // False when that field can't be added now.
    function focusChip(id: string, reason: int): bool {
        const chip = children.find(one => one.objectName === "add-" + id) as Item
        chip?.forceActiveFocus(reason)
        return chip !== undefined && chip !== null
    }

    visible: chips.length > 0
    spacing: Theme.space6

    Repeater {
        model: row.chips

        T.AbstractButton {
            id: chip

            required property var modelData
            readonly property color ink: hovered || down || visualFocus ? Theme.text : Theme.muted

            objectName: "add-" + modelData.id
            text: modelData.text
            implicitWidth: implicitContentWidth + leftPadding + rightPadding
            implicitHeight: Theme.controlSm
            leftPadding: Theme.space10
            rightPadding: Theme.space10
            focusPolicy: Qt.TabFocus
            hoverEnabled: true
            onClicked: row.chosen(modelData.id)

            contentItem: Row {
                spacing: Theme.space6

                Icon {
                    anchors.verticalCenter: parent.verticalCenter
                    glyph: "plus"
                    size: Theme.iconSm
                    color: chip.ink
                }
                Text {
                    anchors.verticalCenter: parent.verticalCenter
                    text: chip.text
                    textFormat: Text.PlainText
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.textSm
                    font.weight: Theme.weightMedium
                    color: chip.ink
                }
            }
            background: Rectangle {
                radius: height / 2
                color: chip.down ? Theme.press : chip.hovered ? Theme.hover : Theme.none
                border.width: Theme.borderWidth
                border.color: Theme.border

                FocusRing {
                    shown: chip.visualFocus
                    targetRadius: parent.radius
                }
            }

            Keys.onReturnPressed: (event) => { chip.animateClick(); event.accepted = true }
            Keys.onEnterPressed: (event) => { chip.animateClick(); event.accepted = true }

            Accessible.role: Accessible.Button
            Accessible.name: "Add " + text
            Accessible.focusable: true
            Accessible.onPressAction: chip.click()
        }
    }
}
