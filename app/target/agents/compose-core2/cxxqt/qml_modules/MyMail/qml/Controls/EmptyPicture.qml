import QtQuick
import MyMail

// What stands in a pane that has nothing to show (DESIGN §3.15, §3.16): a 32 px picture, a headline
// (15/500), a `muted` line under it and, when something can be done, a button. Centred a little
// above the middle; when there is no room for that it starts at the top.
Item {
    id: empty

    property string glyph
    property string title
    property string note
    property string action
    property string actionIcon
    property int actionSize: Button.Regular

    signal acted()

    // Whether the keyboard has something to stand on here.
    readonly property alias button: actionButton

    Column {
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.space32
        anchors.rightMargin: Theme.space32
        y: Math.max(0, Math.round((parent.height - Theme.emptyStateLift - height) / 2))
        spacing: Theme.space4

        Icon {
            objectName: "emptyPicture"
            anchors.horizontalCenter: parent.horizontalCenter
            glyph: empty.glyph
            size: Theme.iconEmpty
        }

        AnyScriptLabel {
            objectName: "emptyPictureTitle"
            visible: text.length > 0
            width: parent.width
            topPadding: Theme.space8
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            textStyle: Label.Lg
            weight: Theme.weightMedium
            text: empty.title
            Accessible.role: Accessible.Heading
        }

        Label {
            objectName: "emptyPictureNote"
            visible: text.length > 0
            width: parent.width
            bottomPadding: actionButton.visible ? Theme.space12 : 0
            horizontalAlignment: Text.AlignHCenter
            wrapMode: Text.Wrap
            textStyle: Label.Md
            tone: Label.Muted
            text: empty.note
        }

        Button {
            id: actionButton

            objectName: "emptyPictureAction"
            anchors.horizontalCenter: parent.horizontalCenter
            visible: empty.action.length > 0
            size: empty.actionSize
            iconName: empty.actionIcon
            text: empty.action
            onClicked: empty.acted()
        }
    }
}
