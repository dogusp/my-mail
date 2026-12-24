import QtQuick
import QtQuick.Templates as T
import MyMail

// One of Windows' three window buttons (DESIGN §3.45): a sign of 12 px in a rectangle, `hover` under the pointer, and red
// with a white sign where it closes. A click leaves the keyboard focus where it was; Tab reaches the button.
T.Button {
    id: control

    // The sign's file name in app/resources/icons, without extension.
    property string iconName
    // Another window is in front: the sign steps back.
    property bool windowActive: true
    property bool closes: false
    property bool hasToolTip: true
    // The pointer, where the system keeps it to itself.
    property bool overBySystem: false
    property bool downBySystem: false

    readonly property bool over: hovered || overBySystem
    readonly property bool held: down || downBySystem
    // Esc hides the tooltip until the pointer and the focus have both left (WCAG 1.4.13).
    property bool toolTipDismissed: false
    readonly property bool toolTipWanted: hasToolTip && (hovered || visualFocus)

    onToolTipWantedChanged: if (!toolTipWanted) toolTipDismissed = false

    implicitWidth: Theme.captionButtonWidth
    implicitHeight: Theme.captionButtonHeight
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled
    display: T.AbstractButton.IconOnly

    contentItem: Item {
        Icon {
            objectName: "icon"
            anchors.centerIn: parent
            glyph: control.iconName
            size: Theme.iconSm
            color: Theme.contrast ? (control.over || control.held ? Theme.accentOn : Theme.text)
                 : control.closes && (control.over || control.held) ? Theme.captionCloseOn
                 : control.windowActive ? Theme.text : Theme.muted
        }
    }

    background: Rectangle {
        objectName: "fill"
        color: !control.over && !control.held ? Theme.none
             : Theme.contrast ? Theme.accentFill
             : control.closes ? Theme.captionClose
             : control.held ? Theme.press : Theme.hover

        FocusRing {
            shown: control.visualFocus
            inside: true
            targetRadius: 0
        }

        ToolTip {
            id: toolTip

            objectName: "toolTip"
            text: control.text
            visible: control.toolTipWanted && !control.toolTipDismissed
        }
    }

    Keys.onEscapePressed: (event) => {
        event.accepted = toolTip.visible
        if (toolTip.visible)
            control.toolTipDismissed = true
    }
    Keys.onReturnPressed: (event) => { control.animateClick(); event.accepted = true }
    Keys.onEnterPressed: (event) => { control.animateClick(); event.accepted = true }

    Accessible.role: Accessible.Button
    Accessible.name: text
    Accessible.focusable: true
    Accessible.onPressAction: control.click()
}
