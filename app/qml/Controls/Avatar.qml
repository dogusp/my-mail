import QtQuick
import MyMail

// A round avatar with initials (DESIGN §3.1, §3.10): `avatar` fill, initials 13/600
// (12 in the message list, `textSize`). The
// initials come from the core, which picks them from the display name or the address. Decorative
// for screen readers: the row it sits in says the name.
Rectangle {
    id: avatar

    property string initials
    property int size: Theme.avatarMd
    property color textColor: Theme.textSoft
    property int textSize: Theme.textMd

    implicitWidth: size
    implicitHeight: size
    radius: size / 2
    color: Theme.avatar
    // An outline in a contrast theme (§3.45), which has no colour for it.
    border.width: Theme.contrast ? Theme.borderWidth : 0
    border.color: Theme.borderStrong

    Text {
        anchors.centerIn: parent
        text: avatar.initials
        textFormat: Text.PlainText
        font.family: Theme.fontFamily
        font.pixelSize: avatar.textSize
        font.weight: Theme.weightSemiBold
        color: avatar.textColor
    }

    Accessible.ignored: true
}
