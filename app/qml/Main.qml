pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The main window. It draws its own title bar on every desktop (`OwnWindow`,
// docs/DESIGN.md §3.1) on the `window` surface and shows what `Session.screen` says
// (ARCHITECTURE §9.2):
// - "accounts": the main screen, with its own header (`MainScreen`); Settings and the sign-in
//   card open over it;
// - "first-start": the sign-in card (§3.3), centred under the plain header;
// - "" while the core starts: the plain header alone ("my-mail" and the window buttons).
// The toast (§3.8) floats over all of it.
//
// A `Window`, not an ApplicationWindow: that one hands the keyboard to its content whenever a popup
// that a press outside ended is gone, also from behind a dialog that is still open (qquickpopup.cpp,
// `finalizeExitTransition`). Fonts come from `Theme`, so it gave us nothing else.
OwnWindow {
    id: window

    // The bridge finds the main window by it (app/shims/desktop.cpp).
    objectName: "mainWindow"

    // Where the keyboard focus goes, for the debug log (Session.focusMoved): names, no text.
    onActiveFocusItemChanged: {
        const item = window.activeFocusItem
        Session.focusMoved(item ? item.objectName : "",
                           item ? item.toString().replace(/[_(].*$/, "") : "")
    }

    firstSize: Qt.size(Theme.windowWidth, Theme.windowHeight)
    leastSize: Qt.size(Theme.windowMinWidth, Theme.windowMinHeight)
    // Not when a link to an address started my-mail: only the writing window is wanted then.
    visible: window.notices.mainWindow
    title: Session.appName

    // The core's objects; tests hand in stand-ins.
    property var signIn: SignIn
    property var adding: AddAccount
    property var accounts: Accounts
    property var accountPage: AccountPage
    property var besideCard: BesideCard
    property var folderRoles: FolderRoles
    // Of the card that the core opens next.
    property string cardTitle: "Sign in again"
    property var toasts: Toasts
    property var settings: Settings
    property var folders: Folders
    property var messages: Messages
    property var reading: Reading
    property var mailStatus: MailStatus
    property var commands: Commands
    property var mainView: MainView
    property var agenda: Agenda
    property var agendaDetails: AgendaDetails
    property var calendarView: CalendarView
    property var calendarDay: CalendarDay
    property var calendarDate: CalendarDate
    property var nextMeeting: NextMeeting
    property var search: Search
    property var searchDates: SearchDates
    property var actions: Actions
    property var folderPicker: FolderPicker
    property var categoryPicker: CategoryPicker
    property var timeChoices: TimeChoices
    property var meetingProposal: MeetingProposal
    property var commandPalette: CommandPalette
    property var shortcuts: Shortcuts
    property var messageSource: MessageSource
    // Also what a click on a notification is told to, so it is there from the start.
    property var notifications: Notifications
    property var compose: Compose
    property var outbox: Outbox
    property var writing: Writing
    property var preferences: Preferences
    property var pictureSenders: PictureSenders
    property var replies: Replies
    property var about: About
    property var licences: Licences
    property var notices: Notices
    property var messageWindows: OpenMessages
    // What is written in it is kept, or my-mail quits: it closes without waiting.
    property bool released: false

    readonly property string shownScreen: Session.screen
    readonly property MainScreen mainScreen: mainScreenLoader.item as MainScreen
    readonly property alias settingsDialog: settingsPopup
    readonly property alias signInDialog: signInPopup
    readonly property alias folderRolesDialog: folderRolesPopup
    readonly property alias signInCard: firstStartCard
    readonly property alias mailLinkHelp: mailLinkDialog
    readonly property alias writingWindows: draftWindows
    // The main screen's keys, F6 round the toast included, are off under a dialog.
    readonly property bool mainScreenListens: window.shownScreen === "accounts"
                                              && !settingsPopup.engaged && !signInPopup.engaged
                                              && !folderRolesPopup.engaged
                                              && !mailLinkDialog.engaged

    function openSettings() {
        if (window.mainScreenListens)
            settingsPopup.openFromKeyboard()
    }

    // At a setting ("Mail/keep") or a section ("Writing"). It may be asked for in another window, and this
    // one may be closed by then.
    function openSetting(settingId: string) {
        const [section, setting] = settingId.split("/")
        window.show()
        window.raise()
        window.requestActivate()
        window.openSettings()
        settingsPopup.showSetting(section, setting ?? "")
    }

    // my-mail quits: everything that is written is kept as it is now, and nothing is asked. Also called where the system ends
    // it (app/shims/desktop.cpp).
    function settleForQuit() {
        draftWindows.closeForQuit()
        openedMessages.closeForQuit()
        if (window.mainScreen)
            window.mainScreen.settleReply()
        window.released = true
    }

    // On a Mac my-mail goes on without a window, and this one comes back.
    onVisibleChanged: if (window.visible) window.released = false

    Shortcut {
        sequence: "Ctrl+W"
        enabled: OwnKeys.mac
        onActivated: window.close()
    }

    // The core's objects of a draft, which live as long as `owner`.
    function partsOf(draftId: string, owner: QtObject): ComposeParts {
        return draftParts.createObject(owner, { draftId: draftId }) as ComposeParts
    }

    // A reply written in the reading pane is kept first; then the core says that this may close.
    onClosing: (close) => {
        if (!window.released && !window.compose.leave())
            close.accepted = false
    }

    onShownScreenChanged: {
        if (window.shownScreen !== "accounts") {
            settingsPopup.close()
            signInPopup.close()
        }
        if (window.shownScreen === "first-start")
            Qt.callLater(firstStartCard.focusFirstAction)
    }
    Component.onCompleted: {
        if (window.shownScreen === "first-start")
            Qt.callLater(firstStartCard.focusFirstAction)
    }

    Connections {
        target: Session

        function onQuitRequested() {
            window.settleForQuit()
            window.close()
            // There it does not end with its last window.
            if (OwnKeys.mac)
                Qt.quit()
        }
    }

    Connections {
        target: window.compose

        function onLeft() {
            window.released = true
            window.close()
        }
    }

    Component {
        id: draftParts

        ComposeParts {
            id: set

            required property string draftId

            draft: Draft { draftId: set.draftId }
            to: Recipients { draftId: set.draftId; field: "to" }
            cc: Recipients { draftId: set.draftId; field: "cc" }
            bcc: Recipients { draftId: set.draftId; field: "bcc" }
            suggestions: Suggestions { draftId: set.draftId }
            files: DraftFiles { draftId: set.draftId }
            notes: DraftNotes { draftId: set.draftId }
        }
    }

    ComposeWindows {
        id: draftWindows

        compose: window.compose
        partsOf: window.partsOf
        onSignaturesRequested: window.openSetting("Writing")
    }

    MessageWindows {
        id: openedMessages

        messageWindows: window.messageWindows
        commands: window.commands
        tools: ({ actions: window.actions, folderPicker: window.folderPicker, categoryPicker: window.categoryPicker,
                  timeChoices: window.timeChoices, meetingProposal: window.meetingProposal,
                  commandPalette: window.commandPalette,
                  shortcuts: window.shortcuts, messageSource: window.messageSource })
        compose: window.compose
        partsOf: window.partsOf
        htmlView: Component { MailBodyView {} }
        onSignaturesRequested: window.openSetting("Writing")
    }

    Connections {
        target: window.notices

        function onRepliesPageRequested() {
            window.openSetting("Automatic replies")
        }
    }

    // A sign-in that ended with an account shows it: in Settings → Accounts when it was started
    // there, and an account added from the folder pane by opening its Inbox.
    Connections {
        target: window.signIn

        function onFinished(accountId: string) {
            if (accountId.length === 0 || window.shownScreen !== "accounts")
                return
            if (settingsPopup.visible)
                settingsPopup.showAccount(accountId)
            else if (signInPopup.visible && signInPopup.newAccount)
                window.folders.showAccount(accountId)
        }
    }

    // "Show" of the toast about a calendar and contacts: Settings, at the page of that account.
    Connections {
        target: window.accountPage

        function onWanted(accountId: string) {
            if (window.shownScreen !== "accounts")
                return
            window.openSettings()
            settingsPopup.showAccountPage(accountId)
        }
    }

    // The same for every provider but Microsoft; and a card for an account that is here opens over what is shown.
    Connections {
        target: window.adding

        function onFinished(accountId: string) {
            if (accountId.length === 0 || window.shownScreen !== "accounts")
                return
            if (settingsPopup.visible)
                settingsPopup.showAccount(accountId)
            else if (signInPopup.visible && signInPopup.newAccount)
                window.folders.showAccount(accountId)
        }

        function onOpened() {
            if (window.shownScreen !== "accounts" || signInPopup.visible)
                return
            if (settingsPopup.visible)
                settingsPopup.showCard()
            else
                signInPopup.show(false, window.cardTitle, true)
            window.cardTitle = "Sign in again"
        }
    }

    Rectangle {
        id: frame

        objectName: "frame"
        anchors.fill: parent
        color: Theme.window
        radius: window.rounded ? Theme.radiusCard : 0
        border.width: window.frameWidth
        border.color: Theme.border

        // --- Header (44, no border on the first-start screen) ------------------------------
        Item {
            id: header

            objectName: "header"
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: window.frameWidth
            height: Theme.titleArea
            visible: window.shownScreen !== "accounts"

            WindowDragArea {
                anchors.fill: parent
                hostWindow: window
                onDoubleTapped: windowButtons.toggleMaximized()
            }

            Label {
                id: headerTitle

                objectName: "headerTitle"
                visible: Session.ownTitleBar
                anchors.centerIn: parent
                // In the middle, and clear of the buttons in a narrow window.
                width: Math.min(Theme.headerTitleWidth,
                                2 * (windowButtonsZone.x + windowButtons.x - Theme.space8) - header.width)
                horizontalAlignment: Text.AlignHCenter
                elide: Text.ElideRight
                text: Session.appName
                textStyle: Label.Md
                tone: Label.Muted
                Accessible.role: Accessible.TitleBar
            }

            // The window buttons, right-aligned in their zone.
            Item {
                id: windowButtonsZone

                objectName: "windowButtonsZone"
                anchors.right: parent.right
                anchors.top: parent.top
                anchors.bottom: parent.bottom
                width: Theme.windowButtonsZone

                WindowButtons {
                    id: windowButtons

                    visible: Session.ownTitleBar
                    hostWindow: window
                }
            }
        }
    }

    // --- The main screen (DESIGN §3.1), inside the frame line ----------------------------------
    // Loaded with the first account and gone with the last one: while nobody is signed in there
    // is nothing to show in it.
    Loader {
        id: mainScreenLoader

        objectName: "mainScreenLoader"
        anchors.fill: parent
        anchors.margins: window.frameWidth
        focus: true
        active: window.shownScreen === "accounts"
        onLoaded: Qt.callLater(() => {
            if (window.mainScreen && window.mainScreenListens)
                window.mainScreen.focusStart()
        })

        sourceComponent: MainScreen {
            hostWindow: window
            folders: window.folders
            messages: window.messages
            reading: window.reading
            status: window.mailStatus
            commands: window.commands
            mainView: window.mainView
            signIn: window.signIn
            agenda: window.agenda
            agendaDetails: window.agendaDetails
            calendarView: window.calendarView
            calendarDay: window.calendarDay
            calendarDate: window.calendarDate
            nextMeeting: window.nextMeeting
            search: window.search
            searchDates: window.searchDates
            actions: window.actions
            folderPicker: window.folderPicker
            categoryPicker: window.categoryPicker
            timeChoices: window.timeChoices
            meetingProposal: window.meetingProposal
            commandPalette: window.commandPalette
            messageSource: window.messageSource
            shortcuts: window.shortcuts
            compose: window.compose
            outbox: window.outbox
            partsOf: window.partsOf
            notices: window.notices
            commandsElsewhere: openedMessages.front.length > 0
            toastHost: toastLayer
            onMailLinkHelpRequested: mailLinkDialog.openFromKeyboard()
            listening: window.mainScreenListens
            onSettingsRequested: window.openSettings()
            onSettingRequested: (settingId) => window.openSetting(settingId)
            onAccountSettingsRequested: (accountId) => {
                window.openSettings()
                settingsPopup.showAccount(accountId)
            }
            onSignInRequested: (newAccount) => {
                if (newAccount)
                    signInPopup.add(true)
                else
                    signInPopup.show(false, "Sign in again", true)
            }
            onServersRequested: (accountId) => {
                window.cardTitle = "Servers and password"
                window.adding.changeServersOf(accountId)
            }
        }
    }

    // --- First start (DESIGN §3.3): the card, centred under the header; in a narrow window it fills what is under
    // it (§3.44). In a window too low for it (large text, a long explanation, a link that waits under it) it scrolls.
    Rectangle {
        objectName: "firstStartGround"
        anchors.fill: firstStartPage
        visible: firstStartPage.visible && firstStartCard.narrow
        color: Theme.pane
        bottomLeftRadius: firstStartCard.corner
        bottomRightRadius: firstStartCard.corner
    }

    ScrollPage {
        id: firstStartPage

        readonly property real margin: firstStartCard.narrow ? 0 : Theme.space16
        readonly property real needed: firstStartCard.height
            + (waitingLine.visible ? waitingLine.height + Theme.space16 : 0)

        objectName: "firstStartPage"
        x: window.frameWidth
        y: window.frameWidth + Theme.titleArea
        width: window.width - 2 * window.frameWidth
        height: window.height - y - window.frameWidth
        visible: window.shownScreen === "first-start"
        followed: firstStartCard
        steady: firstStartCard.foot
        covered: firstStartCard.foot.covered
        barLasts: true
        contentHeight: Math.max(height, needed + (firstStartCard.narrow && !waitingLine.visible ? 0 : 2 * Theme.space16))

        AccountCard {
            id: firstStartCard

            anchors.horizontalCenter: parent.horizontalCenter
            // With the line under it, the two are centred together.
            y: narrow ? 0 : Math.round((firstStartPage.contentHeight - firstStartPage.needed) / 2)
            width: Math.min(narrow ? Infinity : Theme.signInCardWidth, firstStartPage.width - 2 * firstStartPage.margin)
            sight: narrow ? firstStartPage.contentY + firstStartPage.height : Infinity
            corner: window.rounded ? Theme.radiusCard - window.frameWidth : 0
            height: implicitHeight
            adding: window.adding
            signIn: window.signIn
            framed: true
        }

        MailLinkWaiting {
            id: waitingLine

            objectName: "mailLinkWaiting"
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.top: firstStartCard.bottom
            anchors.topMargin: Theme.space16
            width: firstStartCard.width - (firstStartCard.narrow ? 2 * Theme.space24 : 0)
            text: window.notices.waitingText
        }
    }

    // --- Settings (DESIGN §3.9), with Accounts ------------------------------------------------
    SettingsDialog {
        id: settingsPopup

        settings: window.settings
        accounts: window.accounts
        signIn: window.signIn
        adding: window.adding
        accountPage: window.accountPage
        beside: window.besideCard
        notifications: window.notifications
        writing: window.writing
        preferences: window.preferences
        senders: window.pictureSenders
        replies: window.replies
        shortcuts: window.shortcuts
        about: window.about
        licences: window.licences
        onMailLinkHelpRequested: mailLinkDialog.openFromKeyboard()
        onPaletteRequested: {
            settingsPopup.close()
            window.commands.run("command-palette")
        }
    }

    // --- How links to addresses open here (DESIGN §3.23) --------------------------------------
    MailLinkDialog {
        id: mailLinkDialog

        objectName: "mailLinkHelp"
        notices: window.notices
    }

    // --- The sign-in card over the main screen, for the folder pane's Add an account and Sign in ---
    SignInDialog {
        id: signInPopup

        signIn: window.signIn
        adding: window.adding
    }

    // --- "Which folder is which?" (DESIGN §3.34), when the server doesn't say -------------------
    FolderRolesDialog {
        id: folderRolesPopup

        roles: window.folderRoles
        // It came by itself while the first mail was on its way: the keyboard goes on in the main part, not on what stood in
        // for it. Over Settings it goes back to its button.
        onClosed: Qt.callLater(() => {
            if (window.mainScreen && window.mainScreenListens)
                window.mainScreen.focusMain(Qt.TabFocusReason)
        })
    }

    // --- The toast (DESIGN §3.8) -------------------------------------------------------------
    ToastHost {
        id: toastLayer

        objectName: "toastHost"
        anchors.fill: parent
        toasts: window.toasts
        inPaneCycle: window.mainScreenListens
    }

    // --- Resize band (inside the frame; see docs/DESIGN.md §3.1) -------------------------------
    // `resizeBand` along each edge, and `resizeCorner` along each edge from every corner for
    // diagonal resizing. It wins over whatever is under it; the window buttons end where
    // it begins (WindowButtons). Maximised and full-screen windows have none.

    component ResizeGrip: Item {
        id: grip

        objectName: "resizeGrip"
        required property int edges
        required property int cursor

        visible: window.floating

        HoverHandler {
            cursorShape: grip.cursor
        }

        DragHandler {
            target: null
            onActiveChanged: if (active) window.startSystemResize(grip.edges)
        }
    }

    // Edges, between the corners.
    ResizeGrip {
        edges: Qt.TopEdge
        cursor: Qt.SizeVerCursor
        x: Theme.resizeCorner
        width: window.width - 2 * Theme.resizeCorner
        height: Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.BottomEdge
        cursor: Qt.SizeVerCursor
        x: Theme.resizeCorner
        y: window.height - Theme.resizeBand
        width: window.width - 2 * Theme.resizeCorner
        height: Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.LeftEdge
        cursor: Qt.SizeHorCursor
        y: Theme.resizeCorner
        width: Theme.resizeBand
        height: window.height - 2 * Theme.resizeCorner
    }
    ResizeGrip {
        edges: Qt.RightEdge
        cursor: Qt.SizeHorCursor
        x: window.width - Theme.resizeBand
        y: Theme.resizeCorner
        width: Theme.resizeBand
        height: window.height - 2 * Theme.resizeCorner
    }

    // Corners: two thin strips each, 16 px along both edges, so they never cover a button.
    ResizeGrip {
        edges: Qt.TopEdge | Qt.LeftEdge
        cursor: Qt.SizeFDiagCursor
        width: Theme.resizeCorner
        height: Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.TopEdge | Qt.LeftEdge
        cursor: Qt.SizeFDiagCursor
        y: Theme.resizeBand
        width: Theme.resizeBand
        height: Theme.resizeCorner - Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.TopEdge | Qt.RightEdge
        cursor: Qt.SizeBDiagCursor
        x: window.width - Theme.resizeCorner
        width: Theme.resizeCorner
        height: Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.TopEdge | Qt.RightEdge
        cursor: Qt.SizeBDiagCursor
        x: window.width - Theme.resizeBand
        y: Theme.resizeBand
        width: Theme.resizeBand
        height: Theme.resizeCorner - Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.BottomEdge | Qt.LeftEdge
        cursor: Qt.SizeBDiagCursor
        y: window.height - Theme.resizeBand
        width: Theme.resizeCorner
        height: Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.BottomEdge | Qt.LeftEdge
        cursor: Qt.SizeBDiagCursor
        y: window.height - Theme.resizeCorner
        width: Theme.resizeBand
        height: Theme.resizeCorner - Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.BottomEdge | Qt.RightEdge
        cursor: Qt.SizeFDiagCursor
        x: window.width - Theme.resizeCorner
        y: window.height - Theme.resizeBand
        width: Theme.resizeCorner
        height: Theme.resizeBand
    }
    ResizeGrip {
        edges: Qt.BottomEdge | Qt.RightEdge
        cursor: Qt.SizeFDiagCursor
        x: window.width - Theme.resizeBand
        y: window.height - Theme.resizeCorner
        width: Theme.resizeBand
        height: Theme.resizeCorner - Theme.resizeBand
    }
}
