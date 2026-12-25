import QtQuick
import QtQuick.Templates as T
import MyMail

// Who a message is from (DESIGN §3.1, the reading header): the avatar, the name with the address
// beside it, and "to you · Today 08:05" below. The address is never cut: too long for the line, it
// goes under the name and wraps, because a name alone can say anything. Pressing it opens and
// closes the details. `card` is the smaller form inside a conversation. With `opensPerson` a press asks for the
// small card (§3.38), and the details have an arrow of their own at the end of the row.
T.Button {
    id: sender

    required property string senderName
    required property string address
    required property string initials
    required property string summary
    required property bool unread
    required property bool detailsOpen
    property bool card: false
    property bool opensPerson: false
    // Under which the small card stands.
    readonly property alias place: words

    signal detailsRequested()

    readonly property string bracketed: address.length > 0 ? "<" + address + ">" : ""

    implicitHeight: Math.max(avatar.height, words.implicitHeight)
    padding: 0
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled

    contentItem: Item {
        Avatar {
            id: avatar

            objectName: "senderAvatar"
            anchors.verticalCenter: parent.verticalCenter
            size: sender.card ? Theme.avatarCard : Theme.avatarLg
            initials: sender.initials
            textSize: sender.card ? Theme.textXs : Theme.textBase
            textColor: sender.unread ? Theme.accent : Theme.muted
        }

        Item {
            id: words

            readonly property bool sideBySide: nameText.implicitWidth + Theme.space4 + addressText.implicitWidth <= width

            anchors.left: avatar.right
            anchors.leftMargin: sender.card ? Theme.space10 : Theme.space12
            anchors.right: parent.right
            anchors.rightMargin: arrow.visible ? arrow.width + Theme.space8 : 0
            anchors.verticalCenter: parent.verticalCenter
            implicitHeight: summaryText.y + summaryText.height
            height: implicitHeight

            AnyScriptLabel {
                id: nameText

                objectName: "senderName"
                width: Math.min(implicitWidth, parent.width)
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Base
                weight: Theme.weightSemiBold
                text: sender.senderName
                elide: Text.ElideRight
            }

            Label {
                id: addressText

                objectName: "senderAddress"
                x: words.sideBySide && nameText.text.length > 0 ? nameText.width + Theme.space4 : 0
                y: !words.sideBySide && nameText.text.length > 0 ? nameText.height : 0
                width: words.sideBySide ? implicitWidth : parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Base
                tone: Label.Muted
                text: sender.bracketed
                wrapMode: words.sideBySide ? Text.NoWrap : Text.WrapAnywhere
            }

            AnyScriptLabel {
                id: summaryText

                objectName: "senderSummary"
                y: Math.max(nameText.height, addressText.text.length > 0 ? addressText.y + addressText.height : 0)
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: sender.card ? Label.Sm : Label.Md
                tone: Label.Muted
                text: sender.summary
                wrapMode: Text.Wrap
            }
        }
    }

    IconButton {
        id: arrow

        objectName: "senderDetailsArrow"
        visible: sender.opensPerson
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        iconName: sender.detailsOpen ? "chevron-down" : "chevron-right"
        iconSize: Theme.iconSm
        text: sender.detailsOpen ? "Hide details" : "Show details"
        onClicked: sender.detailsRequested()
        Accessible.expandable: true
        Accessible.expanded: sender.detailsOpen
    }

    background: Item {
        Rectangle {
            objectName: "stateOverlay"
            anchors.fill: parent
            anchors.margins: -Theme.space6
            radius: Theme.radiusControl
            color: sender.down ? Theme.press : sender.hovered ? Theme.hover : Theme.none
        }

        FocusRing {
            anchors.margins: -Theme.space6
            shown: sender.visualFocus
            targetRadius: Theme.radiusControl
        }
    }

    Keys.onReturnPressed: (event) => { sender.animateClick(); event.accepted = true }
    Keys.onEnterPressed: (event) => { sender.animateClick(); event.accepted = true }

    Accessible.role: Accessible.Button
    Accessible.name: [senderName, address, summary].filter(part => part.length > 0).join(", ")
    Accessible.description: opensPerson ? "" : detailsOpen ? "Hide details" : "Show details"
    Accessible.expandable: !opensPerson
    Accessible.expanded: !opensPerson && detailsOpen
    Accessible.focusable: true
    Accessible.onPressAction: sender.click()
}
