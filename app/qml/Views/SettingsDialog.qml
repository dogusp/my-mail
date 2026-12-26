pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import MyMail

// Settings (DESIGN §3.9): the dialog frame, the section navigation on the left and the selected
// section on the right. The sections and the one shown are the core's (`Settings`,
// ARCHITECTURE §9.2), so it reopens at the section last shown; only the sections the core
// offers are listed. Changes apply at once: there is no Save and no Cancel.
//
// Keys: Esc, the Close button or Ctrl+, close it. The navigation is one Tab stop: Up/Down change
// the section at once, Home/End go to the first and last. Tab cycles navigation → the section's
// controls → Close and never leaves the dialog. It opens with the focus on the selected section
// and gives the focus back to what had it.
//
// Where there is one pane at a time (§3.44) the sections are a list, and Enter or a click opens the one chosen over
// it, with the way back in the header.
Dialog {
    id: dialog

    required property var settings
    required property var accounts
    required property var signIn
    property var adding: AddAccount
    property var accountPage: AccountPage
    property var beside: BesideCard
    // The other sections' objects. The core lists a section only once it has its object.
    property var preferences: null
    property var senders: null
    property var writing: null
    property var replies: null
    property var rules: null
    property var keys: null
    // `PeopleKeys`: the keys of others, inside Encryption.
    property var people: null
    property var notifications: null
    property var files: null
    property var saving: null
    property var shortcuts: null
    property var about: null
    // `CalendarSettings`, and `CalendarZones` for the second time zone.
    property var calendar: null
    property var calendarZones: null
    property var licences: null

    // Into the page of an account, and the card of what its rows change.
    function openAccount(accountId: string, fromKeyboard: bool) {
        dialog.accountPage.open(accountId)
        openSubPage("account", fromKeyboard)
    }

    // The page of an account from outside Settings (a toast): it opens at the page.
    property string pendingPage

    function showAccountPage(accountId: string) {
        const index = settings.sections.indexOf("Accounts")
        if (index < 0)
            return
        showSection(index)
        pendingPage = accountId
        if (opened)
            showPendingPage()
    }

    function showPendingPage() {
        const accountId = pendingPage
        pendingPage = ""
        if (accountId.length > 0)
            openAccount(accountId, keyboardFocus)
    }

    function leaveAccount() {
        const reason = leaveReason()
        ;(page as SettingsAccount)?.leaving()
        subPage = ""
        accountPage.close()
        accountsPage?.listControl.forceActiveFocus(reason)
    }

    // --- One pane at a time -------------------------------------------------------------------------

    PaneSteps {
        id: steps

        narrow: dialog.narrow
        // The page is open, and what lies over it is its own, unless the keyboard chooses among the sections.
        onSecond: dialog.visible && (!navControl.activeFocus || dialog.subPage.length > 0)
        onSecondEntered: (reason) => dialog.enterSection(reason)
        onFirstEntered: (reason) => navControl.forceActiveFocus(reason)
    }

    backText: !steps.canGoBack ? "" : subPage.length > 0 ? page?.backText ?? "Settings"
        : writingPage?.editing ? "Writing" : "Settings"
    onBackRequested: (reason) => {
        if (subPage.length > 0 && page) {
            wayBack = reason
            page.backRequested()
        } else if (!writingPage?.leaveEditor(reason)) {
            steps.back(reason)
        }
    }

    // --- The keys of others, and one person's ----------------------------------------------------------

    // Seen from the list to a person and back; the core tells about them only then.
    readonly property bool peopleOpen: people !== null && (subPage === "people" || subPage === "person")
    // The row that led to the person.
    property int personRow: 0
    // A row was pressed, which opens the page itself.
    property bool personOpening: false

    onPeopleOpenChanged: {
        if (peopleOpen)
            people.open()
        else
            people?.leave()
    }

    function openPerson(row: int, fromKeyboard: bool) {
        personOpening = true
        const isPerson = people.openRow(row)
        personOpening = false
        if (!isPerson)
            return
        personRow = row
        openSubPage("person", fromKeyboard)
    }

    // The page of a person from outside Settings (a message): the core opens it as soon as the people are here.
    property string pendingPerson

    function showPerson(address: string) {
        showSetting("Encryption", "people-keys")
        pendingPerson = address
        if (opened)
            showPendingPerson()
    }

    function showPendingPerson() {
        const address = pendingPerson
        pendingPerson = ""
        if (address.length === 0 || people === null)
            return
        openSubPage("people", keyboardFocus)
        people.showPerson(address)
    }

    function leavePerson() {
        const reason = leaveReason()
        subPage = "people"
        people.leavePerson();
        (page as SettingsPeople)?.focusRow(personRow, reason)
    }

    Connections {
        target: dialog.people

        // The keys were removed, here or by another my-mail.
        function onPersonChanged() {
            if (dialog.people.person.length === 0 && dialog.subPage === "person") {
                dialog.leavePerson()
            } else if (dialog.people.person.length > 0 && dialog.subPage === "people" && !dialog.personOpening) {
                dialog.personRow = 0
                dialog.openSubPage("person", dialog.keyboardFocus)
            }
        }
    }

    // How the header's way back was asked for, while it is gone; -1 for the page's own.
    property int wayBack: -1

    function leaveReason(): int {
        const reason = wayBack >= 0 ? wayBack : page?.backButton.visualFocus ? Qt.TabFocusReason : Qt.OtherFocusReason
        wayBack = -1
        return reason
    }

    // To the first thing of the section that takes the keyboard.
    function enterSection(reason: int) {
        contentItem.Accessible.announce(section)
        focusSection(reason)
    }

    function focusSection(reason: int) {
        const first = rightSide.nextItemInFocusChain(true)
        for (let at = first; at; at = at.parent) {
            if (at === rightSide) {
                first.forceActiveFocus(reason)
                return
            }
        }
        backButton.forceActiveFocus(reason)
    }

    // What had the keyboard is not there in this width (the arrow of one of the headers), or was closed and left it to
    // nothing: it goes on in what is open.
    readonly property Item focusItem: contentItem.Window.activeFocusItem
    onFocusItemChanged: settle.start()
    onNarrowChanged: settle.start()

    readonly property Timer settle: Timer {
        interval: 0
        onTriggered: dialog.settleFocus()
    }

    function settleFocus() {
        if (!opened || !engaged || !focusItem)
            return
        let nowhere = false
        for (let at = contentItem; at; at = at.parent)
            nowhere = nowhere || at === focusItem
        if (focusItem.visible && !nowhere)
            return
        const reason = focusReason()
        if (subPage.length > 0)
            (narrow ? backButton : page?.backButton)?.forceActiveFocus(reason)
        else if (steps.canGoBack || focusItem === backButton)
            focusSection(reason)
        else
            navControl.forceActiveFocus(reason)
    }

    // The section comes at once, not the list; the keyboard waits on the way back until it is there.
    function skipList() {
        if (!narrow || steps.opened)
            return
        steps.show()
        if (visible)
            backButton.forceActiveFocus(focusReason())
    }

    function focusReason(): int {
        return keyboardFocus ? Qt.TabFocusReason : Qt.OtherFocusReason
    }

    property string cardTitle: "Sign in again"

    // The core opened a card for an account that is here.
    function showCard() {
        if (!signInPopup.visible)
            signInPopup.show(false, dialog.cardTitle, dialog.keyboardFocus)
        dialog.cardTitle = "Sign in again"
    }

    Connections {
        target: dialog.accountPage

        // The account was removed meanwhile.
        function onShownChanged() {
            if (!dialog.accountPage.shown && dialog.subPage === "account")
                dialog.leaveAccount()
        }
    }

    readonly property string section: settings.sections[settings.section] ?? ""
    // A page inside a section: "senders" in Mail, "licences" in About, or none.
    property string subPage
    // The row whose button led to it, for the way back.
    property string returnSetting
    // The page shown now, when it has the whole right side (SettingsPage).
    readonly property SettingsPage page: pageLoader.item as SettingsPage

    // "Show me how" for links to addresses, and the command palette.
    signal mailLinkHelpRequested()
    signal paletteRequested()
    // "Find a key…": the panel that asks servers once its own button is pressed.
    signal findKeyRequested(address: string, name: string, fromKeyboard: bool)
    // The contacts, from the replies that go to them only.
    signal contactsRequested()

    readonly property alias navigation: navControl
    readonly property alias signInDialog: signInPopup
    readonly property alias besideDialog: besidePopup
    readonly property AccountsPage accountsPage: accountsLoader.item as AccountsPage
    readonly property SettingsWriting writingPage: writingLoader.item as SettingsWriting

    title: "Settings"
    preferredWidth: Theme.settingsWidth
    preferredHeight: Theme.settingsHeight
    initialFocusItem: steps.firstShown ? navControl : backButton

    // The sign-in that runs was asked for by a row of Import and export.
    property bool forImport: false

    Connections {
        target: dialog.files
        enabled: dialog.visible

        function onSignInRequested(accountId: string) {
            dialog.forImport = true
            dialog.signIn.signInAgain(accountId)
            signInPopup.show(false, "Sign in again", dialog.keyboardFocus)
        }

        function onPermissionRequested(accountId: string, what: string) {
            dialog.forImport = true
            dialog.signIn.allowImport(accountId, what)
            signInPopup.show(false, "Import and export", dialog.keyboardFocus)
        }
    }

    // The account to show once the sign-in dialog has given the focus back.
    property string pendingAccount

    // Shows the account in Accounts (ARCHITECTURE §9.2: `SignIn.finished`), after a sign-in started
    // here.
    function showAccount(accountId: string) {
        // Signed in for an import that waits: the keyboard stays with it.
        if (dialog.forImport) {
            dialog.forImport = false
            return
        }
        const accountsIndex = dialog.settings.sections.indexOf("Accounts")
        if (accountsIndex >= 0)
            showSection(accountsIndex)
        skipList()
        // Still opening (its own first focus would come after), or under the sign-in dialog:
        // shown once that is over.
        if (signInPopup.visible || !dialog.opened) {
            pendingAccount = accountId
            return
        }
        const page = dialog.accountsPage
        if (page)
            page.showAccount(accountId, dialog.keyboardFocus ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }

    function showPendingAccount() {
        const accountId = dialog.pendingAccount
        dialog.pendingAccount = ""
        if (accountId.length > 0 && dialog.opened)
            dialog.showAccount(accountId)
    }

    // Opens at a setting: its row is marked and the keyboard is on it (DESIGN §3.9).
    property string pendingSetting

    function showSetting(sectionName: string, settingId: string) {
        const index = settings.sections.indexOf(sectionName)
        if (index < 0)
            return
        subPage = ""
        showSection(index)
        skipList()
        pendingSetting = settingId
        if (opened)
            showPendingSetting()
    }

    function showPendingSetting() {
        const settingId = pendingSetting
        pendingSetting = ""
        const keysPage = page as SettingsEncryption
        if (settingId.length > 0 && keysPage)
            keysPage.show(settingId)
        else if (settingId.length > 0 && page)
            page.reveal(settingId)
        else if (steps.canGoBack && backButton.activeFocus)
            enterSection(focusReason())
    }

    // Into a page inside the section, and back to the button that led there.
    function openSubPage(name: string, fromKeyboard: bool) {
        subPage = name
        steps.show();
        (narrow ? backButton : page?.backButton)?.forceActiveFocus(fromKeyboard ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }

    function leaveSubPage(settingId: string) {
        const reason = leaveReason()
        subPage = ""
        const row = page?.rowOf(page.column, settingId) ?? null
        if (!row)
            return
        page.bringIntoSight(row)
        row.controlItem?.forceActiveFocus(reason)
    }

    onOpened: {
        Qt.callLater(dialog.showPendingAccount)
        Qt.callLater(dialog.showPendingSetting)
        Qt.callLater(dialog.showPendingPage)
        Qt.callLater(dialog.showPendingPerson)
    }
    onClosed: {
        (page as SettingsAccount)?.leaving()
        subPage = ""
        accountPage.close()
        steps.reset()
    }

    Binding {
        target: dialog.page
        when: dialog.page !== null
        property: "backAbove"
        value: dialog.narrow
    }

    function showSection(index: int) {
        if (index < 0 || index >= navList.count || index === dialog.settings.section)
            return
        dialog.subPage = ""
        dialog.settings.showSection(index)
        dialog.contentItem.Accessible.announce(dialog.settings.sections[index])
    }

    Shortcut {
        sequence: "Ctrl+,"
        enabled: dialog.opened
        onActivated: dialog.close()
    }

    contentItem: FocusScope {
        implicitWidth: Theme.settingsWidth
        implicitHeight: Theme.settingsHeight - Theme.dialogHeaderHeight

        RowLayout {
            anchors.fill: parent
            spacing: 0

            Rectangle {
                visible: steps.firstShown
                Layout.fillHeight: true
                Layout.fillWidth: steps.narrow
                Layout.preferredWidth: Math.min(Math.max(Theme.settingsNavWidth, Theme.scaled(Theme.settingsNavText)),
                                                Math.round(dialog.width / 3))
                color: Theme.none

                // The navigation is one Tab stop: this control takes the focus and the keys.
                T.Control {
                    id: navControl

                    objectName: "settingsNavigation"
                    anchors.fill: parent
                    topPadding: Theme.space12
                    bottomPadding: Theme.space12
                    leftPadding: Theme.space10
                    rightPadding: Theme.space10 + Theme.borderWidth
                    focusPolicy: Qt.StrongFocus
                    focus: true

                    contentItem: ListView {
                        id: navList

                        model: dialog.settings.sections
                        currentIndex: dialog.settings.section
                        spacing: Theme.space2
                        // Larger text or a low window: the current one stays in sight.
                        highlightMoveDuration: 0
                        interactive: contentHeight > height
                        clip: interactive
                        boundsBehavior: Flickable.StopAtBounds
                        acceptedButtons: Qt.NoButton
                        keyNavigationEnabled: false

                        delegate: NavigationItem {}
                    }

                    Keys.onPressed: (event) => {
                        if (event.key === Qt.Key_Up)
                            dialog.showSection(navList.currentIndex - 1)
                        else if (event.key === Qt.Key_Down)
                            dialog.showSection(navList.currentIndex + 1)
                        else if (event.key === Qt.Key_Home)
                            dialog.showSection(0)
                        else if (event.key === Qt.Key_End)
                            dialog.showSection(navList.count - 1)
                        else if (steps.narrow && (event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                                                  || event.key === Qt.Key_Space))
                            steps.open(navControl, Qt.TabFocusReason)
                        else
                            return
                        event.accepted = true
                    }

                    Accessible.role: steps.narrow ? Accessible.List : Accessible.PageTabList
                    Accessible.name: "Settings sections"
                }

                Rectangle {
                    visible: !steps.narrow
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.bottom: parent.bottom
                    width: Theme.borderWidth
                    color: Theme.border
                }
            }

            FocusScope {
                id: rightSide

                objectName: "settingsPage"
                visible: steps.secondShown
                Layout.fillWidth: true
                Layout.fillHeight: true

                // Sections with a layout of their own under the title.
                ColumnLayout {
                    anchors.fill: parent
                    anchors.topMargin: Theme.settingsContentPaddingTop
                    anchors.bottomMargin: Theme.settingsContentPaddingBottom
                    anchors.leftMargin: Theme.settingsContentPaddingLeft
                    anchors.rightMargin: Theme.settingsContentPaddingRight
                    visible: !pageLoader.sourceComponent
                    spacing: Theme.space6

                    Label {
                        objectName: visible ? "sectionTitle" : ""
                        visible: !dialog.writingPage?.editing
                        Layout.fillWidth: true
                        textStyle: Label.Title
                        text: dialog.section
                        Accessible.role: Accessible.Heading
                    }

                    Loader {
                        id: accountsLoader

                        Layout.fillWidth: true
                        Layout.fillHeight: true
                        visible: active
                        active: dialog.section === "Accounts" && dialog.subPage !== "account"
                        sourceComponent: AccountsPage {
                            accounts: dialog.accounts
                            signIn: dialog.signIn
                            adding: dialog.adding
                            onSignInRequested: (newAccount) => {
                                if (newAccount)
                                    signInPopup.add(dialog.keyboardFocus)
                                else
                                    signInPopup.show(false, "Sign in again", dialog.keyboardFocus)
                            }
                            onPageRequested: (accountId, fromKeyboard) => dialog.openAccount(accountId, fromKeyboard)
                        }
                    }

                    Loader {
                        id: writingLoader

                        objectName: "writingPage"
                        Layout.fillWidth: true
                        // The page keeps that much free for its focus rings: what it shows stands under the title, as on the other pages.
                        Layout.leftMargin: -Theme.space4
                        Layout.rightMargin: -Theme.space4
                        Layout.fillHeight: true
                        visible: active
                        active: dialog.section === "Writing" && dialog.writing !== null
                        sourceComponent: SettingsWriting {
                            writing: dialog.writing
                            narrow: dialog.narrow
                        }
                    }

                    // Keeps the title at the top while no page takes the height.
                    Item {
                        visible: !accountsLoader.active && !writingLoader.active
                        Layout.fillHeight: true
                    }
                }

                // Sections that scroll as a whole, up to the dialog's edges.
                Loader {
                    id: pageLoader

                    anchors.fill: parent
                    sourceComponent: {
                        if (dialog.section === "Accounts" && dialog.subPage === "account")
                            return accountPageView
                        if (dialog.section === "Appearance" && dialog.preferences)
                            return appearancePage
                        if (dialog.section === "Mail" && dialog.preferences)
                            return dialog.subPage === "senders" && dialog.senders ? sendersPage : mailPage
                        if (dialog.section === "Rules" && dialog.rules)
                            return rulesPage
                        if (dialog.section === "Encryption" && dialog.keys)
                            return dialog.peopleOpen ? dialog.subPage === "person" ? personPage : peoplePage : encryptionPage
                        if (dialog.section === "Automatic replies" && dialog.replies)
                            return repliesPage
                        if (dialog.section === "Calendar" && dialog.calendar)
                            return calendarPage
                        if (dialog.section === "Notifications" && dialog.notifications)
                            return notificationsPage
                        if (dialog.section === "Import and export" && dialog.files)
                            return filesPage
                        if (dialog.section === "Keyboard" && dialog.shortcuts)
                            return keyboardPage
                        if (dialog.section === "About" && dialog.about)
                            return dialog.subPage === "licences" && dialog.licences ? licencesPage : aboutPage
                        return null
                    }
                }

                Accessible.role: Accessible.PageTab
                Accessible.name: dialog.section
            }
        }
    }

    Component {
        id: accountPageView

        SettingsAccount {
            account: dialog.accountPage
            onBackRequested: dialog.leaveAccount()
            onCardRequested: (action, title) => {
                if (action === "calendar" || action === "contacts") {
                    besidePopup.title = title
                    besidePopup.askedBy = action
                } else
                    dialog.cardTitle = title
            }
        }
    }

    Component {
        id: appearancePage

        SettingsAppearance {
            preferences: dialog.preferences
        }
    }
    Component {
        id: mailPage

        SettingsMail {
            preferences: dialog.preferences
            onSendersRequested: (fromKeyboard) => dialog.openSubPage("senders", fromKeyboard)
            onMailLinkHelpRequested: dialog.mailLinkHelpRequested()
        }
    }
    Component {
        id: encryptionPage

        SettingsEncryption {
            keys: dialog.keys
            onPeopleRequested: (fromKeyboard) => dialog.openSubPage("people", fromKeyboard)
        }
    }
    Component {
        id: peoplePage

        SettingsPeople {
            people: dialog.people
            onBackRequested: dialog.leaveSubPage("people-keys")
            onPersonRequested: (row, fromKeyboard) => dialog.openPerson(row, fromKeyboard)
            onFindRequested: (address, name, fromKeyboard) => dialog.findKeyRequested(address, name, fromKeyboard)
        }
    }
    Component {
        id: personPage

        SettingsPerson {
            people: dialog.people
            onBackRequested: dialog.leavePerson()
            onFindRequested: (address, name, fromKeyboard) => dialog.findKeyRequested(address, name, fromKeyboard)
        }
    }
    Component {
        id: calendarPage

        SettingsCalendar {
            settings: dialog.calendar
            zones: dialog.calendarZones
        }
    }
    Component {
        id: notificationsPage

        SettingsNotifications {
            notifications: dialog.notifications
        }
    }
    Component {
        id: filesPage

        SettingsFiles {
            files: dialog.files
            saving: dialog.saving
        }
    }
    Component {
        id: sendersPage

        SettingsSenders {
            senders: dialog.senders
            onBackRequested: dialog.leaveSubPage("senders")
        }
    }

    Component {
        id: repliesPage

        SettingsReplies {
            replies: dialog.replies
            onContactsRequested: dialog.contactsRequested()
        }
    }
    Component {
        id: rulesPage

        SettingsRules {
            rules: dialog.rules
        }
    }
    Component {
        id: keyboardPage

        SettingsKeyboard {
            shortcuts: dialog.shortcuts
            onPaletteRequested: {
                dialog.close()
                dialog.paletteRequested()
            }
        }
    }
    Component {
        id: aboutPage

        SettingsAbout {
            about: dialog.about
            onLicencesRequested: (own, fromKeyboard) => {
                dialog.licences.show(own)
                dialog.returnSetting = own ? "licence" : "licences"
                dialog.openSubPage("licences", fromKeyboard)
            }
        }
    }
    Component {
        id: licencesPage

        SettingsLicences {
            licences: dialog.licences
            onBackRequested: dialog.leaveSubPage(dialog.returnSetting)
        }
    }

    // The sign-in card over Settings, for Add an account and Sign in again.
    SignInDialog {
        id: signInPopup

        signIn: dialog.signIn
        adding: dialog.adding
        onClosed: {
            dialog.forImport = false
            dialog.showPendingAccount()
        }
    }

    // The calendar and the contacts beside a mail server, from their rows (DESIGN §3.35).
    BesideDialog {
        id: besidePopup

        // The row of the account's page that it was opened from.
        property string askedBy: ""

        beside: dialog.beside
        onClosed: (dialog.page as SettingsAccount)?.returnTo(askedBy)
    }

    component NavigationItem: Rectangle {
        id: item

        required property int index
        required property string modelData
        readonly property bool selected: ListView.isCurrentItem

        width: ListView.view.width
        implicitHeight: steps.narrow ? Theme.controlLg : Theme.control
        radius: Theme.radiusControl
        color: selected ? Theme.selection : Theme.none

        Rectangle {
            anchors.fill: parent
            radius: parent.radius
            color: !item.selected && itemHover.hovered ? Theme.hover : Theme.none
        }

        // The selection bar at the leading edge, inside the item.
        Rectangle {
            visible: item.selected
            anchors.left: parent.left
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            width: Theme.selectionBar
            radius: Theme.selectionBar / 2
            color: Theme.accent
        }

        Label {
            anchors.left: parent.left
            anchors.right: opens.visible ? opens.left : parent.right
            anchors.leftMargin: Theme.space10
            anchors.rightMargin: Theme.space10
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Base
            tone: item.selected ? Label.Normal : Label.Soft
            text: item.modelData
            elide: Text.ElideRight
            Accessible.ignored: true
        }

        Icon {
            id: opens

            visible: steps.narrow
            anchors.right: parent.right
            anchors.rightMargin: Theme.space10
            anchors.verticalCenter: parent.verticalCenter
            glyph: "chevron-right"
            size: Theme.iconSm
            color: item.selected ? Theme.text : Theme.muted
        }

        FocusRing {
            shown: item.selected && navControl.visualFocus
            inside: true
            targetRadius: Theme.radiusControl
        }

        HoverHandler {
            id: itemHover
        }

        TapHandler {
            onTapped: {
                dialog.showSection(item.index)
                navControl.forceActiveFocus(Qt.MouseFocusReason)
                // Already focused, the control keeps its old reason; a click never shows the ring.
                navControl.focusReason = Qt.MouseFocusReason
                if (steps.narrow)
                    steps.open(navControl, Qt.OtherFocusReason)
            }
        }

        Accessible.role: steps.narrow ? Accessible.ListItem : Accessible.PageTab
        Accessible.name: modelData
        Accessible.selected: selected
        Accessible.selectable: true
    }
}
