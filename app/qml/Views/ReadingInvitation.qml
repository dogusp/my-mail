import QtQuick
import MyMail

// A meeting invitation (DESIGN §3.1): the day, what and when, whether you are free then and the
// answers; once answered, what you said and Change, which brings the answers back; or that the
// meeting was cancelled. One that came by mail also says what the calendar has instead, and whether
// it really is from whoever it names.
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
    // What the calendar has where the mail says something else, a line each.
    required property string differences
    // `warning` when something speaks against the sender, `info` when nobody can tell; empty for neither.
    required property string doubt
    required property string doubtText
    // The mail with the answer was not sent; the words say so.
    required property bool canSendAgain
    // The answer holds although something else changed.
    required property string stays
    // What a guest answered to the user's own meeting: `accepted`, `tentative` or `declined`, and the words.
    required property string guest
    required property string guestText
    // What was asked of the calendar is there, or could not be written.
    required property string calendarDone
    required property string calendarFailed
    // The answer was not sent, and is asked for again.
    required property string timeChanged
    // The words of the button that changes the calendar, and of the one that shows it; empty without them.
    required property string offer
    required property string show
    // The organiser gets the answer, and the calendar didn't take it.
    required property bool canTryCalendar
    // The organiser gets the answer, and the calendar didn't take it; not always can that be tried again.
    required property bool calendarRefused

    // Change was pressed: the answers show again until one is given.
    property bool changing: false
    readonly property bool asks: canAnswer && !cancelled && (answer.length === 0 || changing)

    signal answered(string answer)
    signal proposeRequested(Item button, bool fromKeyboard)
    signal removeRequested()
    signal sendAgainRequested()
    signal takeRequested()
    signal tryCalendarRequested()
    signal showRequested()

    readonly property bool isWarned: canSendAgain || canTryCalendar

    function give(answer: string) {
        const hadFocus = actions.activeFocus
        changing = false
        answered(answer)
        if (hadFocus)
            changeButton.takeKeys(Qt.TabFocusReason)
        gaveByKeyboard = hadFocus
    }

    // The answer came from the keyboard, which has gone nowhere else since.
    property bool gaveByKeyboard: false
    // It is to have the keyboard, but nothing here can take it yet.
    property bool keyboardDue: false

    // The question about the answer is over (DESIGN §3.40). Change had the keyboard before it, and is hidden while an answer is made: the
    // keyboard goes to what can be done now, or to that as soon as it shows.
    function takeKeyboardBack() {
        keyboardDue = false
        if (!gaveByKeyboard || !isKeyboardIdle())
            return
        if (accept.visible)
            accept.takeKeys(Qt.TabFocusReason)
        else if (changeButton.visible)
            changeButton.takeKeys(Qt.TabFocusReason)
        else
            keyboardDue = true
    }

    // Whether the keyboard is at nothing but a scope round this card, or at something hidden in it. The text for a screen reader stands for
    // the whole message.
    function isKeyboardIdle(): bool {
        const now = Window.activeFocusItem
        if (!now || !now.visible || now instanceof ReadingAloud)
            return true
        for (let at = card.parent; at; at = at.parent) {
            if (at === now)
                return true
        }
        return false
    }

    // An answer that is taken back brings the buttons again and hides Change: the keyboard stays at the card.
    onAsksChanged: {
        if (keyboardDue || asks && changeButton.activeFocus)
            Qt.callLater(takeKeyboardBack)
    }

    // Answered with another time, from its panel: the button the keyboard was at goes with the answers.
    property bool actionsHeldFocus: false

    onAnswerTextChanged: {
        const hadFocus = actionsHeldFocus
        changing = false
        actionsHeldFocus = false
        // What was answered shows only once this change has gone everywhere.
        if (hadFocus) {
            gaveByKeyboard = true
            Qt.callLater(focusChange)
        }
    }

    function focusChange() {
        if (!asks && changeButton.visible)
            changeButton.takeKeys(Qt.TabFocusReason)
    }

    // The button that wrote into the calendar goes once it did: the keyboard stays at the card.
    function focusAfterOffer() {
        if (showButton.visible)
            showButton.takeKeys(Qt.TabFocusReason)
        else if (changeButton.visible)
            changeButton.takeKeys(Qt.TabFocusReason)
        else if (accept.visible)
            accept.takeKeys(Qt.TabFocusReason)
    }

    // A line of the card with its sign before it.
    component Line: Item {
        id: line

        property alias glyph: sign.glyph
        property alias signColor: sign.color
        property alias tone: said.tone
        property alias text: said.text

        implicitHeight: said.implicitHeight

        Icon {
            id: sign

            size: Theme.iconRow
            y: Math.round((Theme.textMdLine - height) / 2)
        }

        AnyScriptLabel {
            id: said

            x: Theme.iconRow + Theme.space6
            width: line.width - x
            horizontalAlignment: Text.AlignLeft
            wrapMode: Text.Wrap
            textStyle: Label.Md
        }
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

        Line {
            objectName: "invitationWarning"
            visible: card.doubt === "warning"
            width: parent.width
            glyph: "warning"
            signColor: Theme.warning
            tone: Label.Soft
            text: card.doubtText
        }

        Repeater {
            model: card.differences.length > 0 ? card.differences.split("\n") : []
            delegate: Line {
                required property string modelData

                objectName: "invitationDifference"
                width: parent.width
                glyph: "calendar"
                signColor: Theme.muted
                tone: Label.Muted
                text: modelData
            }
        }

        Line {
            objectName: "invitationStays"
            visible: card.stays.length > 0
            width: parent.width
            glyph: "check"
            signColor: Theme.positive
            tone: Label.Soft
            text: card.stays
        }

        Line {
            objectName: "invitationGuest"
            visible: card.guestText.length > 0
            width: parent.width
            glyph: card.guest === "accepted" ? "check" : card.guest === "declined" ? "window-close" : "info"
            signColor: card.guest === "accepted" ? Theme.positive : card.guest === "declined" ? Theme.negative : Theme.muted
            tone: Label.Soft
            text: card.guestText
        }

        Line {
            objectName: "invitationCalendarDone"
            visible: card.calendarDone.length > 0
            width: parent.width
            glyph: "check"
            signColor: Theme.positive
            tone: Label.Soft
            text: card.calendarDone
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

        Line {
            objectName: "invitationUncertain"
            visible: card.doubt === "info"
            width: parent.width
            glyph: "info"
            signColor: Theme.muted
            tone: Label.Muted
            text: card.doubtText
        }

        Line {
            objectName: "invitationTimeChanged"
            visible: card.timeChanged.length > 0 && card.asks
            width: parent.width
            glyph: "warning"
            signColor: Theme.warning
            tone: Label.Soft
            text: card.timeChanged
        }

        Line {
            objectName: "invitationCalendarFailed"
            visible: card.calendarFailed.length > 0
            width: parent.width
            glyph: "warning"
            signColor: Theme.warning
            tone: Label.Soft
            text: card.calendarFailed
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
                    id: accept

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
                    objectName: "invitationNotTold"
                    height: Theme.control
                    visible: !card.cancelled && (card.isWarned || card.calendarRefused)
                    glyph: visible ? "warning" : ""
                    color: Theme.warning
                }

                Icon {
                    height: Theme.control
                    visible: !card.cancelled && !card.isWarned && !card.calendarRefused && card.answer === "accepted"
                    glyph: visible ? "check" : ""
                    color: Theme.positive
                }

                AnyScriptLabel {
                    objectName: "invitationOutcomeText"
                    width: Math.min(implicitWidth, outcome.width - (card.isWarned || card.calendarRefused ? Theme.icon + Theme.space8 : 0))
                    height: Math.max(Theme.control, implicitHeight)
                    horizontalAlignment: Text.AlignLeft
                    wrapMode: Text.Wrap
                    textStyle: Label.Md
                    tone: Label.Soft
                    text: card.cancelled ? "This meeting was cancelled" : card.answerText
                }

                TextButton {
                    // It goes once the mail is on its way, a moment after it was pressed.
                    property bool heldFocus: false

                    objectName: "sendAnswerAgain"
                    visible: !card.cancelled && card.canSendAgain
                    font.pixelSize: Theme.textMd
                    text: "Send again"
                    Accessible.name: "Send your answer again"
                    onActiveFocusChanged: if (activeFocus || visible) heldFocus = activeFocus
                    onVisibleChanged: {
                        if (visible || !heldFocus)
                            return
                        heldFocus = false
                        // Change comes in its place once this has gone everywhere: the keyboard stays at the card.
                        Qt.callLater(card.focusChange)
                    }
                    onClicked: card.sendAgainRequested()
                }

                TextButton {
                    // As above.
                    property bool heldFocus: false

                    objectName: "tryCalendarAgain"
                    visible: !card.cancelled && card.canTryCalendar
                    font.pixelSize: Theme.textMd
                    text: "Try again"
                    Accessible.name: "Write your answer into your calendar again"
                    onActiveFocusChanged: if (activeFocus || visible) heldFocus = activeFocus
                    onVisibleChanged: {
                        if (visible || !heldFocus)
                            return
                        heldFocus = false
                        Qt.callLater(card.focusChange)
                    }
                    onClicked: card.tryCalendarRequested()
                }

                TextButton {
                    id: changeButton

                    objectName: "changeAnswer"
                    visible: !card.cancelled && card.canAnswer && !card.isWarned
                    font.pixelSize: Theme.textMd
                    text: "Change"
                    Accessible.name: "Change your answer"
                    // Hidden it keeps the keyboard, or loses it without the user's doing.
                    onActiveFocusChanged: if (!activeFocus && visible) card.gaveByKeyboard = false
                    onVisibleChanged: if (visible && card.keyboardDue) Qt.callLater(card.takeKeyboardBack)
                    onClicked: {
                        const hadFocus = activeFocus
                        card.changing = true
                        if (hadFocus)
                            accept.takeKeys(Qt.TabFocusReason)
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

        // What the card does with the calendar besides an answer.
        Item {
            objectName: "invitationCalendar"
            visible: card.offer.length > 0 || card.show.length > 0
            width: parent.width
            implicitHeight: calendarButtons.y + calendarButtons.height

            Flow {
                id: calendarButtons

                y: Theme.space8
                width: parent.width
                spacing: Theme.space8

                Button {
                    id: offerButton

                    // Its words go before it does.
                    property bool heldFocus: false

                    objectName: "calendarOffer"
                    visible: card.offer.length > 0
                    size: Button.Small
                    variant: Button.Primary
                    leftPadding: Theme.space14
                    rightPadding: Theme.space14
                    text: card.offer
                    onActiveFocusChanged: if (activeFocus || visible) heldFocus = activeFocus
                    onVisibleChanged: {
                        if (visible || !heldFocus)
                            return
                        heldFocus = false
                        // What comes in its place shows only once this change has gone everywhere.
                        Qt.callLater(card.focusAfterOffer)
                    }
                    onClicked: card.takeRequested()
                }

                TextButton {
                    id: showButton

                    objectName: "showInCalendar"
                    visible: card.show.length > 0
                    font.pixelSize: Theme.textMd
                    text: card.show
                    onClicked: card.showRequested()
                }
            }
        }
    }

    Accessible.role: Accessible.Grouping
    // In the order they are shown; the sentences end by themselves.
    Accessible.name: "Meeting: " + [title, when, doubt === "warning" ? doubtText : "", differences.replace(/\n/g, ". "),
                                    stays, guestText, calendarDone, asks ? availabilityText : "",
                                    doubt === "info" ? doubtText : "", asks ? timeChanged : "", calendarFailed]
                     .filter(part => part.length > 0).map(part => part.replace(/\.$/, "")).join(". ")
}
