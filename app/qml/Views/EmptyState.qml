import QtQuick
import MyMail

// What an empty list says (DESIGN §3.1, "States"): a 32 px picture, a headline (15/500) and, when
// there is one, a muted line (13) or something to do: "Show all" as a text button, "3 new in
// Other" as a link. The core decides which and writes the words; this draws them, centred a
// little above the middle.
Item {
    id: empty

    // "inbox", "folder", "filter" or "focused": which picture, and how the action looks.
    required property string kind
    required property string title
    required property string note
    required property string action

    signal acted()

    Column {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.space32
        anchors.rightMargin: Theme.space32
        // Centred in what is left above the lift; a list too short for that keeps its top.
        y: Math.max(0, Math.round((parent.height - Theme.emptyStateLift - height) / 2))
        spacing: Theme.space8

        Icon {
            objectName: "emptyIcon"
            anchors.horizontalCenter: parent.horizontalCenter
            glyph: empty.kind === "folder" ? "empty-folder"
                 : empty.kind === "filter" ? "empty-filter" : "empty-inbox"
            size: Theme.iconEmpty
            color: Theme.muted
        }

        Label {
            objectName: "emptyTitle"
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            textStyle: Label.Lg
            weight: Theme.weightMedium
            text: empty.title
        }

        Label {
            objectName: "emptyNote"
            visible: text.length > 0
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            textStyle: Label.Note
            tone: Label.Muted
            text: empty.note
        }

        LinkButton {
            objectName: "emptyLink"
            anchors.horizontalCenter: parent.horizontalCenter
            visible: empty.action.length > 0 && empty.kind === "focused"
            text: empty.action
            onClicked: empty.acted()
        }

        TextButton {
            objectName: "emptyButton"
            anchors.horizontalCenter: parent.horizontalCenter
            visible: empty.action.length > 0 && empty.kind !== "focused"
            text: empty.action
            onClicked: empty.acted()
        }
    }
}
