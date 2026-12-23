import QtQuick
import QtQuick.Templates as T
import MyMail

// The heading of a group of menu items ("Sort by"): 12/500 `muted`, lined up with the items'
// check marks. The keys pass over it. (Not a T.MenuSeparator: Qt hides one that starts a menu.)
T.Control {
    id: control

    property string text

    focusPolicy: Qt.NoFocus
    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: implicitContentHeight + topPadding + bottomPadding

    leftPadding: Theme.space10
    rightPadding: Theme.space10
    topPadding: Theme.space6
    bottomPadding: Theme.space4

    contentItem: Text {
        text: control.text
        textFormat: Text.PlainText
        font.family: Theme.fontFamily
        font.pixelSize: Theme.textSm
        font.weight: Theme.weightMedium
        lineHeightMode: Text.FixedHeight
        lineHeight: Theme.textSmLine
        color: Theme.muted
    }

    Accessible.role: Accessible.StaticText
    Accessible.name: text
}
