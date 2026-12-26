pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A question of the calendar as a dialog (DESIGN §3.29): its title and words, what would go (`lines`), two ways to choose from
// (`cards`), a message, and its buttons. All of it is the core's; only what there is shows. The middle scrolls when it is long, the
// buttons stay. `Ctrl+Enter` is the main button from anywhere in it. The next question can take the place of one that was answered, so
// for a moment (`settled`) nothing is agreed to: the second half of a double click was meant for the one before.
Dialog {
    id: dialog

    required property var question
    property alias message: messageField.text

    // It was answered: closing it is no way back any more.
    signal done()

    readonly property bool small: question.size === "small"

    readonly property bool settled: !rest.running

    // Another question stands here now.
    function begin() {
        rest.restart()
        reason.said = question.actNote
    }
    function act() {
        if (!question.canAct || !settled)
            return
        done()
        question.act(message)
    }
    function other() {
        if (!settled)
            return
        done()
        question.other()
    }

    objectName: "calendarQuestion"
    title: question.title
    header: null
    preferredWidth: Theme.scaled(small ? Theme.questionSmall : question.size === "large" ? Theme.questionLarge : Theme.confirmWidth)
    leftPadding: small ? Theme.space20 : Theme.space22
    rightPadding: leftPadding
    topPadding: Theme.space20
    bottomPadding: Theme.space20
    initialFocusItem: ({ act: actButton, message: messageField, cards: cardList })[question.focused] ?? keepButton

    contentItem: FocusScope {
        id: frame

        readonly property real footHeight: buttons.height + (reason.visible ? reason.height + Theme.space8 : 0)

        implicitHeight: middle.contentHeight + footHeight + Theme.space18
        // From the buttons too, which stand under what scrolls.
        Keys.onPressed: (event) => event.accepted = middle.scrollWith(event)

        Shortcut {
            sequences: ["Ctrl+Return", "Ctrl+Enter"]
            enabled: dialog.opened
            onActivated: dialog.act()
        }

        Timer {
            id: rest

            interval: Theme.questionRest
        }

        ScrollPage {
            id: middle

            objectName: "questionMiddle"
            width: parent.width
            height: Math.max(0, parent.height - frame.footHeight - Theme.space18)
            // What the keyboard comes to is brought into sight: a day or a button of a line can stand below.
            followed: column
            barLasts: true
            contentHeight: column.height
            clip: interactive

            Column {
                id: column

                width: parent.width
                spacing: Theme.space10

                CalendarNotice {
                    width: parent.width
                    notice: ({ icon: "info", text: dialog.question.notice })
                    onPane: true
                }
                AnyScriptLabel {
                    objectName: "questionTitle"
                    width: parent.width
                    horizontalAlignment: Text.AlignLeft
                    textStyle: dialog.small ? Label.Xl : Label.Heading
                    text: dialog.question.title
                    wrapMode: Text.Wrap
                    Accessible.role: Accessible.Heading
                }
                Repeater {
                    model: dialog.question.words

                    AnyScriptLabel {
                        required property var modelData

                        width: column.width
                        horizontalAlignment: Text.AlignLeft
                        textStyle: modelData.small ? Label.Md : Label.Base
                        tone: modelData.muted ? Label.Muted : Label.Soft
                        text: modelData.text
                        wrapMode: Text.Wrap
                    }
                }
                Column {
                    visible: dialog.question.lines.length > 0
                    width: parent.width

                    Repeater {
                        // The lines stay when what they say changes, and the keyboard with them.
                        model: dialog.question.lines.length

                        CalendarLoss {
                            required property int index

                            objectName: "questionLine" + index
                            width: column.width
                            loss: dialog.question.lines[index] ?? ({ icon: "", title: "" })
                            onOpened: (day) => dialog.question.openDay(index, day)
                            onActed: dialog.question.actLine(index)
                        }
                    }
                }
                CalendarCards {
                    id: cardList

                    objectName: "questionCards"
                    visible: dialog.question.cards.length > 0
                    width: parent.width
                    cards: dialog.question.cards
                    card: dialog.question.card
                    onChosen: (id) => dialog.question.setCard(id)
                }
                Label {
                    visible: text.length > 0
                    width: parent.width
                    textStyle: Label.Md
                    tone: Label.Muted
                    text: dialog.question.remark
                    wrapMode: Text.Wrap
                }
                CheckBox {
                    objectName: "questionRemember"
                    visible: text.length > 0
                    x: -Math.round((targetSize - Theme.checkBoxSize) / 2)
                    width: Math.min(implicitWidth, parent.width)
                    showText: true
                    text: dialog.question.remember
                    value: dialog.question.remembered ? CheckMark.On : CheckMark.Off
                    onToggleRequested: dialog.question.setRemembered(!dialog.question.remembered)
                }
                Column {
                    visible: dialog.question.messageLabel.length > 0
                    width: parent.width
                    spacing: Theme.space4

                    Label {
                        textStyle: Label.Md
                        tone: Label.Muted
                        text: dialog.question.messageLabel
                        Accessible.ignored: true
                    }
                    MessageField {
                        id: messageField

                        objectName: "questionMessage"
                        width: parent.width
                        name: dialog.question.messageLabel
                    }
                }
            }
        }

        // Why the main button is off, in words: nothing to point at, and no keyboard reaches a button that is off. Its room stays while the
        // question does, or the dialog would move under the pointer that chooses.
        Label {
            id: reason

            readonly property string note: dialog.question.actNote
            property string said: note
            onNoteChanged: if (note.length > 0) said = note

            objectName: "questionWhyNot"
            anchors.right: parent.right
            anchors.bottom: buttons.top
            anchors.bottomMargin: Theme.space8
            visible: said.length > 0 && dialog.question.cards.length > 0
            opacity: dialog.question.canAct ? 0 : 1
            width: Math.min(implicitWidth, parent.width)
            textStyle: Label.Note
            tone: Label.Muted
            text: said
            wrapMode: Text.Wrap
            Accessible.ignored: dialog.question.canAct
        }

        Flow {
            id: buttons

            // The act comes first and the way back last, at the right.
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            width: Math.min(parent.width, Math.ceil(actButton.width + keepButton.width + spacing
                                                    + (otherButton.visible ? otherButton.width + spacing : 0)))
            spacing: Theme.space8

            Button {
                id: actButton

                objectName: "questionAct"
                visible: text.length > 0
                width: visible ? implicitWidth : 0
                size: Button.Small
                variant: dialog.question.actTone === "primary" ? Button.Primary : Button.Secondary
                destructive: dialog.question.actTone === "negative"
                enabled: dialog.question.canAct
                text: dialog.question.actText
                onClicked: dialog.act()
                Accessible.description: dialog.question.actNote
            }
            Button {
                id: otherButton

                objectName: "questionOther"
                visible: text.length > 0
                size: Button.Small
                text: dialog.question.otherText
                onClicked: dialog.other()
            }
            Button {
                id: keepButton

                objectName: "questionBack"
                size: Button.Small
                text: dialog.question.backText
                onClicked: dialog.close()
            }
        }
    }
}
