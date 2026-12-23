import QtQuick
import QtQuick.Templates as T
import MyMail

// An on and off switch in Settings (DESIGN §3.9): 36 × 20 in a pointer target 32 tall; off a `muted`
// outline and knob, on the `accent` fill with an `accentOn` knob, so its place says it too. It
// decides nothing: a click, Space or Enter only reports `toggleRequested`, and whoever owns the state
// sets `on`. `text` is its name.
T.AbstractButton {
    id: control

    property bool on: false
    // What it does, for screen readers.
    property string note

    signal toggleRequested(bool on)

    implicitWidth: Theme.switchWidth
    implicitHeight: Theme.control
    padding: 0
    focusPolicy: Qt.TabFocus
    hoverEnabled: enabled

    contentItem: Item {
        Rectangle {
            objectName: "switchTrack"
            anchors.centerIn: parent
            width: Theme.switchWidth
            height: Theme.switchHeight
            radius: height / 2
            color: !control.on ? Theme.none
                 : !control.enabled ? Theme.faint
                 : control.hovered || control.down ? Theme.accentHover : Theme.accent
            border.width: control.on ? 0 : Theme.borderWidth
            border.color: control.enabled ? Theme.muted : Theme.border

            Rectangle {
                anchors.fill: parent
                radius: parent.radius
                color: !control.enabled || control.on ? Theme.none
                     : control.down ? Theme.press : control.hovered ? Theme.hover : Theme.none
            }

            Rectangle {
                objectName: "switchKnob"
                readonly property real inset: (parent.height - height) / 2

                x: control.on ? parent.width - width - inset : inset
                y: inset
                width: Theme.switchKnob
                height: Theme.switchKnob
                radius: width / 2
                color: control.on ? (control.enabled ? Theme.accentOn : Theme.window)
                     : control.enabled ? Theme.muted : Theme.faint

                Behavior on x {
                    enabled: Theme.moveNormal > 0

                    NumberAnimation {
                        duration: Theme.moveNormal
                        easing.type: Theme.easeIn
                    }
                }
            }

            FocusRing {
                shown: control.visualFocus
                targetRadius: parent.radius
            }
        }
    }

    onClicked: toggleRequested(!on)
    Keys.onReturnPressed: (event) => { control.toggleRequested(!control.on); event.accepted = true }
    Keys.onEnterPressed: (event) => { control.toggleRequested(!control.on); event.accepted = true }

    readonly property SpokenCheck spokenCheck: SpokenCheck {
        button: control
        on: control.on
    }

    Accessible.role: Accessible.Switch
    Accessible.name: text
    Accessible.description: note
    Accessible.focusable: true
    Accessible.onPressAction: control.click()
    Accessible.onToggleAction: control.click()
}
