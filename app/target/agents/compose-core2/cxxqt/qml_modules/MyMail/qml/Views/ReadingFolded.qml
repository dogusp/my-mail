import QtQuick
import QtQuick.Templates as T
import MyMail

// An older message of a conversation, folded to one line (DESIGN §3.1): avatar, name, the beginning
// of its text and the time. A press, Enter, Space or Right opens it.
T.Button {
    id: folded

    required property string senderName
    required property string initials
    required property bool unread
    required property string preview
    required property string time
    required property string spokenName

    signal unfoldRequested()

    implicitHeight: Math.max(Theme.avatarCard, nameText.implicitHeight) + topPadding + bottomPadding + 2 * Theme.borderWidth
    leftPadding: Theme.space12
    rightPadding: Theme.space12
    topPadding: Theme.space10
    bottomPadding: Theme.space10
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled

    contentItem: Item {
        Avatar {
            id: avatar

            anchors.verticalCenter: parent.verticalCenter
            size: Theme.avatarCard
            textSize: Theme.textXs
            initials: folded.initials
            textColor: folded.unread ? Theme.accent : Theme.muted
        }

        AnyScriptLabel {
            id: nameText

            objectName: "foldedSender"
            anchors.left: avatar.right
            anchors.leftMargin: Theme.space10
            anchors.verticalCenter: parent.verticalCenter
            // A long name leaves half of the line to the message.
            width: Math.min(implicitWidth, Math.round(parent.width / 2))
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Base
            weight: folded.unread ? Theme.weightSemiBold : Theme.weightMedium
            text: folded.senderName
            elide: Text.ElideRight
        }

        AnyScriptLabel {
            objectName: "foldedPreview"
            anchors.left: nameText.right
            anchors.leftMargin: Theme.space10
            anchors.right: timeText.left
            anchors.rightMargin: Theme.space10
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Md
            tone: Label.Muted
            text: folded.preview
            elide: Text.ElideRight
        }

        Label {
            id: timeText

            objectName: "foldedTime"
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Sm
            tone: Label.Muted
            text: folded.time
        }
    }

    background: Rectangle {
        radius: Theme.radiusCard
        color: folded.down ? Theme.press : folded.hovered ? Theme.hover : Theme.none

        FocusRing {
            shown: folded.visualFocus
            targetRadius: Theme.radiusCard
        }
    }

    Keys.onReturnPressed: (event) => { folded.animateClick(); event.accepted = true }
    Keys.onEnterPressed: (event) => { folded.animateClick(); event.accepted = true }
    Keys.onRightPressed: (event) => { folded.unfoldRequested(); event.accepted = true }

    Accessible.role: Accessible.Button
    Accessible.name: spokenName
    Accessible.description: "Open this message"
    Accessible.expandable: true
    Accessible.expanded: false
    Accessible.focusable: true
    Accessible.onPressAction: folded.click()
}
