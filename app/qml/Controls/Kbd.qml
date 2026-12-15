import QtQuick
import MyMail

// A keyboard hint, as menus and the search field show them ("Alt+Up"): 11/500 `muted` text in a
// 1 px `border` outline with radius 4. Decorative for screen readers: the control it belongs to
// carries the shortcut in its accessible description.
Rectangle {
    id: kbd

    property string keys

    implicitWidth: label.implicitWidth + 2 * Theme.kbdPaddingHorizontal + 2 * Theme.borderWidth
    implicitHeight: Theme.textXsLine + 2 * Theme.kbdPaddingVertical + 2 * Theme.borderWidth
    radius: Theme.radiusSmall
    color: Theme.none
    border.width: Theme.borderWidth
    border.color: Theme.border
    visible: keys.length > 0

    Text {
        id: label

        anchors.centerIn: parent
        text: kbd.keys
        textFormat: Text.PlainText
        font.family: Theme.fontFamily
        font.pixelSize: Theme.textXs
        font.weight: Theme.weightMedium
        color: kbd.enabled ? Theme.muted : Theme.faint
    }

    Accessible.ignored: true
}
