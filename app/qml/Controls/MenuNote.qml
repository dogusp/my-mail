import QtQuick
import QtQuick.Templates as T
import MyMail

// Words at the foot of a menu that say what its lines do (DESIGN §3.13): 12 `muted`, wrapped, under
// a line of its own. The keys pass over it.
T.Control {
    id: control

    property string text

    focusPolicy: Qt.NoFocus
    implicitWidth: Theme.menuWidth - 2 * Theme.menuPadding
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    leftPadding: Theme.space10
    rightPadding: Theme.space10
    topPadding: Theme.space6
    bottomPadding: Theme.space8

    contentItem: Text {
        text: control.text
        textFormat: Text.PlainText
        font.family: Theme.fontFamily
        font.pixelSize: Theme.textSm
        lineHeightMode: Text.FixedHeight
        lineHeight: Theme.textSmLine
        color: Theme.muted
        wrapMode: Text.Wrap
    }

    Accessible.role: Accessible.StaticText
    Accessible.name: text
}
