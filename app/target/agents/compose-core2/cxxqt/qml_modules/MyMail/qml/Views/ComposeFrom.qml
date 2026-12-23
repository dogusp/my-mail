pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Whom a mail is written as, and with which signature (DESIGN §3.2). With one account its name is
// plain text; without a signature there is nothing to choose.
Item {
    id: row

    required property var draft
    readonly property bool several: draft.accountNames.length > 1

    signal signaturesRequested()

    implicitHeight: Theme.headerHeight

    Label {
        id: fromLabel

        x: Theme.space16
        width: Theme.composeLabelWidth
        anchors.verticalCenter: parent.verticalCenter
        textStyle: Label.Md
        tone: Label.Muted
        text: "From"
        Accessible.ignored: true
    }

    readonly property string accountText: draft.accountNames[draft.account] ?? ""

    SelectButton {
        id: account

        objectName: "accountButton"
        visible: row.several
        anchors.left: fromLabel.right
        // Its words line up with the fields'.
        anchors.leftMargin: Theme.space8 - leftPadding
        anchors.verticalCenter: parent.verticalCenter
        width: Math.min(implicitWidth, signature.x - x - Theme.space8)
        flat: true
        open: accounts.visible
        text: row.accountText
        spokenName: "From: " + text
        onClicked: visualFocus ? accounts.openFromKeyboard() : accounts.open()

        Menu {
            id: accounts

            objectName: "accountMenu"
            name: "From"
            y: account.height + Theme.space4
            width: Theme.accountMenuWidth

            Repeater {
                model: row.draft.accountNames

                delegate: MenuItem {
                    id: item

                    required property int index
                    required property string modelData
                    readonly property string address: row.draft.accountAddresses[index] ?? ""

                    text: modelData
                    note: address
                    markable: true
                    marked: index === row.draft.account
                    onTriggered: row.draft.setAccount(index)

                    contentItem: Item {
                        implicitWidth: Theme.accountMenuWidth - 2 * (Theme.menuPadding + Theme.space10)
                        implicitHeight: Math.max(Theme.controlXl, words.height + Theme.space6)

                        Column {
                            id: words

                            anchors.left: mark.right
                            anchors.leftMargin: Theme.space10
                            anchors.right: parent.right
                            anchors.verticalCenter: parent.verticalCenter

                            Label {
                                width: parent.width
                                textStyle: Label.Base
                                text: item.text
                                elide: Text.ElideRight
                                Accessible.ignored: true
                            }
                            Label {
                                width: parent.width
                                textStyle: Label.Sm
                                tone: Label.Muted
                                text: item.address
                                elide: Text.ElideMiddle
                                Accessible.ignored: true
                            }
                        }

                        Icon {
                            id: mark

                            anchors.left: parent.left
                            anchors.verticalCenter: parent.verticalCenter
                            width: Theme.icon
                            glyph: item.marked ? "check" : ""
                            color: Theme.text
                        }
                    }
                }
            }
        }
    }

    Label {
        objectName: "accountText"
        visible: !row.several
        anchors.left: fromLabel.right
        anchors.leftMargin: Theme.space8
        anchors.right: signature.left
        anchors.rightMargin: Theme.space8
        anchors.verticalCenter: parent.verticalCenter
        textStyle: Label.Md
        text: row.accountText
        elide: Text.ElideRight
        Accessible.name: "From: " + text
    }

    SelectButton {
        id: signature

        objectName: "signatureButton"
        visible: row.draft.signatureNames.length > 0
        anchors.right: parent.right
        anchors.rightMargin: Theme.space12
        anchors.verticalCenter: parent.verticalCenter
        width: visible ? Math.min(implicitWidth, row.width / 3) : 0
        flat: true
        open: signatures.visible
        label: "Signature"
        text: row.draft.signatureNames[row.draft.signature] ?? "None"
        onClicked: visualFocus ? signatures.openFromKeyboard() : signatures.open()

        Menu {
            id: signatures

            objectName: "signatureMenu"
            name: "Signature"
            x: signature.width - width
            y: signature.height + Theme.space4

            Repeater {
                model: row.draft.signatureNames

                delegate: MenuItem {
                    required property int index
                    required property string modelData

                    text: modelData
                    markable: true
                    marked: index === row.draft.signature
                    onTriggered: row.draft.setSignature(index)
                }
            }
            MenuItem {
                text: "No signature"
                markable: true
                marked: row.draft.signature < 0
                onTriggered: row.draft.setSignature(-1)
            }
            MenuSeparator {}
            MenuItem {
                text: "Edit signatures…"
                markable: true
                chooses: false
                onTriggered: row.signaturesRequested()
            }
        }
    }
}
