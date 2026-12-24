pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A few values of which one holds, as buttons beside each other in Settings (DESIGN §3.9): 32 tall,
// radius 6, 13 `muted` in a 1 px `border`; the current one has the `selection` fill and an `accent`
// outline. See ChoiceGroup for the keys.
ChoiceGroup {
    id: options

    spacing: Theme.space6

    choice: Rectangle {
        id: option

        required property int index
        required property string modelData
        readonly property bool current: index === options.currentIndex
        // In a contrast theme the pale fill and the accent's line are those of all the others.
        readonly property bool lit: Theme.contrast && current && options.enabled

        implicitWidth: label.implicitWidth + 2 * Theme.space12
        implicitHeight: Theme.control
        radius: Theme.radiusControl
        color: lit ? Theme.accentFill : current ? (options.enabled ? Theme.selection : Theme.selectionInactive) : hover.hovered ? Theme.hover : Theme.none
        border.width: Theme.borderWidth
        border.color: current ? (options.enabled ? Theme.accent : Theme.selectionInactive) : Theme.border

        Label {
            id: label

            anchors.centerIn: parent
            textStyle: Label.Md
            weight: Theme.weightMedium
            tone: option.lit ? Label.AccentOn : option.current ? Label.Normal : Label.Muted
            text: option.modelData
            Accessible.ignored: true
        }

        FocusRing {
            shown: option.current && options.visualFocus
        }
        HoverHandler {
            id: hover
        }
        TapHandler {
            onTapped: options.clicked(option.index)
        }

        Accessible.role: Accessible.RadioButton
        Accessible.name: modelData
        Accessible.checkable: true
        Accessible.checked: current
        Accessible.focusable: true
        Accessible.focused: current && options.activeFocus
        Accessible.onPressAction: options.choose(index)
    }

    Accessible.role: Accessible.Grouping
}
