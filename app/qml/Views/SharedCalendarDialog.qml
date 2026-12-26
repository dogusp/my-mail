pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// "Open a shared calendar…" (DESIGN §3.27): whose calendar, and what comes of asking for it. The core (`SharedCalendar`) knows at
// which step it is: the question (`form`), the permission in the browser (`waiting`), only busy times (`busy`) or no way in
// (`refused`), and writes every word but the fixed ones of the form. It opens and closes the dialog.
Dialog {
    id: dialog

    // `SharedCalendar`, whose rows are the people under the field.
    required property var shared

    // Only the later steps have a title of their own, which stays while it closes.
    readonly property bool asks: shared.title.length === 0
    readonly property bool wanted: shared.state.length > 0

    function choose(row: int) {
        const kind = matches.kindOf(row)
        if (kind === "searching" || kind === "nobody")
            return
        // The company's directory answers in this list.
        if (kind === "ask-directory")
            matches.goTo(row)
        shared.accept(row)
        input.forceActiveFocus(Qt.OtherFocusReason)
    }

    Connections {
        target: dialog.shared

        function onAnnouncement(text: string) {
            dialog.contentItem.Accessible.announce(text)
        }
        // The later steps are read out as they come.
        function onWaitingTextChanged() {
            if (dialog.visible && dialog.asks && dialog.shared.waitingText.length > 0)
                dialog.contentItem.Accessible.announce(dialog.shared.waitingText)
        }
    }

    onWantedChanged: {
        if (!wanted)
            close()
        else if (!visible)
            shared.byKeyboard ? openFromKeyboard() : openFromPointer()
    }
    Component.onCompleted: if (wanted) open()
    // Esc or Close, whatever step it was at.
    onClosed: if (wanted) shared.close()

    // Another step has other buttons: the keyboard goes to the one that is meant.
    readonly property string stage: shared.state
    onStageChanged: if (visible && wanted) Qt.callLater(dialog.goOn)
    function goOn() {
        if (!visible || !wanted)
            return
        initialHold?.rest()
        const next = asks ? input : answers.first ?? closeButton
        next.forceActiveFocus(keyboardFocus ? Qt.TabFocusReason : Qt.OtherFocusReason)
        if (!asks)
            contentItem.Accessible.announce([shared.title, shared.words].join(" "))
    }

    objectName: "sharedCalendar"
    title: asks ? "Open a shared calendar" : shared.title
    preferredWidth: Theme.scaled(asks ? Theme.questionLarge : Theme.repeatPanelWidth)
    leftPadding: asks ? Theme.space22 : Theme.space20
    rightPadding: leftPadding
    topPadding: Theme.space16
    bottomPadding: Theme.space20
    initialFocusItem: asks ? input : answers.first
    initialHold: asks ? null : answers.firstHold

    readonly property alias input: whose.input
    readonly property alias completion: matches

    function focusIsIn(item: Item): bool {
        for (let one = item; one; one = one.parent) {
            if (one === sheet.contentItem)
                return true
        }
        return false
    }

    contentItem: FocusScope {
        implicitHeight: sheet.contentHeight

        // Large text in a small window: it scrolls, and what gets the keyboard comes into sight.
        Flickable {
            id: sheet

            readonly property Item focused: dialog.visible ? Window.activeFocusItem : null

            objectName: "sharedSheet"
            anchors.fill: parent
            // Room for the focus ring, which stands outside what it is round.
            anchors.margins: -Theme.space4
            contentWidth: width
            contentHeight: dialog.asks ? form.implicitHeight : outcome.implicitHeight
            topMargin: Theme.space4
            bottomMargin: Theme.space4
            boundsBehavior: Flickable.StopAtBounds
            interactive: contentHeight + topMargin + bottomMargin > height + 1
            clip: interactive

            onFocusedChanged: {
                if (!interactive || !focused || !dialog.focusIsIn(focused))
                    return
                const top = focused.mapToItem(contentItem, 0, 0).y
                const end = top + focused.height + Theme.space4
                if (top - Theme.space4 < contentY)
                    contentY = top - Theme.space4
                else if (end > contentY + height)
                    contentY = end - height
            }

            T.ScrollBar.vertical: ScrollBar {}

            Column {
                id: form

                visible: dialog.asks
                x: Theme.space4
                width: sheet.width - 2 * x
                spacing: Theme.space14

                Column {
                    visible: dialog.shared.accounts.length > 1
                    width: parent.width
                    spacing: Theme.space4

                    Label {
                        textStyle: Label.Sm
                        tone: Label.Muted
                        text: "Account"
                        Accessible.ignored: true
                    }
                    DropDown {
                        objectName: "sharedAccount"
                        width: parent.width
                        menuWidth: width
                        menuLeft: true
                        name: "Account"
                        choices: dialog.shared.accounts
                        currentIndex: dialog.shared.account
                        onChosen: (index) => dialog.shared.setAccount(index)
                    }
                }
                TextField {
                    id: whose

                    objectName: "sharedWhose"
                    width: parent.width
                    label: "Whose calendar?"
                    placeholder: "Name or address"
                    problem: dialog.shared.problem
                    // The core has it said, each time it is asked.
                    saysProblem: false
                    text: dialog.shared.address
                    input.onTextEdited: {
                        dialog.shared.setAddress(input.text)
                        matches.restart()
                    }

                    Keys.onPressed: (event) => {
                        const plain = (event.modifiers & ~Qt.KeypadModifier) === 0
                        const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                        event.accepted = true
                        matches.follow()
                        if (plain && matches.takes && enter)
                            dialog.choose(matches.marked)
                        else if (plain && enter && matches.waits)
                            // The answer is on its way: what was typed stays until it is here.
                            return
                        else if (plain && matches.visible && event.key === Qt.Key_Down)
                            matches.mark(matches.takes ? matches.marked + 1 : matches.marked)
                        else if (plain && matches.visible && event.key === Qt.Key_Up)
                            matches.mark(matches.marked - 1)
                        else if (plain && matches.visible && event.key === Qt.Key_Escape)
                            dialog.shared.clear()
                        else if (plain && enter)
                            dialog.shared.open()
                        else
                            event.accepted = false
                    }

                    Completion {
                        id: matches

                        input: whose.input
                        people: dialog.shared
                        onTaken: (row) => dialog.choose(row)
                    }
                }
                CalendarNotice {
                    width: parent.width
                    onPane: true
                    notice: ({ icon: "lock", text: dialog.shared.permissionText })
                }
                Waiting {
                    objectName: "sharedAsking"
                    text: dialog.shared.waitingText
                }
                Flow {
                    width: parent.width
                    layoutDirection: Qt.RightToLeft
                    spacing: Theme.space8

                    Button {
                        id: cancel

                        objectName: "sharedCancel"
                        size: Button.Small
                        text: "Cancel"
                        KeyNavigation.backtab: openButton
                        onClicked: dialog.close()
                    }
                    Button {
                        id: openButton

                        objectName: "sharedOpen"
                        size: Button.Small
                        variant: Button.Primary
                        enabled: dialog.shared.canOpen
                        text: "Open"
                        KeyNavigation.tab: cancel
                        onClicked: dialog.shared.open()
                    }
                }
                Label {
                    width: parent.width
                    textStyle: Label.Sm
                    tone: Label.Muted
                    wrapMode: Text.Wrap
                    text: "Other calendars that a colleague shares, beside their main one, come here by themselves once you accept them in Outlook."
                }
            }

            Column {
                id: outcome

                visible: !dialog.asks
                x: Theme.space4
                width: sheet.width - 2 * x
                spacing: Theme.space14

                Row {
                    visible: dialog.shared.personName.length > 0
                    width: parent.width
                    spacing: Theme.space10

                    Avatar {
                        id: avatar

                        size: Theme.avatarMd
                        textSize: Theme.textSm
                        initials: dialog.shared.personInitials
                    }
                    Column {
                        width: parent.width - avatar.width - parent.spacing
                        anchors.verticalCenter: parent.verticalCenter

                        AnyScriptLabel {
                            objectName: "sharedPerson"
                            width: parent.width
                            horizontalAlignment: Text.AlignLeft
                            textStyle: Label.Base
                            weight: Theme.weightMedium
                            text: dialog.shared.personName
                            elide: Text.ElideRight
                        }
                        Label {
                            width: parent.width
                            textStyle: Label.Sm
                            tone: Label.Muted
                            text: dialog.shared.personAddress
                            elide: Text.ElideMiddle
                        }
                    }
                }
                AnyScriptLabel {
                    objectName: "sharedWords"
                    width: parent.width
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Paragraph
                    tone: Label.Soft
                    text: dialog.shared.words
                    wrapMode: Text.Wrap
                }
                Waiting {
                    objectName: "sharedWaiting"
                    text: dialog.shared.waitingText
                }
                CalendarActions {
                    id: answers

                    objectName: "sharedAnswers"
                    width: parent.width
                    actions: dialog.shared.actions
                    onChosen: (id) => dialog.shared.act(id)
                }
            }
        }
    }

    // The server, or the browser, has not answered.
    component Waiting: Row {
        id: line

        property string text

        visible: text.length > 0
        spacing: Theme.space10

        Spinner {
            anchors.verticalCenter: parent.verticalCenter
        }
        Label {
            tone: Label.Muted
            text: line.text
        }
    }
}
