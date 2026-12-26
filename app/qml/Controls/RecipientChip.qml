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
    // The sign of whether they can read an encrypted mail: "lock", "warning", or nothing.
    required property string readable
    // A group stays one chip (§3.38): it has the people's sign, and a menu in place of being edited.
    required property bool isGroup
    property real maximumWidth: Infinity
    // It can only be read.
    property bool fixed: false

    signal menuRequested(bool byKeyboard)
    signal editRequested()
    signal removeRequested()

    implicitWidth: Math.min(maximumWidth, implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Theme.controlSm
    leftPadding: Theme.space10
    // The circle is as far from the end as from the top.
    rightPadding: Math.round((height - Theme.controlXs) / 2) - remove.reach
    focusPolicy: Qt.ClickFocus
    hoverEnabled: true

    contentItem: Item {
        implicitWidth: signIcon.width + (signIcon.shown ? Theme.space4 : 0)
                       + Math.ceil(nameText.implicitWidth) + Theme.space6 - remove.reach + remove.width

        MouseArea {
            anchors.fill: parent
            onPressed: chip.forceActiveFocus(Qt.MouseFocusReason)
            onClicked: if (chip.isGroup && !chip.fixed) chip.menuRequested(false)
            onDoubleClicked: if (!chip.isGroup && !chip.fixed) chip.editRequested()
        }

        Icon {
            id: signIcon

            readonly property bool shown: chip.invalid || chip.isGroup || chip.readable.length > 0

            objectName: "chipSign"
            anchors.verticalCenter: parent.verticalCenter
            visible: shown
            width: shown ? Theme.iconSm : 0
            glyph: chip.invalid ? "warning" : chip.isGroup ? "people" : chip.readable
            size: Theme.iconSm
            color: chip.invalid ? Theme.negative : !chip.isGroup && chip.readable === "warning" ? Theme.warning : Theme.muted
        }

        AnyScriptLabel {
            id: nameText

            objectName: "chipName"
            anchors.left: signIcon.right
            anchors.leftMargin: signIcon.shown ? Theme.space4 : 0
            anchors.right: remove.left
            anchors.rightMargin: Theme.space6 - remove.reach
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Md
            text: chip.name.length > 0 ? chip.name : chip.address
            elide: Text.ElideRight
            Accessible.ignored: true
        }

        RemoveButton {
            id: remove

            objectName: "chipRemove"
            visible: !chip.fixed
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            focusPolicy: Qt.NoFocus
            text: "Remove " + nameText.text
            onClicked: chip.removeRequested()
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
        visible: (chip.hovered && !remove.hovered || chip.visualFocus) && (chip.invalid || chip.address !== nameText.text)
    }

    Keys.onPressed: (event) => {
        if (fixed)
            return
        const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
        if (isGroup && (enter || event.key === Qt.Key_F2 || event.key === Qt.Key_Menu
                      || event.key === Qt.Key_F10 && event.modifiers === Qt.ShiftModifier))
            menuRequested(true)
        else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter || event.key === Qt.Key_F2)
            editRequested()
        else if (event.key === Qt.Key_Delete || event.key === Qt.Key_Backspace)
            removeRequested()
        else
            return
        event.accepted = true
    }

    Accessible.role: Accessible.ListItem
    Accessible.name: spokenName
    Accessible.description: fixed ? "" : isGroup ? "Enter opens the menu, Delete removes" : "Enter edits, Delete removes"
    Accessible.focusable: true
}
