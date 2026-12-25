pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// What has to be said over a signed or encrypted message, or in place of one that stays closed (DESIGN §3.39, the notice of §2.16):
// the words, the passphrase of a key, the keys a message may be for, and the buttons. The core writes it (`protection.notices`,
// ARCHITECTURE §9.5). It stays the same item while its words change, so the keyboard keeps its place.
FocusScope {
    id: card

    // Without properties there is nothing to say.
    property var notice: ({})
    // It lies on `pane`; in a card it is `pane` itself.
    property bool onPane: true
    // Inside a frame it has no box of its own.
    property bool boxed: true

    readonly property string title: notice.title ?? ""
    readonly property string words: notice.text ?? ""
    readonly property bool asks: notice.asks ?? false
    readonly property bool busy: notice.busy ?? false
    readonly property var choices: notice.choices ?? []
    readonly property var actions: notice.actions ?? []
    readonly property bool wide: (Window.width ?? 0) >= Theme.onePaneBelow
    readonly property int inset: boxed ? Theme.space14 : 0
    readonly property int rim: boxed ? Theme.space12 : 0

    // The key that is tried next: what the core offers, until the user chooses another one.
    property int chosen: 0
    readonly property string offered: choices.map(choice => choice.note).join("|") + (notice.chosen ?? 0)
    onOfferedChanged: chosen = notice.chosen ?? 0

    signal acted(string action, bool byKeyboard)
    signal unlockRequested(string passphrase, bool kept)
    signal keyTried(int choice)
    // It is gone, and had the keyboard.
    signal focusLeft()

    // What it says is read as soon as it is there, before the text of the message.
    readonly property string spoken: [title, words].filter(part => part.length > 0).join(". ").replace("..", ".")
    onSpokenChanged: Qt.callLater(card.say)
    Component.onCompleted: {
        chosen = notice.chosen ?? 0
        Qt.callLater(card.say)
    }
    function say() {
        if (visible && spoken.length > 0)
            Accessible.announce(spoken)
    }

    property bool held: false
    onActiveFocusChanged: if (visible) held = activeFocus
    onVisibleChanged: {
        if (!visible && held) {
            held = false
            Qt.callLater(card.focusLeft)
        }
    }

    function tryKey() {
        if (choices.length > 0)
            keyTried(chosen)
    }

    objectName: "protectionNotice"
    visible: title.length > 0 || words.length > 0
    implicitHeight: visible ? column.height + 2 * rim : 0

    Rectangle {
        anchors.fill: parent
        visible: card.boxed
        radius: Theme.radiusCard
        color: card.onPane ? Theme.window : Theme.pane
        border.width: Theme.borderWidth
        border.color: Theme.border
    }

    Icon {
        id: sign

        objectName: "protectionNoticeIcon"
        x: card.inset
        y: card.rim + Math.round(((card.title.length > 0 ? Theme.textLgLine : Theme.paragraphLine) - height) / 2)
        glyph: card.notice.icon ?? ""
        color: card.notice.tone === "warning" ? Theme.warning
             : card.notice.tone === "negative" ? Theme.negative : Theme.muted
    }

    Column {
        id: column

        x: sign.x + Theme.icon + Theme.space12
        y: card.rim
        width: parent.width - x - card.inset
        spacing: Theme.space4

        AnyScriptLabel {
            objectName: "protectionNoticeTitle"
            visible: text.length > 0
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Lg
            weight: Theme.weightSemiBold
            text: card.title
            wrapMode: Text.Wrap
            Accessible.role: Accessible.Heading
        }

        AnyScriptLabel {
            objectName: "protectionNoticeWords"
            visible: text.length > 0
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Paragraph
            tone: Label.Soft
            text: card.words
            wrapMode: Text.Wrap
        }

        UnlockForm {
            visible: card.asks
            width: Math.min(parent.width, Theme.scaled(Theme.keyDialogWidth))
            piece: card.notice.piece ?? ""
            problem: card.notice.problem ?? ""
            busy: card.busy
            onUnlockRequested: (passphrase, kept) => card.unlockRequested(passphrase, kept)
        }

        // Beside the choices, or under them where there is one pane at a time.
        Item {
            visible: card.choices.length > 0
            width: parent.width
            implicitHeight: visible ? (card.wide ? Math.max(keys.height, tryButton.height)
                                                 : keys.height + Theme.space8 + tryButton.height) : 0

            RadioList {
                id: keys

                objectName: "keyChoices"
                x: Theme.space6
                width: parent.width - x - (card.wide ? tryButton.width + Theme.space12 : 0)
                labels: card.choices.map(choice => choice.name)
                notes: card.choices.map(choice => choice.note)
                codes: card.choices.map(choice => choice.groups)
                currentIndex: card.chosen
                onChosen: (index) => card.chosen = index
                Keys.onReturnPressed: card.tryKey()
                Keys.onEnterPressed: card.tryKey()
                Accessible.name: card.words
            }

            Button {
                id: tryButton

                objectName: "tryKey"
                x: card.wide ? parent.width - width : 0
                y: card.wide ? parent.height - height : keys.height + Theme.space8
                size: Button.Small
                variant: Button.Primary
                text: "Try this key"
                onClicked: card.tryKey()
            }
        }

        Flow {
            visible: card.actions.length > 0
            width: parent.width
            topPadding: Theme.space4
            spacing: Theme.space8

            Repeater {
                model: card.actions.length

                Button {
                    id: button

                    required property int index
                    readonly property var offer: card.actions[index] ?? ({})

                    objectName: "protection-" + (offer.action ?? "")
                    // A long name in it is cut, and read in full.
                    width: Math.min(implicitWidth, parent?.width ?? implicitWidth)
                    size: Button.Small
                    text: offer.text ?? ""
                    onClicked: card.acted(offer.action, visualFocus)
                }
            }
        }
    }

    Accessible.role: Accessible.AlertMessage
    Accessible.name: spoken
}
