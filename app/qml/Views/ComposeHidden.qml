pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// People in the Bcc of a message that is attached (DESIGN §3.2): what that means, who they are, and what is to become of them. The core
// has the words (`Draft.hiddenBar`, ARCHITECTURE §9.7). Send moves the focus here when it stops because of them.
FocusScope {
    id: bar

    // `{ lead, before, who, after, text, take, leave, remove }`; all empty when there is nobody to ask about.
    required property var asked
    // Who they are, once that was asked: `[{ title, people: [{ name, address }] }]`.
    required property var people

    readonly property string who: asked?.who ?? ""
    readonly property string sentence: [asked?.lead ?? "", asked?.before ?? "", who, asked?.after ?? "", asked?.text ?? ""]
                                       .filter(part => part.length > 0).join(" ")
    // Send stopped before the words were here.
    property bool wanted: false
    property bool held: false

    // `take`, `leave`, `remove`, or `show` who they are.
    signal acted(string act)
    // It is gone, and had the keyboard.
    signal focusLeft()
    signal announced(string text)

    function takeFocus() {
        wanted = !visible
        if (!visible)
            return
        // The question is read before it is answered: a double press of Send is none.
        const first = take.visible ? take : leave
        first.takeKeys(Qt.TabFocusReason)
        // Pressed again and again, Send says each time why it stops.
        say()
    }

    function showPeople() {
        if (visible)
            panel.openUnder(link, link.visualFocus)
    }

    function say() {
        if (!visible)
            return
        Accessible.announce(sentence)
        announced(sentence)
    }

    onSentenceChanged: {
        if (who.length === 0)
            return
        Qt.callLater(say)
        if (wanted)
            Qt.callLater(takeFocus)
    }
    onActiveFocusChanged: if (visible) held = activeFocus
    onVisibleChanged: {
        if (visible)
            return
        if (panel.visible)
            panel.close()
        if (held) {
            held = false
            Qt.callLater(focusLeft)
        }
    }

    objectName: "hiddenBar"
    visible: who.length > 0
    implicitHeight: visible ? column.height + 2 * Theme.space8 : 0
    height: implicitHeight

    Rectangle {
        anchors.fill: parent
        radius: Theme.radiusControl
        color: Theme.selectionInactive
    }

    Icon {
        id: sign

        x: Theme.space12
        y: Theme.space8 + Math.round((Theme.space24 - height) / 2)
        glyph: "warning"
        color: Theme.warning
    }

    Column {
        id: column

        x: sign.x + sign.width + Theme.space10
        y: Theme.space8
        width: parent.width - x - Theme.space12
        spacing: Theme.space4

        TextMetrics {
            id: gap

            font.family: Theme.fontFamily
            font.pixelSize: Theme.textMd
            text: " "
        }

        Flow {
            id: words

            width: parent.width
            spacing: gap.advanceWidth

            // As high as the link among them, so that all stand on one line.
            component Words: AnyScriptLabel {
                width: Math.min(implicitWidth, words.width)
                height: Math.max(implicitHeight, Theme.space24)
                horizontalAlignment: Text.AlignLeft
                verticalAlignment: Text.AlignVCenter
                visible: text.length > 0
                textStyle: Label.Md
                wrapMode: Text.Wrap
                Accessible.ignored: true
            }

            Words {
                objectName: "hiddenLead"
                weight: Theme.weightSemiBold
                text: bar.asked?.lead ?? ""
            }
            Words {
                objectName: "hiddenBefore"
                weight: (bar.asked?.lead ?? "").length > 0 ? Theme.weightRegular : Theme.weightSemiBold
                wrapMode: Text.WrapAtWordBoundaryOrAnywhere
                text: bar.asked?.before ?? ""
            }
            LinkButton {
                id: link

                objectName: "hiddenWho"
                strong: true
                text: bar.who
                Accessible.name: "Show who is in Bcc"
                onClicked: bar.acted("show")
            }
            Words {
                objectName: "hiddenAfter"
                weight: (bar.asked?.lead ?? "").length > 0 ? Theme.weightRegular : Theme.weightSemiBold
                text: bar.asked?.after ?? ""
            }
            Words {
                objectName: "hiddenText"
                tone: Label.Soft
                text: bar.asked?.text ?? ""
            }
        }

        Flow {
            objectName: "hiddenButtons"
            width: parent.width
            spacing: Theme.space8

            Button {
                id: take

                objectName: "hiddenTake"
                visible: text.length > 0
                variant: Button.Primary
                size: Button.Compact
                text: bar.asked?.take ?? ""
                onClicked: bar.acted("take")
            }
            Button {
                id: leave

                objectName: "hiddenLeave"
                visible: text.length > 0
                size: Button.Compact
                text: bar.asked?.leave ?? ""
                onClicked: bar.acted("leave")
            }
            Button {
                objectName: "hiddenRemove"
                visible: text.length > 0
                size: Button.Compact
                text: bar.asked?.remove ?? ""
                onClicked: bar.acted("remove")
            }
        }
    }

    ComposeHiddenPeople {
        id: panel

        files: bar.people ?? []
    }

    Accessible.role: Accessible.StatusBar
    Accessible.name: sentence
}
