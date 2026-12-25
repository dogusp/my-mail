import QtQuick
import QtQuick.Templates as T
import MyMail

// One part of a switch between places (Mail and Calendar, DESIGN §3.1): 32 tall, padding 0 10, a
// 16 px icon and 13/500 `textSoft` words. The current one has the `selection` fill, `text` and a
// 1 px `accent` outline. A click acts without taking the focus (§4.3).
T.Button {
    id: control

    property string iconName
    property string shortcut
    // Whether this is the place shown now.
    property bool current: false

    // One of several that can be on, each with an outline.
    property bool outlined: false
    // Its sign alone; the word is in the tooltip then.
    property bool signOnly: false

    // In a contrast theme the pale fill and the accent's line are those of the ones that are off.
    readonly property bool lit: Theme.contrast && outlined && current && enabled

    readonly property color inkColor: !enabled ? Theme.faint
                                    : lit ? Theme.accentOn
                                    : current || hovered || down ? Theme.text : Theme.textSoft

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: Theme.control
    leftPadding: signOnly ? Theme.space8 : Theme.space10
    rightPadding: leftPadding
    topPadding: 0
    bottomPadding: 0
    spacing: Theme.space6
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled
    font.family: Theme.fontFamily
    font.pixelSize: Theme.textMd
    font.weight: Theme.weightMedium

    contentItem: Row {
        spacing: control.spacing

        Icon {
            anchors.verticalCenter: parent.verticalCenter
            glyph: control.iconName
            color: control.inkColor
        }

        Text {
            anchors.verticalCenter: parent.verticalCenter
            visible: !control.signOnly
            text: control.text
            textFormat: Text.PlainText
            font: control.font
            color: control.inkColor
        }
    }

    background: Rectangle {
        radius: Theme.radiusControl
        color: control.lit ? Theme.accentFill
             : control.current ? (control.enabled ? Theme.selection : Theme.selectionInactive) : Theme.none
        border.width: (control.current || control.outlined) && control.enabled ? Theme.borderWidth : 0
        border.color: control.current ? Theme.accent : Theme.border

        Rectangle {
            objectName: "stateOverlay"
            anchors.fill: parent
            radius: parent.radius
            color: !control.enabled ? Theme.none
                 : control.down ? Theme.press
                 : control.hovered && !control.current ? Theme.hover : Theme.none
        }

        FocusRing {
            shown: control.visualFocus
            targetRadius: Theme.radiusControl
        }
    }

    ToolTip {
        objectName: "segmentToolTip"
        visible: control.signOnly && (control.hovered || control.visualFocus) && !control.down
        text: control.shortcut.length > 0 ? control.text + " (" + Session.shownKeys(control.shortcut) + ")" : control.text
    }

    Keys.onReturnPressed: (event) => { control.animateClick(); event.accepted = true }
    Keys.onEnterPressed: (event) => { control.animateClick(); event.accepted = true }

    readonly property SpokenCheck spokenCheck: SpokenCheck {
        button: control
        on: control.current
    }

    Accessible.role: Accessible.Button
    Accessible.name: text
    Accessible.description: shortcut.length > 0 ? "Shortcut: " + Session.shownKeys(shortcut) : ""
    Accessible.focusable: true
    Accessible.onPressAction: control.click()
}
