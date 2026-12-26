import QtQuick
import QtQuick.Templates as T
import MyMail

// A flat button of a toolbar or a bar (DESIGN §3.1, the boards' `tb`): 32 tall, padding 0 10, a
// 16 px icon (when it has one) and 13/500 `textSoft` words, `text` under the pointer. A click acts
// without taking the focus (§4.3).
T.Button {
    id: control

    property string iconName
    property string shortcut

    // Without its words, where there is no room for them; they are its name all the same.
    property bool showText: true
    // A switch that is on: it stands on `selection`.
    property bool on: false

    readonly property color inkColor: !enabled ? Theme.faint
                                    : on || hovered || down || visualFocus ? Theme.text : Theme.textSoft

    implicitWidth: implicitContentWidth + leftPadding + rightPadding
    implicitHeight: Theme.control
    leftPadding: Theme.space10
    rightPadding: Theme.space10
    topPadding: 0
    bottomPadding: 0
    spacing: Theme.space6
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled
    font.family: Theme.fontFamily
    font.pixelSize: Theme.textMd
    font.weight: Theme.weightMedium

    contentItem: Item {
        implicitWidth: control.showText ? label.x + label.implicitWidth : icon.width
        implicitHeight: label.implicitHeight

        Icon {
            id: icon

            objectName: "icon"
            anchors.verticalCenter: parent.verticalCenter
            glyph: control.iconName
            color: control.inkColor
        }

        Text {
            id: label

            visible: control.showText
            x: icon.visible ? icon.width + control.spacing : 0
            anchors.verticalCenter: parent.verticalCenter
            // Not by its own implicit width, from which that of the control comes: on Windows it went round in circles.
            width: Math.max(0, parent.width - x)
            text: control.text
            textFormat: Text.PlainText
            font: control.font
            color: control.inkColor
            elide: Text.ElideRight
        }
    }

    background: Rectangle {
        radius: Theme.radiusControl
        color: !control.enabled ? Theme.none
             : control.down ? Theme.press : control.hovered ? Theme.hover : Theme.none

        Behavior on color {
            ColorAnimation { duration: Theme.durationFast }
        }

        FocusRing {
            shown: control.visualFocus
            targetRadius: Theme.radiusControl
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
