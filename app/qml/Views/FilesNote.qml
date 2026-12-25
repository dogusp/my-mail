import QtQuick
import MyMail

// A box with something to know about bringing mail in (DESIGN §3.43): its sign, a title in 600 where it has one, the words, and one thing
// to press. The words are the core's (`MailFiles.notes`).
Rectangle {
    id: box

    required property var note
    readonly property bool warns: note.sign === "warning"
    readonly property alias button: action

    signal acted(string id)

    implicitHeight: words.height + 2 * Theme.space10
    radius: Theme.radiusCard
    color: Theme.window
    border.width: Theme.borderWidth
    border.color: Theme.border

    Icon {
        id: sign

        x: Theme.space12
        y: words.y + Math.round((Theme.noteLine - height) / 2)
        glyph: box.note.sign ?? ""
        color: box.warns ? Theme.warning : box.note.sign === "error" ? Theme.negative : Theme.muted
    }

    Column {
        id: words

        x: sign.x + Theme.icon + Theme.space10
        y: Theme.space10
        width: parent.width - x - Theme.space12
        spacing: Theme.space2

        Label {
            objectName: "filesNoteTitle"
            visible: text.length > 0
            width: parent.width
            textStyle: Label.Note
            weight: Theme.weightSemiBold
            text: box.note.title ?? ""
            wrapMode: Text.Wrap
            Accessible.ignored: true
        }
        AnyScriptLabel {
            objectName: "filesNoteText"
            visible: text.length > 0
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Note
            tone: Label.Soft
            text: box.note.text ?? ""
            wrapMode: Text.Wrap
            Accessible.ignored: true
        }
        TextButton {
            id: action

            objectName: "filesNoteAct"
            visible: text.length > 0
            x: -leftPadding
            text: box.note.actText ?? ""
            onClicked: box.acted(box.note.act)
        }
    }

    Accessible.role: Accessible.StaticText
    Accessible.name: [note.title, note.text].filter(part => part).join(" ")
}
