pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A message in its own window (DESIGN §3.26): the reading pane in the frame of the writing window, with the
// subject in its title bar. It has its own `Reading` and commands, so nothing here follows the list. It
// closes when its message is archived, deleted or moved here (the core takes it from the open windows), and
// stays when that happened elsewhere, saying so.
OwnWindow {
    id: window

    // What the window shows and does (ARCHITECTURE §9.13).
    required property var reading
    required property var commands
    required property Component htmlView
    // What its commands open (ARCHITECTURE §9.6): `actions`, `folderPicker`, `categoryPicker`,
    // `timeChoices`, `meetingProposal`, `commandPalette` and `shortcuts`; null where nothing does.
    property var tools: null
    // The answer that is written in it, and what makes the ComposeParts of a draft (§9.7).
    property string replyDraft
    property var partsOf: null
    // Who somebody in it is (§9.15); null where names open nothing.
    property var personCard: null

    readonly property alias pane: readingPane
    // The core has let it go: the window may close.
    property bool released: false

    // Where the keyboard focus goes, for the debug log, as the main window says it.
    onActiveFocusItemChanged: {
        const item = window.activeFocusItem
        Session.focusMoved(item ? item.objectName : "",
                           item ? item.toString().replace(/[_(].*$/, "") : "")
    }

    signal closeRequested()
    // The size the user gave it, for the next one.
    signal resized(int width, int height)
    signal signaturesRequested()

    readonly property ComposeInline reply: readingPane.reply as ComposeInline

    // my-mail quits: the core gets the answer as it is now, and nothing keeps the window.
    function closeForQuit() {
        if (reply)
            reply.view.settle()
        released = true
        close()
    }

    // The answer gets the keyboard, on screen from its start.
    function focusReply() {
        if (!reply)
            return
        reply.view.focusStart()
        // Its height is known after this.
        Qt.callLater(readingPane.showReply)
    }

    // A card keeps the draft it was made for, also while it goes and the next one comes: this is not
    // a property.
    readonly property var replyMade: ({ draftId: "" })
    property bool replying: false

    onReplyDraftChanged: showAnswer()

    function showAnswer() {
        const hadFocus = reply?.activeFocus ?? false
        if (replyDraft.length > 0)
            replyMade.draftId = replyDraft
        replying = replyDraft.length > 0
        if (hadFocus && !replying)
            readingPane.focusReading(Qt.OtherFocusReason)
    }

    firstSize: Qt.size(Theme.messageWindowWidth, Theme.messageWindowHeight)
    leastSize: Qt.size(Theme.messageWindowMinWidth, Theme.messageWindowMinHeight)
    title: reading.subject

    onClosing: (close) => {
        if (released)
            return
        close.accepted = false
        closeRequested()
    }
    Component.onCompleted: {
        showAnswer()
        readingPane.focusReading(Qt.OtherFocusReason)
    }

    onWidthChanged: settled.restart()
    onHeightChanged: settled.restart()

    Timer {
        id: settled

        interval: Theme.typingRest
        onTriggered: if (window.visible && window.visibility === Window.Windowed) window.resized(window.width, window.height)
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.window
        radius: window.rounded ? Theme.radiusCard : 0
        border.width: window.frameWidth
        border.color: Theme.border
    }

    FocusScope {
        anchors.fill: parent
        anchors.margins: window.frameWidth
        focus: true

        ReadingPane {
            id: readingPane

            objectName: "windowReading"
            anchors.fill: parent
            anchors.topMargin: Session.ownTitleBar ? Theme.titleArea : 0
            focus: true
            reading: window.reading
            commands: window.commands
            htmlView: window.htmlView
            // Its lower corners are the window's, inside the frame.
            cornerRadius: window.rounded ? Theme.radiusCard - window.frameWidth : 0
            actions: window.tools?.actions ?? null
            replySlot: window.replying && window.partsOf ? inlineReply : null
            onMoreRequested: (button, byKeyboard) => (overlay.item as ActionsHost)?.openMoreMenu(button, byKeyboard)
            onDatesRequested: (button, byKeyboard) => (overlay.item as ActionsHost)?.openFlagDates(button, byKeyboard)
            onSnoozeRequested: (button, byKeyboard) => (overlay.item as ActionsHost)?.openSnoozeTimes(button, byKeyboard)
            onLeaveRequested: window.closeRequested()
            onProposeRequested: (row, button, byKeyboard) =>
                (overlay.item as ActionsHost)?.openProposal(window.reading, row, button, byKeyboard)
            opensPeople: window.personCard !== null
            onPersonRequested: (row, address, name, place, asker, byKeyboard) =>
                (cardLoader.item as ContactCard)?.showFor(address, name, window.reading.accountOf(row), place, asker, byKeyboard)
        }

        WindowTitle {
            anchors.left: parent.left
            anchors.right: parent.right
            hostWindow: window
        }
    }

    // `Actions` speaks of the message of the window in front: this one keeps what it said of its own.
    Binding {
        target: readingPane
        property: "notes"
        value: window.tools?.actions.notes
        when: window.active && window.tools !== null
        restoreMode: Binding.RestoreNone
    }

    Component {
        id: inlineReply

        ComposeInline {
            id: card

            objectName: "inlineReply"
            maximumHeight: readingPane.visibleHeight - 2 * Theme.space16
            parts: window.partsOf(window.replyMade.draftId, card)
            onSignaturesRequested: window.signaturesRequested()
        }
    }

    Loader {
        id: overlay

        objectName: "windowActions"
        anchors.fill: parent
        active: window.tools !== null
        sourceComponent: ActionsHost {
            listening: window.active
            commands: window.commands
            actions: window.tools.actions
            folderPicker: window.tools.folderPicker
            categoryPicker: window.tools.categoryPicker
            timeChoices: window.tools.timeChoices
            meetingProposal: window.tools.meetingProposal
            commandPalette: window.tools.commandPalette
            shortcuts: window.tools.shortcuts
            messageSource: window.tools.messageSource
            anchorFor: (command) => {
                // The dates belong to the flag's button, and to Snooze's.
                const owner = { "flag-date": "toggle-flag", "snooze-date": "snooze" }[command] ?? command
                return readingPane.toolbar.visible ? readingPane.toolbar.buttonOf(owner) : null
            }
            folderAt: () => -1
        }
    }

    Loader {
        id: cardLoader

        active: window.personCard !== null
        sourceComponent: ContactCard {
            card: window.personCard
        }
    }

    WindowResizeBand {
        anchors.fill: parent
        hostWindow: window
        visible: window.floating
    }

    CommandShortcuts {
        commands: window.commands
        listening: window.active && !((overlay.item as ActionsHost)?.capturing ?? false) && !readingPane.engaged
    }

    Shortcut {
        sequence: "Ctrl+W"
        onActivated: window.closeRequested()
    }
}
