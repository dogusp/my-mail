import QtQuick
import MyMail

// Under a conversation, once, when some of it is not on this computer and there is no connection
// (DESIGN §3.25): "12 of them aren't on this computer yet. They load when you're back online."
Item {
    id: missing

    property string text

    visible: text.length > 0
    implicitHeight: words.implicitHeight

    Icon {
        y: Math.round((Theme.textMdLine - height) / 2)
        glyph: "offline"
        size: Theme.iconRow
        color: Theme.muted
    }

    Label {
        id: words

        objectName: "missingText"
        x: Theme.iconRow + Theme.space8
        width: parent.width - x
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: missing.text
    }
}
