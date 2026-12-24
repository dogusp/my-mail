import QtQuick
import MyMail

// The subject of the message that is read (DESIGN §3.1): a title that wraps, with the words that were
// searched for marked behind it (§3.16). A TextEdit, because only that says where its letters are; it
// can be selected and copied like the text under it.
Item {
    id: heading

    required property string text
    property string marks
    readonly property int textFormat: content.textFormat

    implicitHeight: content.implicitHeight

    function applyStyle() {
        BodyText.styleTitle(content.textDocument, Theme.titleLgLine)
        bands.layout += 1
    }

    readonly property var styleInputs: [text, Theme.titleLgLine]

    onStyleInputsChanged: Qt.callLater(applyStyle)
    Component.onCompleted: applyStyle()

    MarkBands {
        id: bands

        target: content
        marks: heading.marks
    }

    TextEdit {
        id: content

        width: parent.width
        text: heading.text
        textFormat: Text.PlainText
        readOnly: true
        selectByMouse: true
        wrapMode: TextEdit.Wrap
        color: Theme.text
        selectionColor: Theme.textMarked
        selectedTextColor: Theme.textMarkedOn
        font.family: Theme.fontFamily
        font.pixelSize: Theme.titleLg
        font.weight: Theme.weightSemiBold

        Accessible.role: Accessible.Heading
        Accessible.name: heading.text
    }
}
