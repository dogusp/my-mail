import QtQuick
import MyMail

// Something the user should know inside a step of a dialog (DESIGN §3.41): a sign, a bold title where there is one, and the
// words, in a 1 px `border` box with radius 8.
Rectangle {
    id: note

    property string glyph: "info"
    property color inkColor: Theme.muted
    property string title
    required property string text

    implicitHeight: words.implicitHeight + 2 * Theme.space12
    radius: Theme.radiusCard
    color: Theme.none
    border.width: Theme.borderWidth
    border.color: Theme.border

    Icon {
        x: Theme.space14
        y: Theme.space12 + Math.round((Theme.paragraphLine - height) / 2)
        glyph: note.glyph
        color: note.inkColor
    }

    Column {
        id: words

        x: Theme.space14 + Theme.icon + Theme.space12
        y: Theme.space12
        width: parent.width - x - Theme.space14

        Label {
            width: parent.width
            visible: text.length > 0
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Base
            weight: Theme.weightSemiBold
            wrapMode: Text.Wrap
            text: note.title
            Accessible.ignored: true
        }

        Label {
            objectName: "boxedNoteText"
            width: parent.width
            visible: text.length > 0
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Paragraph
            tone: Label.Soft
            wrapMode: Text.Wrap
            text: note.text
            Accessible.ignored: true
        }
    }

    Accessible.role: Accessible.StaticText
    Accessible.name: title.length > 0 ? title + ". " + text : text
}
