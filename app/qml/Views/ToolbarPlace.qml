import QtQuick
import MyMail

// Beside the arrow back of a message that stands in the list's place (DESIGN §3.1): the name of what one goes
// back to, and a line before the message's own buttons. Without a name there is none.
Item {
    id: root

    required property string text
    // For the name, before the other buttons need another line.
    required property real room

    visible: text.length > 0
    implicitWidth: Theme.space4 + name.width + line.width + 2 * Theme.space8
    implicitHeight: Theme.control

    AnyScriptLabel {
        id: name

        objectName: "placeName"
        anchors.verticalCenter: parent.verticalCenter
        x: Theme.space4
        width: Math.min(Math.ceil(implicitWidth), Theme.scaled(Theme.headerTitleWidth),
                        Math.max(Theme.space32, root.room - Theme.space4 - line.width - 2 * Theme.space8))
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Md
        tone: Label.Soft
        text: root.text
        elide: Text.ElideRight
    }

    Rectangle {
        id: line

        anchors.right: parent.right
        anchors.rightMargin: Theme.space8
        anchors.verticalCenter: parent.verticalCenter
        width: Theme.borderWidth
        height: Theme.space18
        color: Theme.border
    }
}
