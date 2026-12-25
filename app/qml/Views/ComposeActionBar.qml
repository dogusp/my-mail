import QtQuick
import MyMail

// The writing window's action bar (DESIGN §3.2): Send, Attach, where the draft is saved, and Discard
// draft; in the reading pane also the way to a window of its own.
Item {
    id: bar

    required property var draft
    // Whether it is encrypted (`DraftProtection`); null where nothing of that is known.
    property var protection: null
    property bool inline: false
    readonly property bool roomy: width >= Theme.composeLabelsMinWidth
    readonly property alias sendButton: send
    readonly property alias encryptButton: encrypt

    signal sendRequested()
    signal popOutRequested()

    // The same room around the buttons when the text is larger.
    implicitHeight: Math.max(Theme.actionBarHeight, leading.implicitHeight + 2 * Theme.space8)

    Row {
        id: leading

        anchors.left: parent.left
        anchors.leftMargin: Theme.space16
        anchors.verticalCenter: parent.verticalCenter
        spacing: Theme.space8

        Button {
            id: send

            objectName: "sendButton"
            variant: Button.Primary
            text: "Send"
            iconName: "send"
            shortcut: "Ctrl+Enter"
            onClicked: bar.sendRequested()
        }

        Kbd {
            objectName: "sendKeys"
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
            objectName: "attachButton"
            anchors.verticalCenter: parent.verticalCenter
            visible: bar.roomy
            iconName: "attachment"
            text: "Attach"
            shortcut: "Ctrl+Shift+A"
            onClicked: bar.draft.attachFiles()
        }

        IconButton {
            objectName: "attachIcon"
            anchors.verticalCenter: parent.verticalCenter
            visible: !bar.roomy
            iconName: "attachment"
            text: "Attach"
            shortcut: "Ctrl+Shift+A"
            onClicked: bar.draft.attachFiles()
        }

        ComposeEncrypt {
            id: encrypt

            objectName: "encrypt"
            anchors.verticalCenter: parent.verticalCenter
            protection: bar.protection
            roomy: bar.roomy
        }
    }

    Icon {
        id: saveIcon

        objectName: "saveIcon"
        anchors.right: saveState.left
        anchors.rightMargin: Theme.space6
        anchors.verticalCenter: parent.verticalCenter
        glyph: ({ "local": "offline", "warning": "warning", "error": "error", "waiting": "clock" })[bar.draft.saveState] ?? ""
        size: Theme.iconSm
        color: bar.draft.saveState === "error" ? Theme.negative
             : bar.draft.saveState === "warning" ? Theme.warning : Theme.muted
    }

    Label {
        id: saveState

        // The long words where they fit.
        readonly property real room: trailing.x - Theme.space8 - leading.x - leading.width - Theme.space16
                                     - (saveIcon.visible ? saveIcon.width + Theme.space6 : 0)

        objectName: "saveState"
        // Nothing is said of a mail that has nothing to save yet: no nameless status for a screen reader.
        visible: bar.draft.saveText.length > 0
        anchors.right: trailing.left
        anchors.rightMargin: Theme.space8
        anchors.verticalCenter: parent.verticalCenter
        width: Math.max(0, Math.min(implicitWidth, room))
        textStyle: Label.Sm
        tone: Label.Muted
        text: long.advanceWidth <= room ? bar.draft.saveText : bar.draft.saveShort
        elide: Text.ElideRight
        Accessible.role: Accessible.StatusBar
        Accessible.name: bar.draft.saveText

        // The window stays after Send or Close: why is said to those who do not see it.
        Connections {
            target: bar.draft

            function onSaveTextChanged() {
                if (bar.draft.saveState === "waiting")
                    saveState.Accessible.announce(bar.draft.saveText)
            }
        }

        TextMetrics {
            id: long

            font: saveState.font
            text: bar.draft.saveText
        }
    }

    Row {
        id: trailing

        anchors.right: parent.right
        anchors.rightMargin: Theme.space12
        anchors.verticalCenter: parent.verticalCenter

        IconButton {
            objectName: "popOutButton"
            visible: bar.inline
            iconName: "open-window"
            text: "Open in its own window"
            onClicked: bar.popOutRequested()
        }

        IconButton {
            objectName: "discardButton"
            iconName: "delete"
            text: "Discard draft"
            shortcut: OwnKeys.mac ? "" : "Ctrl+Shift+D"
            onClicked: bar.draft.discard()
        }
    }
}
