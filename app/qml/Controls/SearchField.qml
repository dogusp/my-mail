import QtQuick
import QtQuick.Templates as T
import MyMail

// The search field of the header (DESIGN §3.1): 30 tall, `pane` fill, 1 px `border`, radius 6, a
// 14 px search icon, 13 px text, a `muted` placeholder and its keys as a `kbd` that goes once
// there is text. Disabled, it drops its fill and turns `faint` (§2.1). Plain text only.
T.TextField {
    id: field

    // The keys that focus it, as the user reads them ("Ctrl E").
    property string keys

    implicitWidth: Theme.searchWidth
    implicitHeight: Theme.controlMd
    leftPadding: Theme.space10 + Theme.borderWidth + Theme.iconRow + Theme.space8
    rightPadding: Theme.space8 + Theme.borderWidth + (hint.visible ? hint.width + Theme.space8 : 0)
    topPadding: 0
    bottomPadding: 0
    verticalAlignment: TextInput.AlignVCenter
    selectByMouse: true
    font.family: Theme.fontFamily
    font.pixelSize: Theme.textMd
    color: enabled ? Theme.text : Theme.faint
    selectionColor: Theme.textMarked
    selectedTextColor: Theme.textMarkedOn
    placeholderTextColor: enabled ? Theme.muted : Theme.faint

    // The template draws no placeholder of its own.
    Text {
        objectName: "searchPlaceholder"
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

    FieldMenu {
        id: fieldMenu

        target: field
    }

    background: Rectangle {
        radius: Theme.radiusControl
        color: field.enabled ? Theme.pane : Theme.none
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

        Kbd {
            id: hint

            anchors.right: parent.right
            anchors.rightMargin: Theme.space8 + Theme.borderWidth
            anchors.verticalCenter: parent.verticalCenter
            keys: field.length === 0 ? field.keys : ""
            enabled: field.enabled
        }

        FocusRing {
            shown: field.activeFocus
            targetRadius: Theme.radiusControl
        }
    }

    Accessible.role: Accessible.EditableText
    Accessible.name: placeholderText
    Accessible.description: keys.length > 0 ? "Shortcut: " + Session.shownKeys(keys) : ""
    Accessible.searchEdit: true
}
