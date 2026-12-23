pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A message in its own window (DESIGN §3.26): the reading pane in the frame of the writing window, with the
// subject in its title bar. It has its own `Reading` and commands, so nothing here follows the list. It
// closes when its message is archived, deleted or moved here (the core takes it from the open windows), and
// stays when that happened elsewhere, saying so.
Window {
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

    readonly property bool floating: Session.ownTitleBar && visibility !== Window.Maximized && visibility !== Window.FullScreen
    readonly property bool rounded: floating && Session.compositing
    readonly property int frameWidth: floating ? Theme.borderWidth : 0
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

    width: Theme.messageWindowWidth
    height: Theme.messageWindowHeight
    minimumWidth: Theme.messageWindowMinWidth
    minimumHeight: Theme.messageWindowMinHeight
    title: reading.subject
    // With the desktop's title bar the desktop draws the frame, the subject and the buttons.
    flags: Session.ownTitleBar ? Qt.Window | Qt.FramelessWindowHint : Qt.Window
    color: Theme.none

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
            anchors.topMargin: Session.ownTitleBar ? Theme.headerHeight : 0
            focus: true
            reading: window.reading
            commands: window.commands
            htmlView: window.htmlView
            actions: window.tools?.actions ?? null
            replySlot: window.replying && window.partsOf ? inlineReply : null
            onMoreRequested: (button, byKeyboard) => (overlay.item as ActionsHost)?.openMoreMenu(button, byKeyboard)
            onDatesRequested: (button, byKeyboard) => (overlay.item as ActionsHost)?.openFlagDates(button, byKeyboard)
            onSnoozeRequested: (button, byKeyboard) => (overlay.item as ActionsHost)?.openSnoozeTimes(button, byKeyboard)
            onLeaveRequested: window.closeRequested()
            onProposeRequested: (row, button, byKeyboard) =>
                (overlay.item as ActionsHost)?.openProposal(window.reading, row, button, byKeyboard)
        }

        Item {
            visible: Session.ownTitleBar
            anchors.left: parent.left
            anchors.right: parent.right
            height: Theme.headerHeight

            WindowDragArea {
                anchors.fill: parent
                hostWindow: window
                onDoubleTapped: buttons.toggleMaximized()
            }

            AnyScriptLabel {
                objectName: "windowTitle"
                anchors.fill: parent
                anchors.leftMargin: Theme.titleButtonsZone + Theme.space12
                anchors.rightMargin: Theme.titleButtonsZone + Theme.space12
                horizontalAlignment: Text.AlignHCenter
                textStyle: Label.Md
                tone: Label.Soft
                text: window.title
                elide: Text.ElideRight
                Accessible.role: Accessible.TitleBar
            }

            WindowButtons {
                id: buttons

                anchors.right: parent.right
                anchors.rightMargin: Theme.space6
                anchors.verticalCenter: parent.verticalCenter
                hostWindow: window
                closeText: "Close"
            }

            Rectangle {
                width: parent.width
                height: Theme.borderWidth
                anchors.bottom: parent.bottom
                color: Theme.border
            }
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

    WindowResizeBand {
        anchors.fill: parent
        hostWindow: window
        visible: window.floating
    }

    CommandShortcuts {
        commands: window.commands
        listening: window.active && !((overlay.item as ActionsHost)?.capturing ?? false)
    }

    Shortcut {
        sequence: "Ctrl+W"
        onActivated: window.closeRequested()
    }
}
