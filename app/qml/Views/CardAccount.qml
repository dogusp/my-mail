import QtQuick
import QtQuick.Layouts
import MyMail

// The account a card is about (DESIGN §3.3, state 5): its 32 px avatar, its name, and its address with its kind.
Rectangle {
    id: box

    required property string initials
    required property string name
    required property string line

    implicitWidth: Theme.signInCardWidth
    implicitHeight: row.implicitHeight + 2 * Theme.roomyBoxPaddingVertical
    radius: Theme.radiusCard
    color: Theme.window
    border.width: Theme.borderWidth
    border.color: Theme.border

    RowLayout {
        id: row

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.verticalCenter: parent.verticalCenter
        anchors.leftMargin: Theme.roomyBoxPaddingHorizontal
        anchors.rightMargin: Theme.roomyBoxPaddingHorizontal
        spacing: Theme.space10

        Avatar {
            size: Theme.avatarSm
            initials: box.initials
        }

        Column {
            Layout.fillWidth: true

            Label {
                width: parent.width
                textStyle: Label.Paragraph
                weight: Theme.weightMedium
                text: box.name
                elide: Text.ElideRight
            }

            Label {
                width: parent.width
                textStyle: Label.Md
                tone: Label.Muted
                text: box.line
                elide: Text.ElideRight
            }
        }
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: name + ", " + line
}
