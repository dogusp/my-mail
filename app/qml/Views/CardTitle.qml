import QtQuick
import QtQuick.Layouts
import MyMail

// The title of a card with its status circle (DESIGN §3.3): a 36 px circle with an 18 px glyph, 12 px gap,
// then the title in `title` (20/600). Without a glyph the title stands alone.
RowLayout {
    id: titleRow

    property string glyph
    property string title
    readonly property var glyphColours: ({
        "warning": Theme.warning, "lock": Theme.warning, "error": Theme.negative,
        "info": Theme.muted, "offline": Theme.muted, "check": Theme.positive
    })

    Layout.fillWidth: true
    spacing: Theme.space12

    Rectangle {
        objectName: "statusCircle"
        Layout.alignment: Qt.AlignTop
        visible: titleRow.glyph.length > 0
        implicitWidth: Theme.avatarMd
        implicitHeight: Theme.avatarMd
        radius: width / 2
        color: Theme.avatar
        border.width: Theme.contrast ? Theme.borderWidth : 0
        border.color: Theme.borderStrong

        Icon {
            anchors.centerIn: parent
            glyph: titleRow.glyph
            size: Theme.iconLg
            color: titleRow.glyphColours[titleRow.glyph] ?? Theme.muted
        }
    }

    Label {
        objectName: "titleText"
        Layout.fillWidth: true
        Layout.alignment: Qt.AlignVCenter
        textStyle: Label.Title
        text: titleRow.title
        wrapMode: Text.Wrap
        Accessible.role: Accessible.Heading
    }
}
