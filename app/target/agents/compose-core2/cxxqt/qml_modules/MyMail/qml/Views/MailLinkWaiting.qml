import QtQuick
import MyMail

// On the first start, when a link to an address was what started my-mail (DESIGN §3.23): it is not lost, it
// opens when there is an account. `text` is the core's sentence with the address of the link: plain text.
Rectangle {
    id: waiting

    property string text

    visible: text.length > 0
    implicitHeight: Math.max(pencil.height, words.implicitHeight) + 2 * Theme.space10
    radius: Theme.radiusControl
    color: Theme.selectionInactive

    onVisibleChanged: if (visible) Accessible.announce(text)

    Icon {
        id: pencil

        x: Theme.space12
        y: Theme.space10 + Math.round((Theme.textMdLine - height) / 2)
        glyph: "pencil"
        size: Theme.iconRow
        color: Theme.muted
    }

    Label {
        id: words

        objectName: "waitingText"
        x: pencil.x + pencil.width + Theme.space10
        y: Theme.space10
        width: parent.width - x - Theme.space12
        tone: Label.Soft
        // An address has no space to break at.
        wrapMode: Text.Wrap
        text: waiting.text
    }

    Accessible.role: Accessible.StatusBar
    Accessible.name: text
}
