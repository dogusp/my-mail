import QtQuick
import MyMail

// The top of a picker's second step (DESIGN §3.13): Back and what the step is for.
Item {
    id: header

    property string title

    signal backRequested(bool fromKeyboard)

    implicitWidth: heading.x + heading.implicitWidth
    implicitHeight: back.height

    IconButton {
        id: back

        objectName: "pickerBack"
        x: -Theme.space8
        iconName: "chevron-left"
        text: "Back"
        shortcut: "Esc"
        onClicked: header.backRequested(visualFocus)
    }

    Label {
        id: heading

        objectName: "pickerTitle"
        x: back.x + back.width + Theme.space4
        width: Math.min(implicitWidth, header.width - x)
        anchors.verticalCenter: parent.verticalCenter
        textStyle: Label.Base
        weight: Theme.weightSemiBold
        text: header.title
        elide: Text.ElideRight
        Accessible.role: Accessible.Heading
    }
}
