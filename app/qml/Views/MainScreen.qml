pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import MyMail

// The main window's content (DESIGN §3.1): the header, the folder pane, the message list, the
// reading area and the status bar, on the window's own surface; the agenda and the chosen meeting stand
// in the list's and the reading area's places while it shows the calendar (§3.15). The core's objects are handed in
// (ARCHITECTURE §9.3); what this view keeps is only where things are and where the keyboard is.
//
// Widths: the panes have the widths the user gave them, inside their limits, and give way before
// the reading area gets narrower than its minimum. Without the reading pane, or where there is room for one
// pane only, the list has that room too, and a message that is opened stands in its place until one goes back;
// the core knows which of the two it is (`MainView`). In a window narrower than `folderPaneAutoHide`
// the folder list hides itself; its button then shows it over the message list, until a folder
// is chosen, Esc is pressed or something else is clicked.
//
// F6 and Shift+F6 go round the panes: folders, list, message, header, and the toast while one shows; each
// gets the focus where it was left.
FocusScope {
    id: screen

    required property var hostWindow
    required property var folders
    required property var messages
    required property var reading
    required property var status
    required property var commands
    required property var mainView
    required property var signIn
    required property var agenda
    required property var agendaDetails
    required property var nextMeeting
    required property var search
    required property var searchDates
    // What is done to messages and folders, and what it opens (ARCHITECTURE §9.6).
    required property var actions
    required property var folderPicker
    required property var categoryPicker
    required property var timeChoices
    required property var meetingProposal
    required property var commandPalette
    required property var shortcuts
    required property var messageSource
    // What is written and what waits to go out, and what makes the ComposeParts of a draft (§9.7).
    required property var compose
    required property var outbox
    required property var partsOf
    // What the window reminds of and teaches (§9.13).
    required property var notices
    // Another window is in front: the commands are that one's.
    property bool commandsElsewhere: false
    // Draws an HTML body (ARCHITECTURE §9.5).
    property Component htmlView: Component { MailBodyView {} }
    // The window's ToastHost, for F6; null when there is none.
    property var toastHost: null
    // Whether the keys are for this screen; not while a dialog is open over it.
    property bool listening: true

    // "mail" or "calendar": what stands beside the folders.
    property string place: "mail"
    readonly property bool calendar: place === "calendar"
    // The results stand in the list's place, over the mail; closing them goes back to where one was.
    readonly property bool searching: search.active
    property bool searchedFromCalendar: false
    // The outbox does, too; a search stands over it.
    readonly property bool outboxShown: outbox.shown && !searching && !calendar

    signal settingsRequested()
    // The settings at one of them, or at an account.
    signal settingRequested(string settingId)
    signal accountSettingsRequested(string accountId)
    // The sign-in card is wanted in a dialog: for a new account, or again for one whose sign-in
    // has been started.
    signal signInRequested(bool newAccount)
    // "Server settings" over the list.
    signal serversRequested(string accountId)
    // "Show me how" for links to addresses.
    signal mailLinkHelpRequested()

    // --- Widths ------------------------------------------------------------------------------------

    readonly property bool onePane: hostWindow.width < Theme.onePaneBelow
    // Whether what is chosen is shown beside the list. The calendar has its meetings there in every case.
    readonly property bool paneBeside: calendar || (mainView.readingPaneShown && !onePane)
    // A message stands in the list's place.
    readonly property bool messageOpened: mainView.messageOpened && !paneBeside
    readonly property bool narrow: hostWindow.width < (paneBeside ? Theme.folderPaneAutoHide : Theme.onePaneBelow)
    // Shown over the list in a narrow window.
    property bool folderOverlay: false
    readonly property bool foldersShown: narrow ? folderOverlay : mainView.folderPaneShown
    readonly property real paneRoom: paneBeside ? Theme.readingPaneMin : 0
    readonly property real folderRoom: narrow ? Theme.folderPaneMax
        : Math.min(Theme.folderPaneMax, width - Theme.listPaneMin - paneRoom)
    readonly property real folderWidth: Math.max(Theme.folderPaneMin,
        Math.min(folderRoom, mainView.folderPaneWidth || Theme.folderPaneWidth))
    readonly property real listX: narrow ? 0 : Math.round(folderWidth * folderReveal)
    readonly property real listRoom: Math.min(Theme.listPaneMax, width - listX - paneRoom)
    readonly property real listWidth: !paneBeside ? width - listX : Math.max(Theme.listPaneMin,
        Math.min(listRoom, mainView.listPaneWidth || Theme.listPaneWidth))
    // How much of the folder pane is out: 0 hidden, 1 shown.
    property real folderReveal: foldersShown ? 1 : 0

    Behavior on folderReveal {
        enabled: Theme.moveSlow > 0

        NumberAnimation {
            duration: Theme.moveSlow
            easing.type: screen.foldersShown ? Theme.easeIn : Theme.easeOut
        }
    }

    onNarrowChanged: folderOverlay = false

    function toggleFolders() {
        const hadFocus = folderPane.activeFocus
        if (narrow) {
            folderOverlay = !folderOverlay
            if (folderOverlay)
                folderPane.focusTree(Qt.ShortcutFocusReason)
        } else {
            mainView.setFolderPaneShown(!mainView.folderPaneShown)
        }
        if (hadFocus && !foldersShown)
            focusMain(Qt.ShortcutFocusReason)
    }

    function closeOverlay(reason: int) {
        if (!folderOverlay)
            return
        folderOverlay = false
        focusMain(reason)
    }

    // --- A message in the list's place ----------------------------------------------------------------

    // Why the keyboard goes along when the one takes the other's place.
    property int moveReason: Qt.OtherFocusReason
    // It goes to the list wherever it is now: a folder was opened with Enter.
    property bool moveOn: false

    onOnePaneChanged: tellOnePane()
    onPaneBesideChanged: Qt.callLater(keepFocus)
    onMessageOpenedChanged: Qt.callLater(followMessage)

    function tellOnePane() {
        mainView.setOnePane(onePane, paneOf(focusItem) === "reading")
    }

    function followMessage() {
        const at = paneOf(focusItem)
        const left = messageOpened ? "list" : paneBeside ? "" : "reading"
        if (visible && listening && (moveOn || !focusItem?.visible || at === "" || at === left))
            focusMain(moveReason)
        moveReason = Qt.OtherFocusReason
        moveOn = false
    }

    // Enter on a row: the keyboard goes to its message.
    function openMessage() {
        if (paneBeside) {
            focusReading(Qt.TabFocusReason)
            return
        }
        // Several are chosen: none of them is the one.
        if (actions.count > 0 && !searching && !outboxShown)
            return
        moveReason = Qt.TabFocusReason
        if (searching)
            search.clickRow(search.currentRow)
        else if (outboxShown)
            outbox.openRow(outbox.currentRow)
        else
            messages.clickRow(messages.currentRow)
    }

    // Down in the search field: to the results, also when one of them covers the others.
    function goToResults() {
        moveOn = messageOpened
        if (messageOpened)
            leaveMessage(Qt.TabFocusReason)
        else
            results.focusResults(Qt.TabFocusReason)
    }

    // Esc, the arrow or Alt+Left in a message: back to its row.
    function leaveMessage(reason: int) {
        if (messageOpened) {
            moveReason = reason
            mainView.backToList()
        } else {
            focusList(reason)
        }
    }

    // A row was clicked, and its message may cover it now: the second press of a double click still counts
    // for the row.
    function rowClicked(at: point) {
        moveReason = Qt.OtherFocusReason
        if (paneBeside)
            return
        secondPress.at = secondPress.mapFromItem(null, at.x, at.y)
        secondPressTime.restart()
    }

    function openWindow() {
        if (outboxShown)
            outbox.act("edit")
        else if (searching ? !search.openDraft(search.currentRow) : !messages.openDraft(messages.currentRow))
            commands.run("open-window")
        mainView.backToList()
    }

    readonly property string backText: !messageOpened ? "" : searching ? "Back to the results"
        : outboxShown ? "Back to Outbox" : "Back to " + messages.title

    // Qt keeps it from the window while a panel has the keyboard.
    Shortcut {
        sequence: "Alt+Left"
        enabled: screen.messageOpened && screen.visible && screen.listening && !screen.commandsElsewhere
        onActivated: screen.leaveMessage(Qt.ShortcutFocusReason)
    }

    // The Mac's way back (DESIGN §4.7).
    Shortcut {
        sequence: "Ctrl+["
        enabled: OwnKeys.mac && screen.messageOpened && screen.visible && screen.listening && !screen.commandsElsewhere
        onActivated: screen.leaveMessage(Qt.ShortcutFocusReason)
    }

    // --- Mail and calendar -------------------------------------------------------------------------

    // The keys go to what is shown; without a ring until one is pressed.
    function show(place: string) {
        if (searching) {
            searchedFromCalendar = place === "calendar"
            search.close()
            focusMain(Qt.OtherFocusReason)
        }
        if (screen.place === place) {
            closeOverlay(Qt.OtherFocusReason)
            return
        }
        folderOverlay = false
        screen.place = place
        focusMain(Qt.OtherFocusReason)
    }

    onSearchingChanged: {
        if (searching) {
            searchedFromCalendar = calendar
            place = "mail"
        } else if (searchedFromCalendar) {
            searchedFromCalendar = false
            place = "calendar"
        }
        // The results may go with the keyboard on them (a folder was opened with a key).
        if (!searching)
            Qt.callLater(keepFocus)
    }

    // A dialog closed over it. What had the keyboard before may be gone (the results of an account that
    // was removed there); the dialog leaves it to the window then, where no key does anything.
    onListeningChanged: {
        if (listening)
            leftFocus.start()
    }

    // Not callLater: it would still come when the window is closed for good right after.
    Timer {
        id: leftFocus

        interval: 0
        onTriggered: {
            const item = screen.focusItem
            if (!item || !item.visible || screen.within(screen, item))
                screen.keepFocus()
        }
    }

    function keepFocus() {
        // An item that is hidden keeps the focus it has.
        if (visible && listening && (paneOf(focusItem) === "" || !focusItem.visible))
            focusMain(Qt.OtherFocusReason)
    }

    // On what stands beside the folders.
    function focusMain(reason: int) {
        if (messageOpened)
            focusReading(reason)
        else
            focusList(reason)
    }

    function focusList(reason: int) {
        if (searching)
            results.focusResults(reason)
        else if (calendar)
            agendaList.focusList(reason)
        else if (outboxShown)
            outboxList.forceActiveFocus(reason)
        else
            messageList.focusList(reason)
    }

    function focusReading(reason: int) {
        if (calendar)
            meetingPane.focusPane(reason)
        else if (outboxShown)
            outboxMessage.focusPane(reason)
        else
            readingPane.focusReading(reason)
    }

    // --- Panes and the keyboard --------------------------------------------------------------------

    // Where the focus was last in each pane, by its name.
    property var lastFocus: ({})
    readonly property Item focusItem: Window.activeFocusItem

    onFocusItemChanged: {
        const name = paneOf(focusItem)
        if (name.length > 0)
            lastFocus[name] = focusItem
        // What had it is gone and left it to the screen, where no key does anything.
        if (focusItem === screen)
            leftFocus.start()
    }

    function within(item: Item, ancestor: Item): bool {
        for (let at = item; at; at = at.parent) {
            if (at === ancestor)
                return true
        }
        return false
    }

    function paneOf(item: Item): string {
        if (toastHost && toastHost.toast.holdsFocus)
            return "toast"
        if (!item)
            return ""
        return within(item, folderPane) ? "folders"
             : within(item, messageList) || within(item, agendaList)
               || within(item, results) || within(item, outboxList) ? "list"
             : within(item, readingPane) || within(item, meetingPane)
               || within(item, outboxMessage) ? "reading"
             : within(item, header) ? "header" : ""
    }

    function focusPane(name: string) {
        if (name === "toast") {
            toastHost.focusToast()
            return
        }
        const last = lastFocus[name]
        if (last && last.visible && last.enabled)
            last.forceActiveFocus(Qt.TabFocusReason)
        else if (name === "folders")
            folderPane.focusTree(Qt.TabFocusReason)
        else if (name === "list")
            focusList(Qt.TabFocusReason)
        else if (name === "reading")
            focusReading(Qt.TabFocusReason)
        else
            header.focusFirst(Qt.TabFocusReason)
    }

    function cyclePanes(step: int) {
        const panes = []
        if (foldersShown)
            panes.push("folders")
        if (!messageOpened)
            panes.push("list")
        if (paneBeside || messageOpened)
            panes.push("reading")
        panes.push("header")
        if (toastHost && toastHost.toast.opened)
            panes.push("toast")
        const at = panes.indexOf(paneOf(focusItem))
        const next = at < 0 ? (step > 0 ? 0 : panes.length - 1)
                            : (at + step + panes.length) % panes.length
        focusPane(panes[next])
    }

    // Where the keyboard is when the window opens (§4.3): on the list.
    function focusStart() {
        focusList(Qt.OtherFocusReason)
    }

    CommandShortcuts {
        objectName: "commandShortcuts"
        commands: screen.commands
        listening: screen.visible && screen.listening && !host.capturing
        onUsed: (commandId) => screen.notices.keyUsed(commandId)
    }

    // The commands whose effect is in the window itself; the core does the others.
    Connections {
        target: screen.commands
        enabled: !screen.commandsElsewhere

        function onRequested(commandId: string) {
            switch (commandId) {
            case "toggle-folders": screen.toggleFolders(); break
            case "next-pane": screen.cyclePanes(1); break
            case "previous-pane": screen.cyclePanes(-1); break
            case "open-settings": screen.settingsRequested(); break
            case "main-menu": screen.toggleMainMenu(true); break
            case "automatic-replies": screen.settingRequested("Automatic replies"); break
            case "new-version": screen.settingRequested("About/version"); break
            case "about": screen.settingRequested("About"); break
            case "add-account": screen.addAccount(); break
            case "search": header.focusSearch(Qt.ShortcutFocusReason); break
            case "show-mail": screen.show("mail"); break
            case "show-calendar": screen.show("calendar"); break
            }
        }
    }

    Connections {
        target: screen.actions

        function onAccountRequested(command: string, accountId: string) {
            if (command === "account-settings") {
                screen.accountSettingsRequested(accountId)
                return
            }
            if (command === "automatic-replies") {
                // The core shows this account's there.
                screen.settingRequested("Automatic replies")
                return
            }
            screen.signIn.signInAgain(accountId)
            screen.signInRequested(false)
        }
    }

    Connections {
        target: screen.commandPalette

        function onSettingRequested(settingId: string) {
            screen.settingRequested(settingId)
        }
    }

    function toggleMainMenu(byKeyboard: bool) {
        host.toggleMainMenu(header.menuButton, byKeyboard)
    }

    function addAccount() {
        signInRequested(true)
    }

    // Esc puts what is being dragged back.
    Shortcut {
        sequence: "Esc"
        enabled: host.drag.active
        onActivated: host.drag.cancel()
    }

    // --- The outbox and the reply in the reading pane ----------------------------------------------

    onOutboxShownChanged: {
        // The keyboard may be on what leaves.
        if (paneOf(focusItem) !== "folders")
            Qt.callLater(keepFocus)
    }

    // A reply is written above what is read. The draft its card is made for is not a property: a card
    // keeps the one it was made for, also while it goes and the next one comes.
    property bool replying: false
    readonly property var replyMade: ({ draftId: "" })
    readonly property ComposeInline reply: readingPane.reply as ComposeInline

    // my-mail quits: the core gets the reply as it is now.
    function settleReply() {
        if (reply)
            reply.view.settle()
    }

    function showReply() {
        if (compose.inlineDraft.length > 0)
            replyMade.draftId = compose.inlineDraft
        replying = compose.inlineDraft.length > 0
    }

    Component.onCompleted: {
        if (onePane)
            tellOnePane()
        showReply()
    }

    Connections {
        target: screen.compose

        function onInlineDraftChanged() {
            const hadFocus = screen.reply !== null && screen.reply.activeFocus
            screen.showReply()
            if (hadFocus)
                Qt.callLater(screen.keepFocus)
        }

        function onRaiseRequested(draftId: string) {
            if (draftId !== screen.compose.inlineDraft || !screen.reply)
                return
            screen.show("mail")
            screen.reply.view.focusStart()
            // Its height is known after this.
            Qt.callLater(readingPane.showReply)
        }
    }

    Component {
        id: inlineReply

        ComposeInline {
            id: card

            objectName: "inlineReply"
            maximumHeight: readingPane.visibleHeight - 2 * Theme.space16
            parts: screen.partsOf(screen.replyMade.draftId, card)
            onSignaturesRequested: screen.settingRequested("Writing")
        }
    }

    // --- The window, top to bottom ----------------------------------------------------------------

    MainHeader {
        id: header

        objectName: "mainHeader"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        hostWindow: screen.hostWindow
        commands: screen.commands
        foldersShown: screen.foldersShown
        search: screen.search
        resultsStart: results.start
        menuOpen: host.mainMenuOpen
        hasReadingPane: !screen.calendar
        readingShown: screen.mainView.readingPaneShown
        onReadingToggled: screen.mainView.setReadingPaneShown(!screen.mainView.readingPaneShown)
        onFoldersToggled: screen.toggleFolders()
        onMenuRequested: (byKeyboard) => screen.toggleMainMenu(byKeyboard)
        onResultsRequested: screen.goToResults()
        onBackRequested: screen.focusMain(Qt.TabFocusReason)
    }

    Item {
        id: panes

        objectName: "panes"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: header.bottom
        anchors.bottom: statusBar.top
        clip: true

        // Casts the shadow of the folder pane while it floats over the list (§2.9).
        RectangularShadow {
            objectName: "overlayShadow"
            visible: screen.narrow && folderPane.visible
            z: 2
            anchors.fill: folderPane
            offset: Qt.vector2d(Theme.shadowPopupOffsetX, Theme.shadowPopupOffsetY)
            blur: Theme.shadowPopupBlur
            color: Theme.shadowPopupColor
        }

        FolderPane {
            id: folderPane

            objectName: "folderPane"
            z: screen.narrow ? 3 : 0
            x: Math.round(-width * (1 - screen.folderReveal))
            width: screen.folderWidth
            height: parent.height
            visible: screen.folderReveal > 0
            enabled: screen.foldersShown
            folders: screen.folders
            commands: screen.commands
            signIn: screen.signIn
            nextMeeting: screen.nextMeeting
            actions: screen.actions
            dropRow: host.dropRow
            onMenuRequested: (row, item, at, byKeyboard) => host.openFolderMenu(row, item, at, byKeyboard)
            calendar: screen.calendar
            onFolderOpened: (byKeyboard) => {
                // The message in the list's place goes with it, when the core has heard.
                screen.moveReason = byKeyboard ? Qt.TabFocusReason : Qt.OtherFocusReason
                screen.searchedFromCalendar = false
                screen.search.close()
                screen.place = "mail"
                if (screen.folderOverlay)
                    screen.closeOverlay(byKeyboard ? Qt.TabFocusReason : Qt.MouseFocusReason)
                else if (byKeyboard && screen.messageOpened)
                    screen.moveOn = true
                else if (byKeyboard)
                    screen.focusList(Qt.TabFocusReason)
            }
            onSignInRequested: screen.signInRequested(false)

            Keys.onEscapePressed: (event) => {
                event.accepted = screen.folderOverlay
                screen.closeOverlay(Qt.TabFocusReason)
            }

            Rectangle {
                objectName: "overlayEdge"
                visible: screen.narrow
                anchors.right: parent.right
                width: Theme.borderWidth
                height: parent.height
                color: Theme.borderStrong
            }
        }

        // While the folder list floats, a press anywhere else puts it away, and only that.
        MouseArea {
            objectName: "overlayCatcher"
            z: 1
            anchors.fill: parent
            // It stays until the press is over, so the release reaches nothing below either.
            visible: screen.folderOverlay || pressed
            onPressed: screen.closeOverlay(Qt.MouseFocusReason)
        }

        Splitter {
            id: folderSplitter

            objectName: "folderSplitter"
            z: 1
            x: screen.listX - Math.floor(width / 2)
            height: parent.height
            visible: !screen.narrow && screen.foldersShown
            name: "Folder list width"
            size: screen.folderWidth
            minimum: Theme.folderPaneMin
            maximum: Math.max(Theme.folderPaneMin, screen.folderRoom)
            initial: Theme.folderPaneWidth
            onMoved: (size) => screen.mainView.setFolderPaneWidth(size)
        }

        MessageList {
            id: messageList

            objectName: "messageListPane"
            // Inside the lines on its two sides.
            x: screen.listX + (screen.listX > 0 ? Theme.splitterLine : 0)
            width: screen.listX + screen.listWidth - (screen.paneBeside ? Theme.splitterLine : 0) - x
            height: parent.height
            visible: !screen.calendar && !screen.searching && !screen.outboxShown && !screen.messageOpened
            messages: screen.messages
            mainView: screen.mainView
            commands: screen.commands
            signIn: screen.signIn
            onSignInRequested: screen.signInRequested(false)
            onServersRequested: (accountId) => screen.serversRequested(accountId)
            onReadRequested: screen.openMessage()
            onRowClicked: (at) => screen.rowClicked(at)
            onPageRequested: (pages) => readingPane.pageBy(pages)
            notices: screen.notices
            onMailLinkHelpRequested: screen.mailLinkHelpRequested()
            actions: screen.actions
            dragging: host.drag.active
            onMenuRequested: (item, at, byKeyboard) => host.openMessageMenu(item, at, byKeyboard)
            onDragStarted: (at) => host.drag.begin(host.mapFromItem(null, at.x, at.y))
            onDragMoved: (at) => host.drag.follow(host.mapFromItem(null, at.x, at.y))
            onDragEnded: host.drag.drop()
        }

        SearchResults {
            id: results

            objectName: "resultsPane"
            x: messageList.x
            width: messageList.width
            height: parent.height
            visible: screen.searching && !screen.calendar && !screen.messageOpened
            search: screen.search
            dates: screen.searchDates
            mainView: screen.mainView
            onBoxRequested: header.focusSearch(Qt.TabFocusReason)
            onMessageRequested: screen.openMessage()
            onRowClicked: (at) => screen.rowClicked(at)
            onBackRequested: screen.focusList(Qt.TabFocusReason)
            onMenuRequested: (item, at, byKeyboard) => host.openMessageMenu(item, at, byKeyboard)
        }

        OutboxList {
            id: outboxList

            objectName: "outboxPane"
            x: messageList.x
            width: messageList.width
            height: parent.height
            visible: screen.outboxShown && !screen.messageOpened
            outbox: screen.outbox
            windowActive: Window.active
            inPlace: !screen.paneBeside
            onOpenRequested: screen.openMessage()
            onRowClicked: (at) => screen.rowClicked(at)
        }

        AgendaList {
            id: agendaList

            objectName: "agendaPane"
            x: messageList.x
            width: messageList.width
            height: parent.height
            visible: screen.calendar
            agenda: screen.agenda
            onDetailsRequested: meetingPane.focusPane(Qt.TabFocusReason)
        }

        Splitter {
            id: listSplitter

            objectName: "listSplitter"
            visible: screen.paneBeside
            z: 1
            x: screen.listX + screen.listWidth - Theme.splitterLine - Math.floor(width / 2)
            height: parent.height
            name: screen.calendar ? "Agenda width" : screen.outboxShown ? "Outbox width"
                : screen.searching ? "Search results width" : "Message list width"
            size: screen.listWidth
            minimum: Theme.listPaneMin
            maximum: Math.max(Theme.listPaneMin, screen.listRoom)
            initial: Theme.listPaneWidth
            onMoved: (size) => screen.mainView.setListPaneWidth(size)
        }

        ReadingPane {
            id: readingPane

            search: screen.search

            objectName: "readingArea"
            x: screen.paneBeside ? screen.listX + screen.listWidth : messageList.x
            width: parent.width - x
            height: parent.height
            visible: !screen.calendar && !screen.outboxShown && (screen.paneBeside || screen.messageOpened)
            backText: screen.backText
            placeName: screen.searching ? screen.search.title : screen.messages.title
            replySlot: screen.replying ? inlineReply : null
            reading: screen.reading
            commands: screen.commands
            htmlView: screen.htmlView
            onLeaveRequested: screen.leaveMessage(Qt.TabFocusReason)
            notices: screen.notices
            severalSlot: screen.actions.count > 0 ? severalMessages : null
            onMoreRequested: (button, byKeyboard) => host.openMoreMenu(button, byKeyboard)
            actions: screen.actions
            onSnoozeRequested: (button, byKeyboard) => host.openSnoozeTimes(button, byKeyboard)
            onDatesRequested: (button, byKeyboard) => host.openFlagDates(button, byKeyboard)
            onProposeRequested: (row, button, byKeyboard) => host.openProposal(screen.reading, row, button, byKeyboard)
        }

        OutboxMessage {
            id: outboxMessage

            objectName: "outboxArea"
            x: readingPane.x
            width: readingPane.width
            height: parent.height
            visible: screen.outboxShown && (screen.paneBeside || screen.messageOpened)
            outbox: screen.outbox
            backText: screen.backText
            onLeaveRequested: screen.leaveMessage(Qt.TabFocusReason)
        }

        AgendaMeeting {
            id: meetingPane

            objectName: "meetingArea"
            x: readingPane.x
            width: readingPane.width
            height: parent.height
            visible: screen.calendar
            details: screen.agendaDetails
            onBackRequested: agendaList.focusList(Qt.TabFocusReason)
        }

        Timer {
            id: secondPressTime

            interval: Application.styleHints.mouseDoubleClickInterval
        }

        MouseArea {
            id: secondPress

            property point at

            objectName: "secondPress"
            z: 4
            anchors.fill: parent
            // It stays until the press is over, so the release reaches nothing below either.
            visible: (screen.messageOpened && secondPressTime.running) || pressed
            onPressed: (mouse) => {
                // Not before this press is over: the item would be gone while it is asked.
                Qt.callLater(secondPressTime.stop)
                mouse.accepted = Math.hypot(mouse.x - at.x, mouse.y - at.y)
                    <= Application.styleHints.mouseDoubleClickDistance
                if (mouse.accepted)
                    screen.openWindow()
            }
        }
    }

    StatusBar {
        id: statusBar

        objectName: "statusBar"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        status: screen.status
        signIn: screen.signIn
        onSignInRequested: screen.signInRequested(false)
        onOutboxRequested: screen.outbox.open()
        onAgeRequested: screen.settingRequested("About/version")
    }

    Component {
        id: severalMessages

        ActionsSeveral {
            objectName: "severalMessages"
            actions: screen.actions
            commands: screen.commands
        }
    }

    // --- What the actions open, over all of it ----------------------------------------------------

    ActionsHost {
        id: host

        objectName: "actionsHost"
        listening: !screen.commandsElsewhere
        anchors.fill: parent
        commands: screen.commands
        actions: screen.actions
        folderPicker: screen.folderPicker
        categoryPicker: screen.categoryPicker
        timeChoices: screen.timeChoices
        meetingProposal: screen.meetingProposal
        commandPalette: screen.commandPalette
        shortcuts: screen.shortcuts
        messageSource: screen.messageSource
        anchorFor: (command) => {
            // The dates belong to the flag's button, and to Snooze's.
            const owner = { "flag-date": "toggle-flag", "snooze-date": "snooze" }[command] ?? command
            return readingPane.visible && readingPane.toolbar.visible
                ? readingPane.toolbar.buttonOf(owner) : null
        }
        folderAt: (at) => {
            const point = folderPane.mapFromItem(host, at.x, at.y)
            return folderPane.visible && folderPane.contains(point) ? folderPane.rowAt(point) : -1
        }
    }
}
