pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Effects
import QtQuick.Templates as T
import MyMail

// The main window's content (DESIGN §3.1): the header, the folder pane, the message list, the
// reading area and the status bar, on the window's own surface; the agenda and the chosen meeting stand
// in the list's and the reading area's places while it shows the calendar (§3.15), the contacts and the chosen person
// while it shows those (§3.37), with their own left pane. The core's objects are handed in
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
    // `CalendarView`, `CalendarDay` and `CalendarDate`.
    required property var calendarView
    required property var calendarDay
    required property var calendarDate
    // `EventDetails`, `CalendarQuestion`, `QuickEvent` and `CalendarTarget`: with them events can be made and changed.
    property var eventDetails: null
    property var calendarQuestion: null
    property var quickEvent: null
    property var calendarTarget: null
    required property var nextMeeting
    required property var smallMonth
    required property var calendars
    required property var calendarZones
    // What is looked for among the events.
    required property var calendarSearch
    // What can be done with a reminder on the card, and those that came while my-mail was closed.
    required property var meetingReminder
    required property var reminders
    required property var search
    required property var searchDates
    // What is done to messages and folders, and what it opens (ARCHITECTURE §9.6).
    required property var actions
    // Mail that is brought in from files, for those dropped on a folder.
    required property var mailFiles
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
    // The contacts and what opens over them, and the small card of somebody in a message (§9.15).
    required property var contacts
    required property var contactsPane
    required property var contactDetails
    required property var contactForm
    required property var contactGroups
    required property var groupPeople
    required property var contactTwins
    required property var personCard
    // Another window is in front: the commands are that one's.
    property bool commandsElsewhere: false
    // Draws an HTML body (ARCHITECTURE §9.5).
    property Component htmlView: Component { MailBodyView {} }
    // The window's ToastHost, for F6; null when there is none.
    property var toastHost: null
    // Whether the keys are for this screen; not while a dialog is open over it.
    property bool listening: true

    // "mail", "calendar" or "contacts": what stands beside the left pane.
    property string place: "mail"
    readonly property bool mail: place === "mail"
    readonly property bool calendar: place === "calendar"
    readonly property bool contactsShown: place === "contacts"
    // The results stand in the list's place, over the mail; closing them goes back to where one was.
    readonly property bool searching: search.active
    property string searchedFrom: "mail"
    // The outbox does, too; a search stands over it.
    readonly property bool outboxShown: outbox.shown && !searching && mail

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

    // The window has room for one pane only; `onePane` follows it once it is known which pane that is.
    readonly property bool cramped: hostWindow.width < Theme.onePaneBelow
    property bool onePane: cramped
    // Whether what is chosen is shown beside the list. The calendar has its meetings there also when the reading
    // pane is hidden, and the contacts their person.
    readonly property bool paneBeside: (!mail || mainView.readingPaneShown) && !onePane
    // A message stands in the list's place, or a meeting in the agenda's.
    readonly property bool messageOpened: mainView.messageOpened && !paneBeside && mail
    readonly property bool canGoBack: messageOpened || (calendar && calendarScreen.canGoBack) || (contactsShown && contactsView.canGoBack)
    // No room for the folders beside the others; `narrow` follows it once it is known whether they stay.
    readonly property bool tight: cramped || ((!mail || mainView.readingPaneShown) && hostWindow.width < Theme.folderPaneAutoHide)
    property bool narrow: tight
    // Shown over the list in a narrow window.
    property bool folderOverlay: false
    // The folders, the calendar's own pane, or the contacts' places.
    readonly property Item leftPane: contactsShown ? placesPane : calendar ? calendarPane : folderPane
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

    // Getting narrow or wide changes what is laid out, never what is open: what the keyboard is on stays, or what the
    // menu over it belongs to. In this order, so that it isn't hidden for a moment either.
    onTightChanged: if (begun) layOutFolders()
    onCrampedChanged: if (begun) layOutPanes()
    property bool begun: false

    function layOutFolders() {
        if (tight)
            folderOverlay = mainView.folderPaneShown
                && (within(host.anchor, leftPane) || (leftPane.activeFocus && (focusItem as T.Control)?.visualFocus !== false))
        narrow = tight
        if (!tight)
            folderOverlay = false
        Qt.callLater(focusAfterLayout)
    }

    function layOutPanes() {
        if (cramped)
            tellOnePane()
        onePane = cramped
        if (!cramped)
            tellOnePane()
        Qt.callLater(focusAfterLayout)
    }

    // What is read in the mail stays also while the calendar or the contacts cover it.
    function tellOnePane() {
        const own = !mail || !host.pointed ? "" : paneOf(host.anchor)
        const read = own === "reading" || (own !== "list" && mailPart === "reading")
        mainView.setOnePane(cramped, read && (outbox.shown || reading.state !== "none"))
    }

    // What had the keyboard is not there in this width.
    function focusAfterLayout() {
        if (!visible || !listening || elsewhere || (focusItem?.visible && paneOf(focusItem) !== ""))
            return
        const beside = calendar ? calendarScreen.eventPane : contactsShown ? contactsView.person : outboxShown ? outboxMessage : readingPane
        if (paneBeside && beside === lastArea)
            focusReading(Qt.OtherFocusReason)
        else
            focusMain(Qt.OtherFocusReason)
    }

    function toggleFolders() {
        const hadFocus = leftPane.activeFocus
        if (narrow) {
            folderOverlay = !folderOverlay
            if (folderOverlay)
                focusFolders(Qt.ShortcutFocusReason)
        } else {
            mainView.setFolderPaneShown(!mainView.folderPaneShown)
        }
        if (hadFocus && !foldersShown)
            focusMain(Qt.ShortcutFocusReason)
    }

    function focusFolders(reason: int) {
        if (contactsShown)
            placesPane.focusPlaces(reason)
        else if (calendar)
            calendarPane.focusStart(reason)
        else
            folderPane.focusTree(reason)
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

    onPaneBesideChanged: Qt.callLater(focusAfterLayout)
    onMessageOpenedChanged: Qt.callLater(followMessage)

    function followMessage() {
        if (paneBeside && !moveOn) {
            focusAfterLayout()
            moveReason = Qt.OtherFocusReason
            return
        }
        const at = paneOf(focusItem)
        const left = messageOpened ? "list" : paneBeside ? "" : "reading"
        if (visible && listening && !elsewhere && (moveOn || !focusItem?.visible || at === "" || at === left))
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

    // Esc, the arrow or Alt+Left in a message, a meeting or a person: back to its row.
    function leaveMessage(reason: int) {
        if (calendar && calendarScreen.goBack(reason))
            return
        if (contactsShown && contactsView.goBack(reason))
            return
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
        enabled: screen.canGoBack && screen.visible && screen.listening && !screen.commandsElsewhere
        onActivated: screen.leaveMessage(Qt.ShortcutFocusReason)
    }

    // The Mac's way back (DESIGN §4.7).
    Shortcut {
        sequence: "Ctrl+["
        enabled: OwnKeys.mac && screen.canGoBack && screen.visible && screen.listening && !screen.commandsElsewhere
        onActivated: screen.leaveMessage(Qt.ShortcutFocusReason)
    }

    // --- Mail, calendar and contacts -------------------------------------------------------------------------

    // The keys go to what is shown; without a ring until one is pressed.
    function show(place: string) {
        if (calendar && calendarSearch.active) {
            calendarSearch.close()
            focusMain(Qt.OtherFocusReason)
        }
        if (searching) {
            searchedFrom = place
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
        mailPart = "list"
        if (searching) {
            searchedFrom = place
            place = "mail"
        } else {
            place = searchedFrom
            searchedFrom = "mail"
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
        if (visible && listening && !elsewhere && (paneOf(focusItem) === "" || !focusItem.visible))
            focusMain(Qt.OtherFocusReason)
    }

    // A new event, from anywhere in the calendar.
    function newEvent() {
        closeOverlay(Qt.ShortcutFocusReason)
        calendarView.newEvent()
    }

    // A new contact, from anywhere among them.
    function newContact() {
        closeOverlay(Qt.ShortcutFocusReason)
        contactsPane.newContact()
    }

    // Its key is the contacts' while they are shown (DESIGN §4.7).
    Keys.onPressed: (event) => {
        if (contactsShown && event.key === Qt.Key_N && event.modifiers === Qt.ControlModifier) {
            newContact()
            event.accepted = true
        }
    }

    // On what stands beside the folders.
    function focusMain(reason: int) {
        if (canGoBack)
            focusReading(reason)
        else
            focusList(reason)
    }

    function focusList(reason: int) {
        if (searching)
            results.focusResults(reason)
        else if (calendar)
            calendarScreen.focusBody(reason)
        else if (contactsShown)
            contactsView.focusList(reason)
        else if (outboxShown)
            outboxList.forceActiveFocus(reason)
        else
            messageList.focusList(reason)
    }

    function focusReading(reason: int) {
        if (calendar)
            calendarScreen.eventPane.focusPage(reason)
        else if (contactsShown)
            contactsView.focusPerson(reason)
        else if (outboxShown)
            outboxMessage.focusPane(reason)
        else
            readingPane.focusReading(reason)
    }

    // --- Panes and the keyboard --------------------------------------------------------------------

    // Where the focus was last in each pane, by its name.
    property var lastFocus: ({})
    readonly property Item focusItem: Window.activeFocusItem
    // The part of the mail that had it last, "list" or "reading".
    property string mailPart: "list"
    // The area on the right that had it last, while nothing else on screen has.
    property Item lastArea: null
    // A menu, a panel or a dialog over the screen has it: that keeps it, and gives it back.
    readonly property bool elsewhere: focusItem !== null && focusItem.visible && !within(focusItem, screen)
                                      && !within(screen, focusItem) && paneOf(focusItem) !== "toast"

    onFocusItemChanged: {
        const name = paneOf(focusItem)
        if (name.length > 0)
            lastFocus[name] = focusItem
        if (mail && (name === "list" || name === "reading"))
            mailPart = name
        if (name.length > 0)
            lastArea = name !== "reading" ? null : [calendarScreen.eventPane, contactsView.person, outboxMessage, readingPane].find(area => within(focusItem, area))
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
        return within(item, folderPane) || within(item, placesPane) || within(item, calendarPane) ? "folders"
             : within(item, remindersPanel) ? "reminders"
             : calendarScreen.hasEventPane && within(item, calendarScreen.eventPane) ? "reading"
             : within(item, messageList) || within(item, calendarScreen) || within(item, contactsView.list)
               || within(item, results) || within(item, outboxList) ? "list"
             : within(item, readingPane) || within(item, contactsView.person) || within(item, outboxMessage) ? "reading"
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
            focusFolders(Qt.TabFocusReason)
        else if (name === "list")
            focusList(Qt.TabFocusReason)
        else if (name === "reading")
            focusReading(Qt.TabFocusReason)
        else if (name === "reminders")
            remindersPanel.forceActiveFocus(Qt.TabFocusReason)
        else
            header.focusFirst(Qt.TabFocusReason)
    }

    function cyclePanes(step: int) {
        const panes = []
        if (foldersShown)
            panes.push("folders")
        if (!canGoBack)
            panes.push("list")
        if (calendar ? calendarScreen.hasEventPane : paneBeside || messageOpened)
            panes.push("reading")
        if (remindersPanel.shown)
            panes.push("reminders")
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
        listening: screen.visible && screen.listening && !host.capturing && !readingPane.engaged
        // In a reply they attach a file and show Cc and Bcc (DESIGN §4.2).
        taken: screen.reply?.view.listening ? ["Ctrl+Shift+A", "Ctrl+Shift+C", "Ctrl+Shift+B"] : []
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
            case "import-export": screen.settingRequested("Import and export"); break
            case "new-version": screen.settingRequested("About/version"); break
            case "about": screen.settingRequested("About"); break
            case "add-account": screen.addAccount(); break
            case "search": header.focusSearch(Qt.ShortcutFocusReason); break
            case "show-mail": screen.show("mail"); break
            case "show-calendar": screen.show("calendar"); break
            case "show-contacts": screen.show("contacts"); break
            // The place has to stand there before something new can.
            case "new-event":
                screen.show("calendar")
                if (calendarPane.canAdd)
                    Qt.callLater(screen.newEvent)
                break
            case "new-contact":
                screen.show("contacts")
                Qt.callLater(screen.newContact)
                break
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
        if (mail)
            mailPart = "list"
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
        // From here on they follow in their own order.
        onePane = cramped
        narrow = tight
        begun = true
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
            // Among the mail it is in sight already, also above a search result: going there would end the search, and the reply with it.
            if (screen.mail)
                screen.closeOverlay(Qt.OtherFocusReason)
            else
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

    // The search field among the contacts: it looks through them, or asks the company's directory with Enter.
    QtObject {
        id: contactSearch

        readonly property string text: screen.contacts.searchText
        readonly property bool active: text.length > 0
        readonly property list<string> recents: []

        function setText(text: string) {
            screen.contacts.search(text)
        }
        function close() {
            screen.contacts.search("")
        }
        // Only Enter asks it: what is typed goes nowhere before.
        readonly property bool asks: screen.contacts.state === "directory"

        function ask(text: string) {
            screen.contacts.askDirectory(text)
        }
    }

    MainHeader {
        id: header

        objectName: "mainHeader"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        hostWindow: screen.hostWindow
        commands: screen.commands
        foldersShown: screen.foldersShown
        search: screen.contactsShown ? contactSearch : screen.calendar ? screen.calendarSearch : screen.search
        searchPlaceholder: screen.contactsShown ? "Search contacts" : screen.calendar ? "Search the calendar" : "Search mail and people"
        resultsStart: screen.contactsShown ? contactsView.start : screen.calendar ? calendarScreen.resultsStart : results.start
        menuOpen: host.mainMenuOpen
        hasReadingPane: screen.mail
        readingShown: screen.mainView.readingPaneShown
        onReadingToggled: screen.mainView.setReadingPaneShown(!screen.mainView.readingPaneShown)
        onFoldersToggled: screen.toggleFolders()
        onMenuRequested: (byKeyboard) => screen.toggleMainMenu(byKeyboard)
        onResultsRequested: {
            if (screen.contactsShown)
                contactsView.showList(Qt.TabFocusReason)
            else if (screen.calendar)
                calendarScreen.showResults(Qt.TabFocusReason)
            else
                screen.goToResults()
        }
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
            visible: screen.narrow && screen.leftPane.visible
            z: 2
            anchors.fill: folderPane
            offset: Qt.vector2d(Theme.shadowPopupOffsetX, Theme.shadowPopupOffsetY)
            blur: Theme.shadowPopupBlur
            color: Theme.shadowPopupColor
        }

        // Files with mail, dropped on a folder (DESIGN §3.43).
        FilesDrop {
            id: filesDrop

            objectName: "filesDrop"
            z: 4
            x: folderPane.x
            width: folderPane.width
            height: folderPane.height
            enabled: screen.listening && folderPane.visible
            files: screen.mailFiles
            messages: host.drag
            folderAt: (point) => folderPane.rowAt(point)
        }

        DragLabel {
            objectName: "filesDropLabel"
            z: 5
            anchors.fill: parent
            at: Qt.point(filesDrop.x + filesDrop.at.x, filesDrop.at.y)
            text: filesDrop.text
        }

        FolderPane {
            id: folderPane

            objectName: "folderPane"
            z: screen.narrow ? 3 : 0
            x: Math.round(-width * (1 - screen.folderReveal))
            width: screen.folderWidth
            height: parent.height
            visible: screen.folderReveal > 0 && screen.leftPane === folderPane
            enabled: screen.foldersShown
            folders: screen.folders
            commands: screen.commands
            signIn: screen.signIn
            nextMeeting: screen.nextMeeting
            meetingReminder: screen.meetingReminder
            actions: screen.actions
            dropRow: host.dropRow >= 0 ? host.dropRow : filesDrop.targetRow
            onMenuRequested: (row, item, at, byKeyboard) => host.openFolderMenu(row, item, at, byKeyboard)
            onFolderOpened: (byKeyboard) => {
                // The message in the list's place goes with it, when the core has heard.
                screen.moveReason = byKeyboard ? Qt.TabFocusReason : Qt.OtherFocusReason
                screen.searchedFrom = "mail"
                screen.mailPart = "list"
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

        CalendarPane {
            id: calendarPane

            objectName: "calendarPane"
            z: folderPane.z
            x: folderPane.x
            width: folderPane.width
            height: parent.height
            visible: screen.folderReveal > 0 && screen.calendar
            enabled: screen.foldersShown
            month: screen.smallMonth
            calendars: screen.calendars
            commands: screen.commands
            nextMeeting: screen.nextMeeting
            meetingReminder: screen.meetingReminder
            canAdd: calendarScreen.editable && screen.calendarView.state !== "none"
            onNewEventRequested: screen.newEvent()
            onSignInRequested: screen.signInRequested(false)
            onDayChosen: (byKeyboard) => screen.closeOverlay(byKeyboard ? Qt.TabFocusReason : Qt.MouseFocusReason)

            Keys.onEscapePressed: (event) => {
                event.accepted = screen.folderOverlay
                screen.closeOverlay(Qt.TabFocusReason)
            }
            // The calendar's keys are its keys here too (DESIGN §4.4).
            Keys.onShortcutOverride: (event) => event.accepted = calendarScreen.claims(event)
            Keys.onPressed: (event) => event.accepted = calendarScreen.goAnywhere(event)

            Rectangle {
                visible: screen.narrow
                anchors.right: parent.right
                width: Theme.borderWidth
                height: parent.height
                color: Theme.borderStrong
            }
        }

        ContactsPlaces {
            id: placesPane

            objectName: "contactPlacesPane"
            z: folderPane.z
            x: folderPane.x
            width: folderPane.width
            height: parent.height
            visible: screen.folderReveal > 0 && screen.contactsShown
            enabled: screen.foldersShown
            places: screen.contactsPane
            commands: screen.commands
            nextMeeting: screen.nextMeeting
            meetingReminder: screen.meetingReminder
            onNewContactRequested: screen.newContact()
            onSignInRequested: screen.signInRequested(false)
            onPlaceChosen: (byKeyboard) => {
                const reason = byKeyboard ? Qt.TabFocusReason : Qt.MouseFocusReason
                if (screen.folderOverlay || byKeyboard) {
                    screen.folderOverlay = false
                    contactsView.showList(reason)
                } else {
                    contactsView.leavePerson()
                }
            }

            Keys.onEscapePressed: (event) => {
                event.accepted = screen.folderOverlay
                screen.closeOverlay(Qt.TabFocusReason)
            }

            // A group is named in it, so it has to be there.
            readonly property bool naming: screen.contactsPane.editRow >= 0
            onNamingChanged: {
                if (!naming || !screen.contactsShown || screen.foldersShown)
                    return
                if (screen.narrow)
                    screen.folderOverlay = true
                else
                    screen.mainView.setFolderPaneShown(true)
            }

            Rectangle {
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
            visible: screen.mail && !screen.searching && !screen.outboxShown && !screen.messageOpened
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
            visible: screen.searching && screen.mail && !screen.messageOpened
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

        CalendarScreen {
            id: calendarScreen

            objectName: "calendarArea"
            x: screen.listX
            width: parent.width - x
            height: parent.height
            visible: screen.calendar
            narrow: screen.onePane
            calendar: screen.calendarView
            calendarDay: screen.calendarDay
            date: screen.calendarDate
            agenda: screen.agenda
            agendaDetails: screen.agendaDetails
            eventPointed: host.pointed && screen.within(host.anchor, calendarScreen.eventPane)
            details: screen.eventDetails
            question: screen.calendarQuestion
            quick: screen.quickEvent
            target: screen.calendarTarget
            meetingProposal: screen.meetingProposal
            onNewEventRequested: screen.newEvent()
            onNewMeetingRequested: screen.calendarView.newMeeting()
            search: screen.calendarSearch
            searchDates: screen.searchDates
            onSearchBoxRequested: header.focusSearch(Qt.TabFocusReason)
            zones: screen.calendarZones
            onSettingsRequested: screen.settingRequested("Calendar")
            drag: calendarDrag
        }
        // Over everything where an event can be dropped.
        CalendarDrag {
            id: calendarDrag

            z: 2
            anchors.fill: parent
            calendar: screen.calendarView
            pane: calendarPane
        }
        Connections {
            target: screen.calendarView

            function onAccountWanted() {
                screen.addAccount()
            }
        }
        // A colleague's calendar that is in the list already (DESIGN §3.27).
        Connections {
            target: screen.calendars

            function onRowWanted(row: int) {
                screen.show("calendar")
                if (screen.narrow)
                    screen.folderOverlay = true
                else if (!screen.mainView.folderPaneShown)
                    screen.mainView.setFolderPaneShown(true)
                calendarPane.goToRow(row)
            }
        }

        Splitter {
            id: listSplitter

            objectName: "listSplitter"
            visible: screen.paneBeside && screen.mail
            z: 1
            x: screen.listX + screen.listWidth - Theme.splitterLine - Math.floor(width / 2)
            height: parent.height
            name: screen.outboxShown ? "Outbox width"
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
            visible: screen.mail && !screen.outboxShown && (screen.paneBeside || screen.mainView.messageOpened)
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
            opensPeople: true
            onPersonRequested: (row, address, name, place, asker, byKeyboard) =>
                personPopup.showFor(address, name, screen.reading.accountOf(row), place, asker, byKeyboard)
        }

        OutboxMessage {
            id: outboxMessage

            objectName: "outboxArea"
            x: readingPane.x
            width: readingPane.width
            height: parent.height
            visible: screen.outboxShown && (screen.paneBeside || screen.mainView.messageOpened)
            outbox: screen.outbox
            backText: screen.backText
            onLeaveRequested: screen.leaveMessage(Qt.TabFocusReason)
        }

        // It is there from the start: what opens over it is asked for from mail, too.
        ContactsScreen {
            id: contactsView

            objectName: "contactsArea"
            x: messageList.x
            width: parent.width - x
            height: parent.height
            shown: screen.contactsShown
            contacts: screen.contacts
            details: screen.contactDetails
            form: screen.contactForm
            groups: screen.contactGroups
            people: screen.groupPeople
            twins: screen.contactTwins
            narrow: screen.onePane
            listWidth: messageList.width
            keptByMenu: host.pointed && screen.within(host.anchor, contactsView.person)
            // The line is outside this list and inside that one.
            onListWidthMoved: (size) => screen.mainView.setListPaneWidth(size + screen.listWidth - messageList.width)
            onNewContactRequested: screen.newContact()
        }

        // Over whatever is shown, at the lower left (DESIGN §3.28).
        RemindersPanel {
            id: remindersPanel

            objectName: "remindersPanel"
            z: 4
            x: Theme.space12
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Theme.space12
            reminders: screen.reminders
            onFinished: screen.focusMain(Qt.TabFocusReason)
            // What came may be over by itself, with the keyboard on it.
            onShownChanged: if (!shown) Qt.callLater(screen.keepFocus)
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
        onFocusLeft: (reason) => screen.focusMain(reason)
        onAgeRequested: screen.settingRequested("About/version")
        onImportRequested: screen.settingRequested("Import and export")
    }

    Component {
        id: severalMessages

        ActionsSeveral {
            objectName: "severalMessages"
            actions: screen.actions
            commands: screen.commands
        }
    }

    ContactCard {
        id: personPopup

        card: screen.personCard
    }

    // The system's drag of messages passes over what takes none: the words stay beside the pointer. Under everything, so that whoever takes files
    // has it first.
    DropArea {
        id: passing

        objectName: "dragPassing"
        z: -1
        anchors.fill: parent
        enabled: host.drag.gone
        keys: [host.drag.messagesFormat]
        onPositionChanged: (event) => {
            host.drag.passBy(passing, mapToItem(host.drag, event.x, event.y))
            event.accepted = false
        }
        onExited: host.drag.leaveAgain(passing)
        onDropped: (event) => event.accepted = false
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
