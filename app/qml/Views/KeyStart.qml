pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The first step to a key (DESIGN §3.41): make one, or bring one from elsewhere. The two cards are one Tab stop; the arrows
// choose, Enter goes on.
KeyStep {
    id: step

    readonly property var glyphs: ["key", "file"]
    readonly property var notes: ["For private mail. Ready in a moment, costs nothing.",
                                  "From another program, another computer or your company: .asc, .gpg, .p12, .pfx"]

    function go() {
        step.keys.begin(ways.currentIndex === 0)
    }

    firstItem: ways

    Label {
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: step.keys.message
    }

    ChoiceGroup {
        id: ways

        objectName: "keyWays"
        width: parent.width
        enabled: !step.keys.busy
        spacing: Theme.space12
        labels: ["Make a new key", "I have a key or certificate"]
        onChosen: (index) => currentIndex = index
        Keys.onReturnPressed: step.go()
        Keys.onEnterPressed: step.go()

        choice: Rectangle {
            id: card

            required property int index
            required property string modelData
            readonly property bool current: index === ways.currentIndex

            objectName: "keyWay"
            implicitWidth: ways.availableWidth
            implicitHeight: words.implicitHeight + 2 * Theme.space14
            radius: Theme.radiusCard
            color: current ? Theme.selection : hover.hovered ? Theme.hover : Theme.window
            border.width: Theme.borderWidth
            border.color: current ? Theme.accent : Theme.border

            Icon {
                x: Theme.space14
                y: Theme.space14 + Math.round((Theme.textBaseLine - height) / 2)
                glyph: step.glyphs[card.index]
                size: Theme.iconLg
                color: card.current ? Theme.text : Theme.muted
            }

            Column {
                id: words

                x: 2 * Theme.space14 + Theme.iconLg
                y: Theme.space14
                width: parent.width - x - Theme.space14

                Label {
                    width: parent.width
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Base
                    weight: Theme.weightMedium
                    wrapMode: Text.Wrap
                    text: card.modelData
                    Accessible.ignored: true
                }

                Label {
                    width: parent.width
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Md
                    tone: card.current ? Label.Normal : Label.Muted
                    wrapMode: Text.Wrap
                    text: step.notes[card.index]
                    Accessible.ignored: true
                }
            }

            FocusRing {
                shown: card.current && ways.visualFocus
                targetRadius: Theme.radiusCard
            }
            HoverHandler {
                id: hover
            }
            TapHandler {
                onTapped: ways.clicked(card.index)
            }

            Accessible.role: Accessible.RadioButton
            Accessible.name: modelData
            Accessible.description: step.notes[index]
            Accessible.checkable: true
            Accessible.checked: current
            Accessible.focusable: true
            Accessible.focused: current && ways.activeFocus
            Accessible.onPressAction: ways.choose(index)
        }

        Accessible.role: Accessible.Grouping
        Accessible.name: step.keys.message
    }

    Label {
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: "Companies often use certificates. Ask yours before you make a key for work."
    }

    KeyWait {
        keys: step.keys
    }

    buttons: [
        Button {
            objectName: "keyContinue"
            variant: Button.Primary
            enabled: !step.keys.busy
            text: "Continue"
            onClicked: step.go()
        },
        Button {
            objectName: "keyCancel"
            text: "Cancel"
            onClicked: step.cancelled()
        }
    ]
}
