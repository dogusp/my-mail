import QtQuick
import MyMail

// The title area of a message's and of a draft's window (DESIGN §3.2, §3.26): the subject in the middle, the window's buttons,
// and a line under it. Its empty space drags the window.
Item {
    id: header

    required property var hostWindow
    property string closeText: "Close"

    visible: Session.ownTitleBar
    implicitHeight: Theme.titleArea

    WindowDragArea {
        anchors.fill: parent
        hostWindow: header.hostWindow
        onDoubleTapped: buttons.toggleMaximized()
    }

    AnyScriptLabel {
        // As far from both ends, which keeps it in the middle.
        readonly property real side: Math.max(Theme.titleButtonsZone, buttons.width) + Theme.space12

        objectName: "windowTitle"
        anchors.fill: parent
        anchors.leftMargin: side
        anchors.rightMargin: side
        horizontalAlignment: Text.AlignHCenter
        textStyle: Label.Md
        tone: Label.Soft
        text: header.hostWindow.title
        elide: Text.ElideRight
        Accessible.role: Accessible.TitleBar
    }

    WindowButtons {
        id: buttons

        hostWindow: header.hostWindow
        closeText: header.closeText
    }

    Rectangle {
        width: parent.width
        height: Theme.borderWidth
        anchors.bottom: parent.bottom
        color: Theme.border
    }
}
