import QtQuick
import QtQuick.Templates as T
import MyMail

// A menu row (DESIGN §3.10): 32 tall, padding 0 10, radius 6, 14 `text`, with the keys as a `kbd`
// on the right. A `destructive` item ("Remove from my-mail") is `negative`, `negativeHover` under
// the pointer. Highlighted (pointer or keyboard) it gets the `hover` overlay; keyboard focus adds
// the ring inside the row. `markable` items (one of several, or on and off) keep a column for a
// check mark at the leading edge, drawn when `marked`. Disabled, its name and keys are `faint` and
// it has no overlay.
T.MenuItem {
    id: control

    property string shortcut
    // The picture before the words (the main menu's entries have one), 16 px `muted`.
    property string iconName
    // Words at the far edge that say more ("Wed 08:00" beside "Tomorrow"): 12 `muted`.
    property string note
    property bool destructive: false
    // The owner of the state sets `marked`; triggering the item only reports it.
    property bool markable: false
    property bool marked: false
    // It can be marked: one that only does something keeps the column so its words line up.
    property bool chooses: markable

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
        implicitWidth: label.anchors.leftMargin + label.implicitWidth
                       + (keys.visible ? control.spacing + keys.implicitWidth : 0)
                       + (noteText.visible ? control.spacing + noteText.implicitWidth : 0)
        implicitHeight: Theme.menuRowHeight

        Text {
            id: label

            anchors.left: parent.left
            anchors.leftMargin: control.iconName.length > 0 ? Theme.icon + Theme.space10
                              : control.markable ? Theme.icon + Theme.space8 : 0
            anchors.right: noteText.visible ? noteText.left : keys.visible ? keys.left : parent.right
            anchors.rightMargin: noteText.visible || keys.visible ? control.spacing : 0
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

        Text {
            id: noteText

            objectName: "itemNote"
            visible: text.length > 0
            anchors.right: keys.visible ? keys.left : parent.right
            anchors.rightMargin: keys.visible ? control.spacing : 0
            anchors.verticalCenter: parent.verticalCenter
            text: control.note
            textFormat: Text.PlainText
            font.family: Theme.fontFamily
            font.pixelSize: Theme.textSm
            color: control.enabled ? Theme.muted : Theme.faint
        }

        Icon {
            objectName: "itemIcon"
            anchors.left: parent.left
            anchors.verticalCenter: parent.verticalCenter
            glyph: control.iconName
            color: control.enabled ? Theme.muted : Theme.faint
        }

        Icon {
            objectName: "mark"
            anchors.left: parent.left
            anchors.verticalCenter: parent.verticalCenter
            glyph: control.markable && control.marked ? "check" : ""
            color: control.labelColor
        }
    }

    background: Rectangle {
        implicitWidth: Theme.menuWidth - 2 * Theme.menuPadding
        implicitHeight: Theme.menuRowHeight
        radius: Theme.radiusControl
        color: control.enabled && control.down ? Theme.press
             : control.enabled && control.highlighted ? Theme.hover
             : Theme.none
        // A contrast theme has no colour between its ground and what is chosen.
        border.width: Theme.contrast && control.enabled && control.highlighted ? Theme.borderWidth : 0
        border.color: Theme.text

        FocusRing {
            shown: control.visualFocus
            inside: true
            targetRadius: Theme.radiusControl
        }
    }

    // One that fades away after a choice takes no second one.
    MouseArea {
        parent: control
        anchors.fill: parent
        enabled: (control.menu as Menu)?.keeper.leaving ?? false
        visible: enabled
    }

    // The keyboard is back where it was before the line does what it says.
    onTriggered: (menu as Menu)?.keeper.leave()

    // A letter jumps to the next item starting with it (Menu.jumpTo).
    Keys.onPressed: (event) => {
        const menu = control.menu as Menu
        if (menu && event.text.length === 1 && event.text.trim().length === 1
                && !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier)))
            event.accepted = menu.jumpTo(event.text)
    }

    readonly property SpokenCheck spokenCheck: SpokenCheck {
        button: control
        checkable: control.chooses
        on: control.marked
    }

    Accessible.role: Accessible.MenuItem
    Accessible.name: note.length > 0 ? text + ", " + note : text
    Accessible.description: shortcut.length > 0 ? "Shortcut: " + Session.shownKeys(shortcut) : ""
}
