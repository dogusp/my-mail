import QtQuick
import MyMail

// "Encrypt" beside Attach (DESIGN §3.40): one switch that signs too, and the menu under its chevron. It isn't there for an account
// without a key. The core says how the mail goes (`DraftProtection.mode`); this only asks for another way.
FocusScope {
    id: root

    // Null where nothing is known of encryption.
    required property var protection
    // Room for the word beside the lock.
    property bool roomy: true

    readonly property string mode: protection?.mode ?? "none"
    // Whoever signs every message sees nothing of that here: the switch is then for encrypting alone, and off is signed.
    readonly property bool signs: protection?.signs ?? false
    readonly property bool on: mode === "encrypted" || (mode === "signed" && !signs)
    readonly property alias options: menu

    function toggle() {
        if (visible)
            protection.setMode(!on ? "encrypted" : signs ? "signed" : "none")
    }

    visible: protection?.can ?? false
    implicitWidth: box.width
    implicitHeight: Theme.control

    Rectangle {
        id: box

        width: button.width + chevron.width
        height: parent.height
        radius: Theme.radiusControl
        color: root.on ? Theme.selection : Theme.none
        border.width: root.on ? Theme.borderWidth : 0
        border.color: Theme.accent
    }

    ToolbarButton {
        id: button

        objectName: "encryptButton"
        focus: true
        on: root.on
        showText: root.roomy
        // The chevron stands close to the word.
        rightPadding: root.roomy ? Theme.space4 : Theme.space6
        iconName: "lock"
        text: root.on && root.mode === "signed" ? "Sign only" : "Encrypt"
        shortcut: "Ctrl+Shift+Y"
        onClicked: root.toggle()
        Keys.onDownPressed: (event) => {
            if (event.modifiers & Qt.AltModifier)
                menu.openFromKeyboard()
            else
                event.accepted = false
        }

        ToolTip {
            objectName: "encryptToolTip"
            text: button.text + " (" + Session.shownKeys(button.shortcut) + ")"
            visible: !root.roomy && (button.hovered || button.visualFocus)
        }

        Accessible.role: Accessible.CheckBox
        Accessible.checkable: true
        Accessible.checked: root.on
    }

    IconButton {
        id: chevron

        objectName: "encryptMenuButton"
        anchors.left: button.right
        width: Theme.controlSm
        height: parent.height
        iconName: "chevron-down"
        iconSize: Theme.iconSm
        idleColor: root.on ? Theme.text : Theme.muted
        text: "How this message goes"
        onClicked: visualFocus ? menu.openFromKeyboard() : menu.open()

        Accessible.role: Accessible.ButtonMenu
    }

    Menu {
        id: menu

        objectName: "encryptMenu"
        name: "Encrypt"
        y: root.height + Theme.space4
        width: Theme.encryptMenuWidth

        MenuItem {
            objectName: "encryptAndSign"
            text: "Encrypt and sign"
            markable: true
            marked: root.mode === "encrypted"
            onTriggered: root.protection.setMode("encrypted")
        }
        MenuItem {
            objectName: "signOnly"
            text: "Sign only"
            markable: true
            marked: root.mode === "signed"
            onTriggered: root.protection.setMode("signed")
        }
        MenuItem {
            objectName: "encryptNeither"
            text: "Neither"
            markable: true
            marked: root.mode === "none"
            onTriggered: root.protection.setMode("none")
        }

        MenuSeparator {}

        MenuItem {
            objectName: "alwaysEncrypt"
            text: "Always encrypt to these people"
            markable: true
            marked: root.protection?.always ?? false
            enabled: root.protection?.canAlways ?? false
            onTriggered: root.protection.setAlways(!root.protection.always)
        }

        MenuSeparator {}

        MenuItem {
            objectName: "encryptExplained"
            text: "What does encrypting do?"
            onTriggered: explained.openFromKeyboard()
        }
        MenuItem {
            objectName: "encryptSettings"
            text: "Encryption settings…"
            onTriggered: root.protection.act("settings")
        }
    }

    ComposeEncryptHelp {
        id: explained

        objectName: "encryptHelp"
    }
}
