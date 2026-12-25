import QtQuick
import MyMail

// One of the two things to do on Import and export (DESIGN §3.43): a sign, what it is in 500, what it does, and its buttons under the words, so
// that they fit at every width.
Rectangle {
    id: box

    required property string glyph
    required property string title
    required property string note
    default property alias buttons: actions.data

    implicitHeight: inside.height + 2 * Theme.space16
    radius: Theme.radiusCard
    color: Theme.window
    border.width: Theme.borderWidth
    border.color: Theme.border

    Icon {
        id: sign

        x: Theme.space18
        y: Theme.space16
        size: Theme.iconLg
        glyph: box.glyph
        color: Theme.muted
    }

    Column {
        id: inside

        x: sign.x + sign.width + Theme.space16
        y: Theme.space16
        width: parent.width - x - Theme.space18
        spacing: Theme.space4

        Label {
            width: parent.width
            textStyle: Label.Base
            weight: Theme.weightMedium
            wrapMode: Text.Wrap
            text: box.title
            Accessible.role: Accessible.Heading
        }
        Label {
            width: parent.width
            textStyle: Label.Note
            tone: Label.Muted
            wrapMode: Text.Wrap
            text: box.note
        }
        Flow {
            id: actions

            width: parent.width
            topPadding: Theme.space8
            spacing: Theme.space8
        }
    }
}
