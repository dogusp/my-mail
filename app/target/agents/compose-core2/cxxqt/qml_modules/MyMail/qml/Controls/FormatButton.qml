import QtQuick
import MyMail

// A button of the formatting bar that can be on (DESIGN §3.2): then it has the `selection` fill, a 1 px
// `accent` outline and `text` ink. The owner of the state sets `on`; a press only reports.
IconButton {
    id: control

    property bool on: false
    // It can be on: one that only does something says nothing of the kind.
    property bool switches: true
    // Its panel is open: it looks pressed.
    property bool open: false

    idleColor: on || open ? Theme.text : Theme.muted

    background: Rectangle {
        implicitWidth: Theme.control
        implicitHeight: Theme.control
        radius: Theme.radiusControl
        color: control.on ? (control.enabled ? Theme.selection : Theme.selectionInactive)
             : !control.enabled ? Theme.none
             : control.down || control.open ? Theme.press : control.hovered ? Theme.hover : Theme.none
        border.width: control.on && control.enabled ? Theme.borderWidth : 0
        border.color: Theme.accent

        FocusRing {
            shown: control.visualFocus
            targetRadius: Theme.radiusControl
        }
    }

    readonly property SpokenCheck spokenCheck: SpokenCheck {
        button: control
        checkable: control.switches
        on: control.on
    }
}
