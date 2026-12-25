import QtQuick
import QtQuick.Templates as T
import MyMail

// A square button that shows only an icon. `text` is its name: screen readers say it and the
// tooltip shows it, with `shortcut` (the keys, as the user reads them) when there is one.
// A click acts without taking the focus (toolbar and window buttons never steal it); Tab reaches
// it. Disabled, its icon is `faint` (DESIGN §2.1), it is skipped by Tab and shows no tooltip.
T.Button {
    id: control

    // The icon's file name in app/resources/icons, without extension.
    property string iconName
    // The glyph's size: Theme.icon, or Theme.iconSm for window buttons.
    property int iconSize: Theme.icon
    // The glyph's colour, and under the pointer or the focus; an icon that shows a state (a flag
    // that is set) keeps its own.
    property color idleColor: Theme.muted
    property color activeColor: Theme.text
    // A circle that is there at rest too, `titleButton`: the × of a chip.
    property bool round: false
    // The keyboard shortcut for this action, e.g. "Ctrl+B"; empty when it has none.
    property string shortcut

    readonly property string toolTipText: shortcut.length > 0 ? text + " (" + Session.shownKeys(shortcut) + ")" : text
    // Esc hides the tooltip until the pointer and the focus have both left (WCAG 1.4.13).
    property bool toolTipDismissed: false
    readonly property bool toolTipWanted: hovered || visualFocus

    onToolTipWantedChanged: if (!toolTipWanted) toolTipDismissed = false

    implicitWidth: Theme.control
    implicitHeight: Theme.control
    padding: 0
    focusPolicy: Qt.TabFocus
    // Qt 6 delivers hover to disabled controls too; a disabled button shows no hover state and
    // no tooltip (keyboard users cannot reach it either).
    hoverEnabled: enabled
    display: T.AbstractButton.IconOnly

    contentItem: Item {
        Icon {
            objectName: "icon"
            anchors.centerIn: parent
            glyph: control.iconName
            size: control.iconSize
            color: !control.enabled ? Theme.faint
                 : control.hovered || control.down || control.visualFocus ? control.activeColor
                 : control.idleColor
        }
    }

    background: Rectangle {
        implicitWidth: Theme.control
        implicitHeight: Theme.control
        radius: control.round ? height / 2 : Theme.radiusControl
        color: !control.enabled ? Theme.none
             : control.round ? (control.down ? Theme.titleButtonPress
                                : control.hovered ? Theme.titleButtonHover : Theme.titleButton)
             : control.down ? Theme.press : control.hovered ? Theme.hover : Theme.none
        border.width: 0

        Behavior on color {
            ColorAnimation { duration: Theme.durationFast }
        }

        FocusRing {
            shown: control.visualFocus
            targetRadius: parent.radius
        }
    }

    ToolTip {
        id: toolTip

        objectName: "toolTip"
        text: control.toolTipText
        visible: control.toolTipText.length > 0 && control.toolTipWanted && !control.toolTipDismissed
        // Esc takes it away first, but for a button whose own key that is: pressed, it does what the hint says.
        closePolicy: control.shortcut === "Esc" ? T.Popup.NoAutoClose
                                                : T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutsideParent
                                                  | T.Popup.CloseOnReleaseOutsideParent
    }

    Keys.onEscapePressed: (event) => {
        if (toolTip.visible && control.shortcut !== "Esc") {
            control.toolTipDismissed = true
            event.accepted = true
        } else {
            event.accepted = false
        }
    }

    // As in Button: while a key is held it presses once.
    Keys.onReturnPressed: (event) => { if (!hold.repeats(event) && !control.down) control.animateClick(); event.accepted = true }
    Keys.onEnterPressed: (event) => { if (!hold.repeats(event) && !control.down) control.animateClick(); event.accepted = true }
    Keys.onSpacePressed: (event) => { event.accepted = hold.repeats(event) }
    Keys.onReleased: (event) => { event.accepted = event.isAutoRepeat && event.key === Qt.Key_Space }

    readonly property KeyHold hold: KeyHold {}

    // Gives it the keyboard where the user didn't go there and it sends, deletes, answers or confirms: the second press of a quick pair
    // does nothing (DESIGN §4.3).
    function takeKeys(reason: int) {
        hold.rest()
        forceActiveFocus(reason)
    }

    Accessible.role: Accessible.Button
    Accessible.name: text
    Accessible.description: shortcut.length > 0 ? "Shortcut: " + Session.shownKeys(shortcut) : ""
    Accessible.focusable: true
    Accessible.onPressAction: control.click()
}
