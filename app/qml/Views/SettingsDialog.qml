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
Dialog {
    id: dialog

    required property var settings
    required property var accounts
    required property var signIn
    property var adding: AddAccount
    property var accountPage: AccountPage
    // The other sections' objects. The core lists a section only once it has its object.
    property var preferences: null
    property var senders: null
    property var writing: null
    property var replies: null
    property var notifications: null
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

    function leaveAccount() {
        const keyboard = page?.backButton.visualFocus ?? false
        subPage = ""
        accountPage.close()
        accountsPage?.listControl.forceActiveFocus(keyboard ? Qt.TabFocusReason : Qt.OtherFocusReason)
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

    readonly property alias navigation: navControl
    readonly property alias signInDialog: signInPopup
    readonly property AccountsPage accountsPage: accountsLoader.item as AccountsPage

    title: "Settings"
    preferredWidth: Theme.settingsWidth
    preferredHeight: Theme.settingsHeight
    initialFocusItem: navControl

    // The account to show once the sign-in dialog has given the focus back.
    property string pendingAccount

    // Shows the account in Accounts (ARCHITECTURE §9.2: `SignIn.finished`), after a sign-in started
    // here.
    function showAccount(accountId: string) {
        const accountsIndex = dialog.settings.sections.indexOf("Accounts")
        if (accountsIndex >= 0)
            showSection(accountsIndex)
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
        pendingSetting = settingId
        if (opened)
            showPendingSetting()
    }

    function showPendingSetting() {
        const settingId = pendingSetting
        pendingSetting = ""
        if (settingId.length > 0 && page)
            page.reveal(settingId)
    }

    // Into a page inside the section, and back to the button that led there.
    function openSubPage(name: string, fromKeyboard: bool) {
        subPage = name
        page?.backButton.forceActiveFocus(fromKeyboard ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }

    function leaveSubPage(settingId: string) {
        const keyboard = page?.backButton.visualFocus ?? false
        subPage = ""
        const row = page?.rowOf(page.column, settingId) ?? null
        if (!row)
            return
        page.bringIntoSight(row)
        row.controlItem?.forceActiveFocus(keyboard ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }

    onOpened: {
        Qt.callLater(dialog.showPendingAccount)
        Qt.callLater(dialog.showPendingSetting)
    }
    onClosed: {
        subPage = ""
        accountPage.close()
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
                Layout.fillHeight: true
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
                        else
                            return
                        event.accepted = true
                    }

                    Accessible.role: Accessible.PageTabList
                    Accessible.name: "Settings sections"
                }

                Rectangle {
                    anchors.right: parent.right
                    anchors.top: parent.top
                    anchors.bottom: parent.bottom
                    width: Theme.borderWidth
                    color: Theme.border
                }
            }

            Item {
                objectName: "settingsPage"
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
                        Layout.fillHeight: true
                        visible: active
                        active: dialog.section === "Writing" && dialog.writing !== null
                        sourceComponent: SettingsWriting {
                            writing: dialog.writing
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
                        if (dialog.section === "Automatic replies" && dialog.replies)
                            return repliesPage
                        if (dialog.section === "Calendar" && dialog.calendar)
                            return calendarPage
                        if (dialog.section === "Notifications" && dialog.notifications)
                            return notificationsPage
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
            onCardRequested: (action, title) => dialog.cardTitle = title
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
            dialog.showPendingAccount()
        }
    }

    component NavigationItem: Rectangle {
        id: item

        required property int index
        required property string modelData
        readonly property bool selected: ListView.isCurrentItem

        width: ListView.view.width
        implicitHeight: Theme.control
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
            anchors.right: parent.right
            anchors.leftMargin: Theme.space10
            anchors.rightMargin: Theme.space10
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Base
            tone: item.selected ? Label.Normal : Label.Soft
            text: item.modelData
            elide: Text.ElideRight
            Accessible.ignored: true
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
            }
        }

        Accessible.role: Accessible.PageTab
        Accessible.name: modelData
        Accessible.selected: selected
        Accessible.selectable: true
    }
}
