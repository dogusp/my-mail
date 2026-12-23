import QtQuick
import MyMail

// The heading of a group of settings (DESIGN §3.9): 14/600, and a line that explains the group.
Column {
    id: heading

    required property string text
    property string note
    // Above it: more between two groups than under the title.
    property int gap: Theme.space12

    width: parent ? parent.width : implicitWidth
    topPadding: gap
    bottomPadding: note.length > 0 ? Theme.space4 : 0

    Label {
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Base
        weight: Theme.weightSemiBold
        wrapMode: Text.Wrap
        text: heading.text
        Accessible.role: Accessible.Heading
    }

    Label {
        visible: text.length > 0
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: heading.note
    }
}
