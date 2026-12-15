import QtQuick
import QtQuick.Templates as T
import MyMail

// A menu row (DESIGN §3.10): 32 tall, padding 0 10, radius 6, 14 `text`, with the keys as a `kbd`
// on the right. A `destructive` item ("Remove from my-mail") is `negative`, `negativeHover` under
// the pointer. Highlighted (pointer or keyboard) it gets the `hover` overlay; keyboard focus adds
// the ring inside the row. Disabled, its name and keys are `faint` and it has no overlay.
T.MenuItem {
    id: control

    property string shortcut
    property bool destructive: false

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)

    leftPadding: Theme.space10
    rightPadding: Theme.space10
    topPadding: 0
    bottomPadding: 0
    spacing: Theme.space12
    hoverEnabled: enabled

    font.family: Theme.fontFamily
    font.pixelSize: Theme.textBase

    readonly property color labelColor: !enabled ? Theme.faint
                                      : destructive ? (highlighted ? Theme.negativeHover : Theme.negative)
                                      : Theme.text

    contentItem: Item {
        implicitWidth: label.implicitWidth + (keys.visible ? control.spacing + keys.implicitWidth : 0)
        implicitHeight: Theme.menuRowHeight

        Text {
            id: label

            anchors.left: parent.left
            anchors.right: keys.visible ? keys.left : parent.right
            anchors.rightMargin: keys.visible ? control.spacing : 0
            anchors.verticalCenter: parent.verticalCenter
            text: control.text
            textFormat: Text.PlainText
            font: control.font
            color: control.labelColor
            elide: Text.ElideRight
        }

        Kbd {
            id: keys

            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            keys: control.shortcut
            enabled: control.enabled
        }
    }

    background: Rectangle {
        implicitWidth: Theme.menuWidth - 2 * Theme.menuPadding
        implicitHeight: Theme.menuRowHeight
        radius: Theme.radiusControl
        color: control.enabled && control.down ? Theme.press
             : control.enabled && control.highlighted ? Theme.hover
             : Theme.none

        FocusRing {
            shown: control.visualFocus
            inside: true
            targetRadius: Theme.radiusControl
        }
    }

    // A letter jumps to the next item starting with it (Menu.jumpTo).
    Keys.onPressed: (event) => {
        const menu = control.menu as Menu
        if (menu && event.text.length === 1 && event.text.trim().length === 1
                && !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier)))
            event.accepted = menu.jumpTo(event.text)
    }

    Accessible.role: Accessible.MenuItem
    Accessible.name: text
    Accessible.description: shortcut.length > 0 ? "Shortcut: " + shortcut : ""
}
