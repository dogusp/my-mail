import QtQuick
import MyMail

// What stands for the events without room (DESIGN §3.27): "+2" among the hours, outlined, "2 more" over them and "+3 more" in a
// month. It opens the list of the day.
Item {
    id: more

    required property var piece
    property bool framed: false
    property bool listFocused: false

    signal pressed()

    implicitWidth: label.implicitWidth + 2 * Theme.space4

    Rectangle {
        anchors.fill: parent
        radius: Theme.eventRadius
        color: more.framed ? Theme.pane : Theme.none
        border.width: more.framed ? Theme.borderWidth : 0
        border.color: Theme.border

        Rectangle {
            anchors.fill: parent
            radius: parent.radius
            visible: press.containsMouse
            color: press.pressed ? Theme.press : Theme.hover
        }
    }

    Text {
        id: label

        objectName: "moreWords"
        anchors.verticalCenter: parent.verticalCenter
        x: more.framed ? Math.round((parent.width - width) / 2) : Theme.space4
        text: more.piece.moreText
        textFormat: Text.PlainText
        font.family: Theme.fontFamily
        font.pixelSize: Theme.textSm
        font.weight: Theme.weightMedium
        color: Theme.accent
        Accessible.ignored: true
    }

    FocusRing {
        shown: more.piece.current
        inside: true
        targetRadius: Theme.eventRadius
    }

    MouseArea {
        id: press

        anchors.fill: parent
        hoverEnabled: true
        onClicked: more.pressed()
    }

    Accessible.role: Accessible.Button
    Accessible.name: piece.spokenName
    Accessible.focusable: true
    Accessible.focused: piece.current && listFocused
    Accessible.onPressAction: more.pressed()
}
