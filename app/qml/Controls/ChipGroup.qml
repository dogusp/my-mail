pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The filter chips (DESIGN §3.1): 26 tall pills, 12/500 `muted` in a 1 px `border`; the current
// one has the `selection` fill, `text` and a 1 px `accent` outline. Exactly one is current, so
// screen readers hear radio buttons. See ChoiceGroup for the keys.
ChoiceGroup {
    id: chips

    spacing: Theme.space6

    choice: Rectangle {
        id: chip

        required property int index
        required property string modelData
        readonly property bool current: index === chips.currentIndex
        // In a contrast theme the pale fill and the accent's line are those of all the others.
        readonly property bool lit: Theme.contrast && current && chips.enabled

        implicitWidth: label.implicitWidth + 2 * (Theme.space10 + Theme.borderWidth)
        implicitHeight: Theme.controlSm
        radius: height / 2
        color: lit ? Theme.accentFill : !current ? Theme.none : chips.enabled ? Theme.selection : Theme.selectionInactive
        border.width: current && !chips.enabled ? 0 : Theme.borderWidth
        border.color: current ? Theme.accent : Theme.border

        Behavior on color {
            ColorAnimation { duration: Theme.durationFast }
        }

        Rectangle {
            objectName: "chipOverlay"
            anchors.fill: parent
            radius: parent.radius
            color: chips.enabled && press.pressed ? Theme.press
                 : chips.enabled && hover.hovered && !chip.current ? Theme.hover
                 : Theme.none
        }

        Text {
            id: label

            anchors.centerIn: parent
            text: chip.modelData
            textFormat: Text.PlainText
            font.family: Theme.fontFamily
            font.pixelSize: Theme.textSm
            font.weight: Theme.weightMedium
            color: chip.lit ? Theme.accentOn : !chips.enabled ? Theme.faint : chip.current ? Theme.text : Theme.muted
        }

        FocusRing {
            shown: chip.current && chips.visualFocus
            targetRadius: chip.radius
        }

        HoverHandler {
            id: hover
        }

        TapHandler {
            id: press

            onTapped: chips.clicked(chip.index)
        }

        Accessible.role: Accessible.RadioButton
        Accessible.name: modelData
        Accessible.checkable: true
        Accessible.checked: current
        Accessible.focusable: true
        Accessible.focused: current && chips.activeFocus
        Accessible.onPressAction: chips.choose(index)
    }

    Accessible.role: Accessible.Grouping
}
