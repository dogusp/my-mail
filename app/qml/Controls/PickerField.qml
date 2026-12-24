import QtQuick
import QtQuick.Templates as T
import MyMail

// The search field of a panel or a sheet (DESIGN §3.13): 32 tall, `window` fill, 1 px `border`,
// radius 6, a 14 px search icon and 14 px text (13 with `small`). It keeps the focus while the
// arrows move in the list below it: the owner hears Up, Down, Page Up, Page Down and Enter as
// ordinary keys, since a one-line field leaves them alone. Plain text only.
T.TextField {
    id: field

    property bool small: false
    // A small × empties it while there is something in it; Esc is the panel's or the dialog's.
    property bool clearable: false

    implicitWidth: Theme.shortcutsFieldWidth
    implicitHeight: Theme.control
    leftPadding: Theme.space10 + Theme.borderWidth + Theme.iconRow + Theme.space8
    rightPadding: clear.visible ? clear.width + Theme.space6 : Theme.space10
    topPadding: 0
    bottomPadding: 0
    verticalAlignment: TextInput.AlignVCenter
    selectByMouse: true
    font.family: Theme.fontFamily
    font.pixelSize: small ? Theme.textMd : Theme.textBase
    color: enabled ? Theme.text : Theme.faint
    selectionColor: Theme.textMarked
    selectedTextColor: Theme.textMarkedOn
    placeholderTextColor: enabled ? Theme.muted : Theme.faint

    Text {
        objectName: "pickerPlaceholder"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: field.leftPadding
        anchors.rightMargin: field.rightPadding
        anchors.verticalCenter: parent.verticalCenter
        visible: field.length === 0 && field.preeditText.length === 0
        text: field.placeholderText
        textFormat: Text.PlainText
        font: field.font
        color: field.placeholderTextColor
        elide: Text.ElideRight
        Accessible.ignored: true
    }

    IconButton {
        id: clear

        objectName: "clearField"
        visible: field.clearable && field.length > 0
        anchors.right: parent.right
        anchors.rightMargin: Theme.space4
        anchors.verticalCenter: parent.verticalCenter
        implicitWidth: Theme.controlSm
        implicitHeight: Theme.controlSm
        focusPolicy: Qt.NoFocus
        iconName: "window-close"
        iconSize: Theme.iconDismiss
        text: "Clear"
        onClicked: {
            field.clear()
            field.textEdited()
        }
    }

    FieldMenu {
        id: fieldMenu

        target: field
    }

    background: Rectangle {
        radius: Theme.radiusControl
        color: field.enabled ? Theme.window : Theme.none
        border.width: Theme.borderWidth
        border.color: Theme.border

        Icon {
            anchors.left: parent.left
            anchors.leftMargin: Theme.space10 + Theme.borderWidth
            anchors.verticalCenter: parent.verticalCenter
            glyph: "search"
            size: Theme.iconRow
            color: field.enabled ? Theme.muted : Theme.faint
        }

        FocusRing {
            shown: field.activeFocus
            targetRadius: Theme.radiusControl
        }
    }

    Accessible.role: Accessible.EditableText
    Accessible.name: placeholderText
    Accessible.searchEdit: true
}
