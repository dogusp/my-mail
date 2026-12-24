import QtQuick
import QtQuick.Templates as T
import MyMail

// A round window button (DESIGN §3.1): a circle of `titleCircle` with its sign of 12 px in the middle. What can
// be pressed is more than the circle: `before`, `after`, `above` and `below` are the room round it that counts
// too. A click leaves the keyboard focus where it was; Tab reaches the button.
T.Button {
    id: control

    // The sign's file name in app/resources/icons, without extension.
    property string iconName
    // Another window is in front: the sign steps back.
    property bool windowActive: true

    property int before: 0
    property int after: 0
    property int above: 0
    property int below: 0

    // Esc hides the tooltip until the pointer and the focus have both left (WCAG 1.4.13).
    property bool toolTipDismissed: false
    readonly property bool toolTipWanted: hovered || visualFocus

    onToolTipWantedChanged: if (!toolTipWanted) toolTipDismissed = false

    implicitWidth: before + Theme.titleCircle + after
    implicitHeight: above + Theme.titleCircle + below
    leftInset: before
    rightInset: after
    topInset: above
    bottomInset: below
    leftPadding: before
    rightPadding: after
    topPadding: above
    bottomPadding: below
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled
    display: T.AbstractButton.IconOnly

    contentItem: Item {
        Icon {
            objectName: "icon"
            anchors.centerIn: parent
            glyph: control.iconName
            size: Theme.iconSm
            color: control.windowActive ? Theme.text : Theme.muted
        }
    }

    background: Rectangle {
        id: circle

        objectName: "circle"
        radius: height / 2
        color: control.down ? Theme.titleButtonPress : control.hovered ? Theme.titleButtonHover : Theme.titleButton
        border.width: Theme.highContrast ? Theme.borderWidth : 0
        border.color: Theme.borderStrong

        Behavior on color {
            ColorAnimation { duration: Theme.durationFast }
        }

        FocusRing {
            shown: control.visualFocus
            inside: true
            targetRadius: circle.radius
        }

        // Under the circle, not under all that can be pressed.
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
