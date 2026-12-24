import QtQuick
import MyMail

// A meeting invitation (DESIGN §3.1): the day, what and when, whether you are free then and the
// answers; once answered, what you said and Change, which brings the answers back; or that the
// meeting was cancelled.
Rectangle {
    id: card

    required property string title
    required property string when
    required property string month
    required property string day
    required property string weekday
    required property string availability
    required property string availabilityText
    required property bool canAnswer
    required property string answer
    required property string answerText
    required property bool canPropose
    required property bool cancelled
    // The cancelled meeting is in the calendar still.
    required property bool canRemove

    // Change was pressed: the answers show again until one is given.
    property bool changing: false
    readonly property bool asks: canAnswer && !cancelled && (answer.length === 0 || changing)

    signal answered(string answer)
    signal proposeRequested(Item button, bool fromKeyboard)
    signal removeRequested()

    function give(answer: string) {
        const hadFocus = actions.activeFocus
        changing = false
        answered(answer)
        if (hadFocus)
            changeButton.forceActiveFocus(Qt.TabFocusReason)
    }

    // Answered with another time, from its panel: the button the keyboard was at goes with the answers.
    property bool actionsHeldFocus: false

    onAnswerTextChanged: {
        const hadFocus = actionsHeldFocus
        changing = false
        actionsHeldFocus = false
        // What was answered shows only once this change has gone everywhere.
        if (hadFocus)
            Qt.callLater(focusChange)
    }

    function focusChange() {
        if (!asks && changeButton.visible)
            changeButton.forceActiveFocus(Qt.TabFocusReason)
    }

    implicitHeight: Math.max(tile.implicitHeight, words.implicitHeight) + 2 * Theme.space14
    radius: Theme.radiusCard
    color: Theme.window
    border.width: Theme.borderWidth
    border.color: Theme.border

    DateTile {
        id: tile

        objectName: "dateTile"
        x: Theme.space16
        y: Theme.space14
        month: card.month
        day: card.day
        weekday: card.weekday
    }

    Column {
        id: words

        anchors.left: tile.right
        anchors.leftMargin: Theme.space14
        anchors.right: parent.right
        anchors.rightMargin: Theme.space16
        y: Theme.space14
        spacing: Theme.space2

        AnyScriptLabel {
            objectName: "invitationTitle"
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            wrapMode: Text.Wrap
            textStyle: Label.Lg
            weight: Theme.weightSemiBold
            text: card.title
        }

        AnyScriptLabel {
            objectName: "invitationWhen"
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            wrapMode: Text.Wrap
            textStyle: Label.Md
            tone: Label.Soft
            text: card.when
        }

        Item {
            visible: card.availabilityText.length > 0 && card.asks
            width: parent.width
            implicitHeight: availabilityLabel.implicitHeight

            Icon {
                objectName: "availabilityIcon"
                y: Math.round((Theme.textMdLine - height) / 2)
                glyph: card.availability === "conflict" ? "warning" : "check"
                color: card.availability === "conflict" ? Theme.warning : Theme.positive
            }

            AnyScriptLabel {
                id: availabilityLabel

                objectName: "invitationAvailability"
                x: Theme.icon + Theme.space6
                width: parent.width - x
                horizontalAlignment: Text.AlignLeft
                wrapMode: Text.Wrap
                textStyle: Label.Md
                tone: card.availability === "conflict" ? Label.Soft : Label.Positive
                text: card.availabilityText
            }
        }

        // The answers, and Propose a new time at the far edge while it fits there.
        FocusScope {
            id: actions

            objectName: "invitationActions"
            visible: card.asks
            onActiveFocusChanged: if (activeFocus || visible) card.actionsHeldFocus = activeFocus
            width: parent.width
            implicitHeight: propose.visible && !fits ? propose.y + propose.height : answers.y + answers.height
            readonly property bool fits: answers.implicitWidth + Theme.space8 + propose.implicitWidth <= width

            Flow {
                id: answers

                y: Theme.space8
                width: parent.width
                spacing: Theme.space8

                Button {
                    objectName: "acceptButton"
                    size: Button.Small
                    variant: Button.Primary
                    leftPadding: Theme.space14
                    rightPadding: Theme.space14
                    text: "Accept"
                    onClicked: card.give("accepted")
                }
                Button {
                    objectName: "maybeButton"
                    size: Button.Small
                    leftPadding: Theme.space14
                    rightPadding: Theme.space14
                    text: "Maybe"
                    onClicked: card.give("tentative")
                }
                Button {
                    objectName: "declineButton"
                    size: Button.Small
                    leftPadding: Theme.space14
                    rightPadding: Theme.space14
                    text: "Decline"
                    onClicked: card.give("declined")
                }
            }

            ToolbarButton {
                id: propose

                objectName: "proposeButton"
                visible: card.canPropose
                // Its words end at the card's padding, or start at it on a line of their own.
                x: actions.fits ? parent.width - width : -leftPadding
                y: actions.fits ? answers.y : answers.y + answers.height + Theme.space4
                text: "Propose a new time"
                onClicked: card.proposeRequested(propose, propose.visualFocus)
            }
        }

        // What was answered, or what became of the meeting.
        Item {
            objectName: "invitationOutcome"
            visible: !card.asks && (card.cancelled || card.answerText.length > 0)
            width: parent.width
            implicitHeight: outcome.y + outcome.height

            Flow {
                id: outcome

                y: Theme.space8
                width: parent.width
                spacing: Theme.space8

                Icon {
                    height: Theme.control
                    visible: !card.cancelled && card.answer === "accepted"
                    glyph: visible ? "check" : ""
                    color: Theme.positive
                }

                Label {
                    objectName: "invitationOutcomeText"
                    height: Math.max(Theme.control, implicitHeight)
                    textStyle: Label.Md
                    tone: Label.Soft
                    text: card.cancelled ? "This meeting was cancelled" : card.answerText
                }

                TextButton {
                    id: changeButton

                    objectName: "changeAnswer"
                    visible: !card.cancelled && card.canAnswer
                    font.pixelSize: Theme.textMd
                    text: "Change"
                    Accessible.name: "Change your answer"
                    onClicked: {
                        const hadFocus = activeFocus
                        card.changing = true
                        if (hadFocus)
                            answers.children[0].forceActiveFocus(Qt.TabFocusReason)
                    }
                }

                TextButton {
                    objectName: "removeFromCalendar"
                    visible: card.cancelled && card.canRemove
                    font.pixelSize: Theme.textMd
                    text: "Remove from calendar"
                    onClicked: card.removeRequested()
                }
            }
        }
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: "Meeting: " + [title, when, asks ? availabilityText : ""].filter(part => part.length > 0).join(". ")
}
