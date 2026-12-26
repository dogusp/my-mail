import QtQuick
import MyMail

// The bar over the form (DESIGN §3.29): Send with people, Save without; Attach, Private; where it is kept, and Discard.
Item {
    id: bar

    required property var form
    // Whether files can be put into it.
    property bool attaches: true
    readonly property bool roomy: width >= Theme.composeLabelsMinWidth

    signal sendRequested()
    signal discardRequested()

    implicitHeight: Math.max(Theme.actionBarHeight, leading.implicitHeight + 2 * Theme.space8)

    Row {
        id: leading

        x: Theme.space16
        anchors.verticalCenter: parent.verticalCenter
        spacing: Theme.space8

        Button {
            objectName: "formSend"
            variant: Button.Primary
            text: bar.form.actText
            iconName: bar.form.sends ? "send" : ""
            shortcut: "Ctrl+Enter"
            enabled: bar.form.canSend
            onClicked: bar.sendRequested()
            // Where its words have no room they are here.
            Accessible.description: bar.roomy ? "" : bar.form.keptText

            ToolTip {
                visible: !bar.roomy && text.length > 0 && ((parent as Button).hovered || (parent as Button).visualFocus)
                text: bar.form.keptText
            }
        }
        Kbd {
            anchors.verticalCenter: parent.verticalCenter
            keys: bar.roomy ? "Ctrl Enter" : ""
        }
        Rectangle {
            anchors.verticalCenter: parent.verticalCenter
            width: Theme.borderWidth
            height: Theme.toolbarSeparator
            color: Theme.border
        }
        ToolbarButton {
            objectName: "formAttach"
            visible: bar.attaches
            anchors.verticalCenter: parent.verticalCenter
            iconName: "attachment"
            text: "Attach"
            shortcut: "Ctrl+Shift+A"
            enabled: !bar.form.held
            onClicked: bar.form.attachFiles()
        }
        ToolbarButton {
            id: secret

            objectName: "formPrivate"
            anchors.verticalCenter: parent.verticalCenter
            iconName: "lock"
            text: "Private"
            enabled: !bar.form.held && bar.form.canBePrivate
            onClicked: bar.form.setPrivate(!bar.form.isPrivate)
            Accessible.checkable: true
            Accessible.checked: bar.form.isPrivate

            // It is on.
            Rectangle {
                objectName: "privateOn"
                z: -1
                anchors.fill: parent
                visible: bar.form.isPrivate
                radius: Theme.radiusControl
                color: Theme.selection
                border.width: Theme.borderWidth
                border.color: Theme.accent
            }
        }
    }

    Icon {
        objectName: "formWaits"
        visible: kept.visible && bar.form.waits
        anchors.right: kept.left
        anchors.rightMargin: Theme.space6
        anchors.verticalCenter: parent.verticalCenter
        glyph: "clock"
        size: Theme.iconSm
        color: Theme.muted
    }
    Label {
        id: kept

        readonly property real marked: bar.form.waits ? Theme.iconSm + Theme.space6 : 0

        objectName: "formKept"
        visible: bar.roomy && text.length > 0
        anchors.right: discard.left
        anchors.rightMargin: Theme.space8
        anchors.verticalCenter: parent.verticalCenter
        width: Math.max(0, Math.min(implicitWidth, discard.x - leading.x - leading.width - Theme.space24 - marked))
        textStyle: Label.Sm
        tone: Label.Muted
        text: bar.form.keptText
        elide: Text.ElideRight
    }
    IconButton {
        id: discard

        objectName: "formDiscard"
        anchors.right: parent.right
        anchors.rightMargin: Theme.space12
        anchors.verticalCenter: parent.verticalCenter
        iconName: "delete"
        text: "Discard"
        shortcut: "Ctrl+Shift+D"
        enabled: bar.form.canDiscard
        onClicked: bar.discardRequested()
        // Off, it says why, as the words beside it do.
        Accessible.description: enabled ? "Shortcut: " + Session.shownKeys(shortcut) : bar.form.keptText
    }
}
