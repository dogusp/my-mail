import QtQuick
import QtQuick.Templates as T
import MyMail

// A file of an event (DESIGN §3.28), as a card: its name, how large it is, and a button that saves it. A click or Enter on the card
// opens it, after the checks every attachment has; nothing opens by itself.
T.Button {
    id: card

    required property string name
    required property string note

    signal opened()
    signal saved()

    implicitWidth: Theme.scaled(Theme.composeAttachmentMinWidth)
    implicitHeight: Theme.controlXl + Theme.space8
    focusPolicy: Qt.TabFocus
    hoverEnabled: true
    text: name
    onClicked: opened()
    Keys.onReturnPressed: opened()
    Keys.onEnterPressed: opened()

    background: Rectangle {
        radius: Theme.radiusControl
        color: card.down ? Theme.press : card.hovered ? Theme.hover : Theme.none
        border.width: Theme.borderWidth
        border.color: Theme.border

        FocusRing {
            shown: card.visualFocus
        }
    }
    contentItem: Item {
        Icon {
            id: picture

            x: Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            glyph: "file"
        }
        Column {
            anchors.left: picture.right
            anchors.leftMargin: Theme.space10
            anchors.right: save.left
            anchors.verticalCenter: parent.verticalCenter

            AnyScriptLabel {
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Md
                text: card.name
                elide: Text.ElideMiddle
                maximumLineCount: 1
                Accessible.ignored: true
            }
            Label {
                width: parent.width
                textStyle: Label.Sm
                tone: Label.Muted
                text: card.note
                elide: Text.ElideRight
                Accessible.ignored: true
            }
        }
        IconButton {
            id: save

            objectName: "saveFile"
            anchors.right: parent.right
            anchors.rightMargin: Theme.space6
            anchors.verticalCenter: parent.verticalCenter
            iconName: "save"
            text: "Save " + card.name
            onClicked: card.saved()
        }
    }

    Accessible.role: Accessible.Button
    Accessible.name: name + ", " + note
    Accessible.onPressAction: opened()
}
