import QtQuick
import QtQuick.Templates as T
import MyMail

// Somebody a mail goes to (DESIGN §3.2): 26 tall, a pill in `selectionInactive`, with a button that
// removes them. An entry that is no address has a `negative` outline, a warning and a tooltip.
// Double-click or Enter edits it, Delete and Backspace remove it; the arrows are the field's.
T.Control {
    id: chip

    required property int index
    required property string name
    required property string address
    required property bool invalid
    required property string spokenName
    property real maximumWidth: Infinity

    signal editRequested()
    signal removeRequested()

    implicitWidth: Math.min(maximumWidth, implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Theme.controlSm
    leftPadding: Theme.space10
    rightPadding: Theme.space2 + Theme.borderWidth
    focusPolicy: Qt.ClickFocus
    hoverEnabled: true

    contentItem: Item {
        implicitWidth: warningIcon.width + (warningIcon.visible ? Theme.space4 : 0)
                       + Math.ceil(nameText.implicitWidth) + Theme.space2 + remove.width

        MouseArea {
            anchors.fill: parent
            onPressed: chip.forceActiveFocus(Qt.MouseFocusReason)
            onDoubleClicked: chip.editRequested()
        }

        Icon {
            id: warningIcon

            anchors.verticalCenter: parent.verticalCenter
            visible: chip.invalid
            width: visible ? Theme.iconSm : 0
            glyph: "warning"
            size: Theme.iconSm
            color: Theme.negative
        }

        AnyScriptLabel {
            id: nameText

            objectName: "chipName"
            anchors.left: warningIcon.right
            anchors.leftMargin: warningIcon.visible ? Theme.space4 : 0
            anchors.right: remove.left
            anchors.rightMargin: Theme.space2
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Md
            text: chip.name.length > 0 ? chip.name : chip.address
            elide: Text.ElideRight
            Accessible.ignored: true
        }

        IconButton {
            id: remove

            objectName: "chipRemove"
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            implicitWidth: Theme.controlXs
            implicitHeight: Theme.controlXs
            focusPolicy: Qt.NoFocus
            iconName: "window-close"
            iconSize: Theme.iconDismiss
            text: "Remove " + nameText.text
            onClicked: chip.removeRequested()

            // The target is 24, the drawn button 20.
            containmentMask: Item {
                x: -Theme.space2
                y: -Theme.space2
                width: remove.width + 2 * Theme.space2
                height: remove.height + 2 * Theme.space2
            }
        }
    }

    background: Rectangle {
        radius: height / 2
        color: Theme.selectionInactive
        border.width: chip.invalid ? Theme.borderWidth : 0
        border.color: Theme.negative

        FocusRing {
            shown: chip.activeFocus
            targetRadius: parent.radius
        }
    }

    ToolTip {
        objectName: "chipToolTip"
        text: chip.invalid ? "This isn't a valid address" : chip.address
        visible: chip.hovered && !remove.hovered && (chip.invalid || chip.address !== nameText.text)
    }

    Keys.onPressed: (event) => {
        if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_F2)
            editRequested()
        else if (event.key === Qt.Key_Delete || event.key === Qt.Key_Backspace)
            removeRequested()
        else
            return
        event.accepted = true
    }

    Accessible.role: Accessible.ListItem
    Accessible.name: spokenName
    Accessible.description: "Enter edits, Delete removes"
    Accessible.focusable: true
}
