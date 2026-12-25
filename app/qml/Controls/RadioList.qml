pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A few choices of which one holds, under each other with a line that explains each (DESIGN §3.17):
// a 16 px round mark, 14 px words and 12 px `muted` ones under them. See ChoiceGroup for the keys.
ChoiceGroup {
    id: options

    // What explains each choice, in the same order.
    property list<string> notes
    // Letters that people compare, after what explains it; none for most.
    property list<string> codes

    spacing: 0

    choice: Item {
        id: option

        required property int index
        required property string modelData
        readonly property bool current: index === options.currentIndex

        implicitWidth: options.availableWidth
        implicitHeight: words.implicitHeight + 2 * Theme.space6

        Rectangle {
            objectName: "radioOverlay"
            anchors.fill: parent
            anchors.leftMargin: -Theme.space6
            radius: Theme.radiusControl
            color: options.enabled && press.pressed ? Theme.press
                 : options.enabled && hover.hovered ? Theme.hover : Theme.none
        }

        RadioMark {
            objectName: "radioMark"
            y: words.y + Math.round((Theme.textBaseLine - height) / 2)
            current: option.current
            enabled: options.enabled
        }

        Column {
            id: words

            x: Theme.radioSize + Theme.space10
            y: Theme.space6
            width: parent.width - x

            Label {
                width: parent.width
                textStyle: Label.Base
                wrapMode: Text.Wrap
                enabled: options.enabled
                text: option.modelData
                Accessible.ignored: true
            }

            Label {
                width: parent.width
                visible: text.length > 0
                textStyle: Label.Sm
                tone: Label.Muted
                wrapMode: Text.Wrap
                enabled: options.enabled
                text: options.notes[option.index] ?? ""
                Accessible.ignored: true
            }

            Label {
                objectName: "radioCode"
                width: parent.width
                visible: text.length > 0
                textStyle: Label.Mono
                tone: Label.Muted
                enabled: options.enabled
                text: options.codes[option.index] ?? ""
                Accessible.ignored: true
            }
        }

        FocusRing {
            anchors.leftMargin: -Theme.space6
            shown: option.current && options.visualFocus
            inside: true
        }

        HoverHandler {
            id: hover
        }

        TapHandler {
            id: press

            onTapped: options.clicked(option.index)
        }

        Accessible.role: Accessible.RadioButton
        Accessible.name: modelData
        Accessible.description: [options.notes[index], options.codes[index]].filter(part => part?.length > 0).join(", ")
        Accessible.checkable: true
        Accessible.checked: current
        Accessible.focusable: true
        Accessible.focused: current && options.activeFocus
        Accessible.onPressAction: options.choose(index)
    }

    Accessible.role: Accessible.Grouping
}
