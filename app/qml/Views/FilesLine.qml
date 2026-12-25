import QtQuick
import MyMail

// One thing with its sign in a step of import and export (DESIGN §3.43): where something goes, or how it ended, with `more` in smaller words below.
Item {
    id: line

    required property string sign
    required property string text
    property string more

    implicitHeight: words.height

    Icon {
        id: glyph

        y: Math.round((Theme.paragraphLine - height) / 2)
        glyph: line.sign
        color: line.sign === "warning" ? Theme.warning : line.sign === "check" ? Theme.positive : Theme.muted
    }
    Column {
        id: words

        x: glyph.width + Theme.space10
        width: parent.width - x

        AnyScriptLabel {
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Paragraph
            tone: Label.Soft
            wrapMode: Text.Wrap
            text: line.text
            Accessible.ignored: true
        }
        Label {
            width: parent.width
            visible: text.length > 0
            textStyle: Label.Note
            tone: Label.Muted
            wrapMode: Text.Wrap
            text: line.more
            Accessible.ignored: true
        }
    }

    Accessible.role: Accessible.StaticText
    Accessible.name: [text, more].filter(part => part.length > 0).join(" ")
}
