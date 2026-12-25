import QtQuick
import MyMail

// Says that several invitations came in one mail, which have no card and are among its files (DESIGN §3.1). The words are the
// core's bridge's; there is nothing to press.
Rectangle {
    id: bar

    required property string text

    implicitHeight: words.height + 2 * Theme.space4
    radius: Theme.radiusControl
    color: Theme.selectionInactive

    Icon {
        x: Theme.space12
        y: words.y + Math.round((Theme.control - height) / 2)
        glyph: "calendar"
        color: Theme.textSoft
    }

    Label {
        id: words

        objectName: "invitationsText"
        x: Theme.space12 + Theme.icon + Theme.space10
        y: Theme.space4
        width: bar.width - x - Theme.space12
        height: Math.max(Theme.control, implicitHeight)
        wrapMode: Text.Wrap
        textStyle: Label.Md
        tone: Label.Soft
        text: bar.text
    }

    Accessible.role: Accessible.AlertMessage
    Accessible.name: bar.text
}
