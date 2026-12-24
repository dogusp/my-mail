pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Choice cards (DESIGN §2.16): radius 8, 1 px `border`, padding 12 14, 12 px apart; a round mark, the name
// 14/500 and a line 12 `muted`. The chosen one has the `selection` fill, a 1 px `accent` line and its words
// in `textSoft`. See ChoiceGroup for the keys.
ChoiceGroup {
    id: cards

    // The line of each, in the same order.
    property list<string> notes

    spacing: Theme.space12

    choice: Rectangle {
        id: option

        required property int index
        required property string modelData
        readonly property bool current: index === cards.currentIndex

        objectName: "choiceCard" + index
        // One under the other; the cards ask for no width of their own, their place gives it.
        width: cards.availableWidth
        implicitHeight: words.height + 2 * Theme.space12
        radius: Theme.radiusCard
        color: current ? Theme.selection : Theme.none
        // A contrast theme has no pale fill and no accent.
        border.width: Theme.contrast && current ? Theme.contrastFrame : Theme.borderWidth
        border.color: current ? Theme.accent : Theme.border

        Rectangle {
            anchors.fill: parent
            anchors.margins: Theme.borderWidth
            radius: Theme.radiusCard - Theme.borderWidth
            color: press.pressed ? Theme.press : hover.hovered ? Theme.hover : Theme.none
        }

        RadioMark {
            x: Theme.space14
            y: words.y + Math.round((Theme.textBaseLine - height) / 2)
            current: option.current
        }

        Column {
            id: words

            x: Theme.space14 + Theme.radioSize + Theme.space10
            y: Theme.space12
            width: parent.width - x - Theme.space14

            Label {
                width: parent.width
                textStyle: Label.Base
                weight: Theme.weightMedium
                wrapMode: Text.Wrap
                text: option.modelData
                Accessible.ignored: true
            }

            Label {
                width: parent.width
                visible: text.length > 0
                textStyle: Label.Sm
                tone: option.current ? Label.Soft : Label.Muted
                wrapMode: Text.Wrap
                text: cards.notes[option.index] ?? ""
                Accessible.ignored: true
            }
        }

        FocusRing {
            shown: option.current && cards.visualFocus
            targetRadius: Theme.radiusCard
        }

        HoverHandler {
            id: hover
        }

        TapHandler {
            id: press

            onTapped: cards.clicked(option.index)
        }

        Accessible.role: Accessible.RadioButton
        Accessible.name: modelData
        Accessible.description: cards.notes[index] ?? ""
        Accessible.checkable: true
        Accessible.checked: current
        Accessible.focusable: true
        Accessible.focused: current && cards.activeFocus
        Accessible.onPressAction: cards.choose(index)
    }

    Accessible.role: Accessible.Grouping
}
