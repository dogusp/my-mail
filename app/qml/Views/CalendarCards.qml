pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// Two ways to go on, as cards under each other (DESIGN §3.29, "Who should tell the others?"). Neither is chosen at first, so the keys
// move without choosing: Up and Down go, Space or Enter chooses.
T.Control {
    id: group

    // `[{ id, title, words }]`, and the one that is chosen, or nothing.
    required property var cards
    required property string card
    property int cursor: 0

    signal chosen(string id)

    padding: 0
    focusPolicy: Qt.StrongFocus
    implicitHeight: implicitContentHeight

    contentItem: Column {
        spacing: Theme.space8

        Repeater {
            model: group.cards

            Rectangle {
                id: one

                required property int index
                required property var modelData
                readonly property bool current: modelData.id === group.card

                objectName: "card-" + modelData.id
                width: group.availableWidth
                implicitHeight: words.height + 2 * Theme.space12
                radius: Theme.radiusControl
                color: current ? Theme.selection : Theme.none
                border.width: Theme.contrast && current ? Theme.contrastFrame : Theme.borderWidth
                border.color: current ? Theme.accent : Theme.border

                Rectangle {
                    anchors.fill: parent
                    radius: parent.radius
                    color: press.pressed ? Theme.press : hover.hovered && !one.current ? Theme.hover : Theme.none
                }
                RadioMark {
                    id: mark

                    x: Theme.space12
                    y: Theme.space12 + Math.round((Theme.textBaseLine - height) / 2)
                    current: one.current
                }
                Column {
                    id: words

                    x: mark.x + mark.width + Theme.space10
                    y: Theme.space12
                    width: parent.width - x - Theme.space12
                    spacing: Theme.space2

                    Label {
                        width: parent.width
                        textStyle: Label.Base
                        weight: Theme.weightMedium
                        text: one.modelData.title
                        wrapMode: Text.Wrap
                        Accessible.ignored: true
                    }
                    AnyScriptLabel {
                        width: parent.width
                        horizontalAlignment: Text.AlignLeft
                        textStyle: Label.Md
                        tone: Label.Soft
                        text: one.modelData.words
                        wrapMode: Text.Wrap
                        Accessible.ignored: true
                    }
                }
                FocusRing {
                    shown: one.index === group.cursor && group.visualFocus
                }
                HoverHandler {
                    id: hover
                }
                TapHandler {
                    id: press

                    onTapped: {
                        group.cursor = one.index
                        group.forceActiveFocus(Qt.MouseFocusReason)
                        group.focusReason = Qt.MouseFocusReason
                        group.chosen(one.modelData.id)
                    }
                }

                Accessible.role: Accessible.RadioButton
                Accessible.name: modelData.title + ". " + modelData.words
                Accessible.checkable: true
                Accessible.checked: current
                Accessible.focusable: true
                Accessible.focused: index === group.cursor && group.activeFocus
                Accessible.onPressAction: group.chosen(modelData.id)
            }
        }
    }

    Keys.onPressed: (event) => {
        if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
            return
        if (event.key === Qt.Key_Up || event.key === Qt.Key_Left)
            cursor = Math.max(0, cursor - 1)
        else if (event.key === Qt.Key_Down || event.key === Qt.Key_Right)
            cursor = Math.min(cards.length - 1, cursor + 1)
        else if ([Qt.Key_Space, Qt.Key_Return, Qt.Key_Enter].includes(event.key))
            chosen(cards[cursor].id)
        else
            return
        event.accepted = true
        focusReason = Qt.TabFocusReason
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: "Choose one"
}
