pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// "Open a shared calendar…" (DESIGN §3.27): whose calendar, and what comes of asking for it. The core (`SharedCalendar`) knows at
// which step it is: the question (`form`), the permission in the browser (`waiting`), only busy times (`busy`) or no way in
// (`refused`), and writes every word but the fixed ones of the form.
//
// Nothing in the app opens it yet: it waits for the core to ask for a colleague's calendar.
Dialog {
    id: dialog

    // `SharedCalendar` and the `Suggestions` for its field.
    required property var shared
    required property var suggestions

    readonly property bool asks: shared.state === "form"
    readonly property bool wanted: shared.state.length > 0

    function choose(row: int) {
        suggestions.accept(row)
        input.forceActiveFocus(Qt.OtherFocusReason)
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
        (asks ? input : answers.first ?? closeButton).forceActiveFocus(keyboardFocus ? Qt.TabFocusReason : Qt.OtherFocusReason)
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

    readonly property alias input: whose.input
    readonly property alias completion: completion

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
                    text: dialog.shared.address
                    input.onTextEdited: {
                        dialog.shared.setAddress(input.text)
                        dialog.suggestions.search("calendar", input.text)
                        completion.marked = 0
                    }

                    Keys.onPressed: (event) => {
                        const plain = (event.modifiers & ~Qt.KeypadModifier) === 0
                        const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                        event.accepted = true
                        if (plain && completion.visible && event.key === Qt.Key_Down)
                            completion.mark(completion.marked + 1)
                        else if (plain && completion.visible && event.key === Qt.Key_Up)
                            completion.mark(completion.marked - 1)
                        else if (plain && completion.visible && event.key === Qt.Key_Escape)
                            dialog.suggestions.clear()
                        else if (plain && completion.visible && enter)
                            completion.take(completion.marked)
                        else if (plain && enter)
                            dialog.shared.open()
                        else
                            event.accepted = false
                    }

                    Completion {
                        id: completion

                        input: whose.input
                        people: dialog.suggestions
                        moreText: dialog.shared.directoryText
                        onTaken: (row) => dialog.choose(row)
                        onMoreRequested: dialog.shared.searchDirectory()
                    }
                }
                CalendarNotice {
                    width: parent.width
                    onPane: true
                    notice: ({ icon: "lock", text: dialog.shared.permissionText })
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
                Row {
                    visible: dialog.shared.waitingText.length > 0
                    spacing: Theme.space10

                    Spinner {
                        id: spinner

                        anchors.verticalCenter: parent.verticalCenter
                    }
                    Label {
                        objectName: "sharedWaiting"
                        tone: Label.Muted
                        text: dialog.shared.waitingText
                    }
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
}
