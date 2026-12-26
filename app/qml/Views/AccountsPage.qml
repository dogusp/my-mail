pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import MyMail

// Settings → Accounts (DESIGN §3.10): the note, the account list, Add an account and the closing
// note. The list is the core's `Accounts` model (ARCHITECTURE §9.2); this page reports moves and
// removals to it, starts sign-ins on `SignIn` (state 1 shows before the dialog opens) and says the
// core's announcements aloud.
//
// Keys (DESIGN §4.1): the list is one Tab stop; Up/Down move between accounts; Alt+Up/Alt+Down
// move the focused account (the focus stays on it); Menu, Shift+F10 or Enter open its menu.
// Tab from a row reaches its Sign in again button (when shown), its More button, then Add an
// account. Rows are dragged anywhere but on their buttons; a 2 px accent line shows where the
// row will land.
FocusScope {
    id: accountsPage

    required property var accounts
    required property var signIn
    property var adding: AddAccount
    // What it is shown in has the keys, and is not fading away.
    property bool engaged: true
    readonly property alias list: rows
    readonly property alias listControl: accountListControl
    readonly property alias menu: accountMenu
    readonly property alias addButton: addAccountButton
    // The row the menu was opened for, its account, and whether the keyboard opened it (the focus it gives
    // back is then shown).
    property int menuRow: -1
    property string menuAccountId
    property bool menuFromKeyboard: false
    readonly property int returnReason: menuFromKeyboard ? Qt.TabFocusReason : Qt.MouseFocusReason
    property int removalReason: Qt.MouseFocusReason
    readonly property alias removalQuestion: question
    // While a row is dragged: the row and where it would land (-1 when nothing is dragged).
    property int dragFrom: -1
    property int dropIndex: -1

    // Asks for the sign-in card in a dialog: for a new account, or again for an existing one.
    signal signInRequested(bool newAccount)
    // The account's own page.
    signal pageRequested(string accountId, bool fromKeyboard)

    implicitWidth: Theme.settingsWidth - Theme.settingsNavWidth
    implicitHeight: content.implicitHeight

    function moveAccount(from: int, to: int) {
        if (to < 0 || to >= rows.count || from === to)
            return
        accountsPage.accounts.moveAccount(from, to)
        rows.currentIndex = to
    }

    // Asks for the account in `row` to be removed. The core removes it, or asks first when something
    // would be lost with it. The focus this moves is shown when `reason` is the keyboard's.
    function removeAccount(row: int, reason: int) {
        removalReason = reason
        accountsPage.accounts.askRemoval(row)
    }

    // The focus goes to the row that took the account's place, or to Add an account when none is left.
    function focusAfterRemoval() {
        const next = rows.count > 0 ? accountListControl : addAccountButton
        next.forceActiveFocus(removalReason)
    }

    // The user goes elsewhere: no question comes, and one that is open is answered with Cancel.
    function leaveRemoval() {
        if (question.visible)
            question.close()
        else
            accountsPage.accounts.answerRemoval(false)
    }

    // Nothing has the keyboard but what this page is in.
    function focusIsLost(): bool {
        const now = accountsPage.Window.activeFocusItem
        for (let item = accountsPage.parent; now && item; item = item.parent) {
            if (item === now)
                return true
        }
        return !now
    }

    onVisibleChanged: if (!visible) leaveRemoval()
    Component.onDestruction: accounts.answerRemoval(false)

    // Shows the account with `accountId` (after it was added, or "Go to it"): it becomes the
    // current row and the list takes the focus, shown as from the keyboard when `reason` says so.
    function showAccount(accountId: string, reason: int): bool {
        for (let row = 0; row < rows.count; ++row) {
            const item = rows.itemAtIndex(row) as AccountRow
            if (item && item.accountId === accountId) {
                rows.currentIndex = row
                rows.positionViewAtIndex(row, ListView.Contain)
                accountListControl.forceActiveFocus(reason)
                return true
            }
        }
        return false
    }

    // Starts the sign-in first, so the dialog opens on state 1, never on first start's words.
    function signInAgain(accountId: string) {
        leaveRemoval()
        accountsPage.signIn.signInAgain(accountId)
        accountsPage.signInRequested(false)
    }

    function addAccount() {
        leaveRemoval()
        accountsPage.signInRequested(true)
    }

    // Opens the row's menu under its More button, right edges aligned, or at `point` (in the
    // row's coordinates) for a right-click. From the keyboard, its first item has the focus.
    function openMenu(row: int, point: var, fromKeyboard: bool) {
        const item = rows.itemAtIndex(row) as AccountRow
        if (!item)
            return
        menuRow = row
        menuAccountId = item.accountId
        menuFromKeyboard = fromKeyboard
        rows.currentIndex = row
        if (point) {
            const at = item.mapToItem(accountsPage, point.x, point.y)
            accountMenu.x = at.x
            accountMenu.y = at.y
        } else {
            const more = item.moreButton
            const at = more.mapToItem(accountsPage, more.width, more.height)
            accountMenu.x = at.x - accountMenu.width
            accountMenu.y = at.y + Theme.space4
        }
        if (fromKeyboard)
            accountMenu.openFromKeyboard()
        else
            accountMenu.open()
    }

    Connections {
        target: accountsPage.accounts

        function onAnnouncement(text: string) {
            accountsPage.Accessible.announce(text)
        }

        function onRemovalAsked(title: string, text: string) {
            accountMenu.close()
            question.title = title
            question.message = text
            if (accountsPage.removalReason === Qt.TabFocusReason)
                question.openFromKeyboard()
            else
                question.openFromPointer()
            // Not a menu that is just closing.
            question.returnFocusTo = accountListControl
        }

        function onRemovalWithdrawn() {
            question.close()
        }

        function onAccountRemoved(row: int) {
            rows.currentIndex = Math.min(row, rows.count - 1)
            if (!question.visible)
                accountsPage.focusAfterRemoval()
        }
    }

    ColumnLayout {
        id: content

        anchors.fill: parent
        spacing: 0

        Label {
            Layout.fillWidth: true
            Layout.bottomMargin: Theme.space12
            textStyle: Label.Note
            tone: Label.Muted
            text: "The order here is the order in the folder list. Drag a row, or press Alt+Up and Alt+Down."
            wrapMode: Text.Wrap
        }

        Rectangle {
            Layout.fillWidth: true
            implicitHeight: Theme.borderWidth
            color: Theme.border
        }

        // The list is one Tab stop: this control takes the focus and the keys, the rows draw it.
        T.Control {
            id: accountListControl

            objectName: "accountList"
            Layout.fillWidth: true
            implicitHeight: rows.contentHeight
            focusPolicy: Qt.StrongFocus
            focus: true
            padding: 0

            contentItem: ListView {
                id: rows

                model: accountsPage.accounts
                interactive: false
                currentIndex: 0
                // A list with rows always has a current one (after the last row went and one
                // came back, Undo, the index would stay -1 and the keys would act on nothing).
                onCountChanged: Qt.callLater(rows.keepACurrentRow)
                function keepACurrentRow() {
                    if (rows.count > 0 && rows.currentIndex < 0)
                        rows.currentIndex = 0
                }
                keyNavigationEnabled: false
                highlightFollowsCurrentItem: false
                boundsBehavior: Flickable.StopAtBounds

                delegate: AccountRow {
                    width: rows.width
                    signInWord: accountsPage.adding.signInWord(accountId)
                    listFocused: accountListControl.activeFocus
                    focusShown: accountListControl.visualFocus
                    onPressed: {
                        rows.currentIndex = index
                        accountListControl.forceActiveFocus(Qt.MouseFocusReason)
                        accountListControl.focusReason = Qt.MouseFocusReason
                    }
                    onMenuRequested: (point) => accountsPage.openMenu(index, point, false)
                    onMenuKeyed: accountsPage.openMenu(index, null, true)
                    onSignInAgainClicked: accountsPage.signInAgain(accountId)
                    onDragStarted: {
                        accountsPage.dragFrom = index
                        accountsPage.dropIndex = index
                    }
                    onDragMoved: (at) => accountsPage.dropIndex = at
                    onDragFinished: {
                        const from = accountsPage.dragFrom
                        const to = accountsPage.dropIndex
                        accountsPage.dragFrom = -1
                        accountsPage.dropIndex = -1
                        accountsPage.moveAccount(from, to)
                    }
                }

                // Where a dragged row will land: a 2 px accent line between rows.
                Rectangle {
                    objectName: "dropLine"
                    visible: accountsPage.dragFrom >= 0 && accountsPage.dropIndex >= 0
                             && accountsPage.dropIndex !== accountsPage.dragFrom
                    z: 2
                    width: rows.width
                    height: Theme.focusRingWidth
                    color: Theme.accent
                    y: {
                        const target = rows.itemAtIndex(accountsPage.dropIndex)
                        if (!target)
                            return 0
                        const edge = accountsPage.dropIndex > accountsPage.dragFrom
                                   ? target.y + target.height : target.y
                        return edge - height / 2
                    }
                }
            }

            Keys.onPressed: (event) => {
                const alt = event.modifiers & Qt.AltModifier
                const current = rows.currentIndex
                if (alt && event.key === Qt.Key_Up)
                    accountsPage.moveAccount(current, current - 1)
                else if (alt && event.key === Qt.Key_Down)
                    accountsPage.moveAccount(current, current + 1)
                else if (event.key === Qt.Key_Up && current > 0)
                    rows.currentIndex = current - 1
                else if (event.key === Qt.Key_Down && current < rows.count - 1)
                    rows.currentIndex = current + 1
                else if (event.key === Qt.Key_Home && rows.count > 0)
                    rows.currentIndex = 0
                else if (event.key === Qt.Key_End && rows.count > 0)
                    rows.currentIndex = rows.count - 1
                else if ((event.key === Qt.Key_Delete && event.modifiers === Qt.NoModifier || OwnKeys.deletes(event))
                         && rows.count > 0) {
                    // A key held down removes one account, not one after the other.
                    if (!event.isAutoRepeat)
                        accountsPage.removeAccount(current, Qt.TabFocusReason)
                } else if (event.key === Qt.Key_Menu
                         || OwnKeys.opensMenu(event)
                         || (event.key === Qt.Key_F10 && (event.modifiers & Qt.ShiftModifier))
                         || event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                    accountsPage.openMenu(current, null, true)
                else
                    return
                event.accepted = true
            }

            Accessible.role: Accessible.List
            Accessible.name: "Accounts"
        }

        Button {
            id: addAccountButton

            objectName: "addAccount"
            Layout.topMargin: Theme.space16
            variant: Button.Primary
            text: "Add an account"
            onClicked: accountsPage.addAccount()
        }

        Item {
            Layout.fillHeight: true
            Layout.minimumHeight: Theme.space16
        }

        Label {
            Layout.fillWidth: true
            textStyle: Label.Note
            tone: Label.Muted
            text: "Removing an account deletes only what my-mail keeps on this computer: its cached mail and its sign-in in your keyring. Nothing changes on the server."
            wrapMode: Text.Wrap
        }
    }

    // Something only this computer has would be lost with the account (DESIGN §3.10).
    ConfirmDialog {
        id: question

        objectName: "removalQuestion"
        property bool answered: false

        actionText: "Remove anyway"
        onAboutToShow: answered = false
        onConfirmed: {
            answered = true
            accountsPage.accounts.answerRemoval(true)
        }
        // Without an answer (Cancel, Esc, or the page went away) the account stays. The focus is given
        // only now: Undo may have brought the account back while this went.
        onClosed: {
            if (!answered)
                accountsPage.accounts.answerRemoval(false)
            else if (accountsPage.visible && accountsPage.engaged)
                accountsPage.focusAfterRemoval()
        }
    }

    Menu {
        id: accountMenu

        objectName: "accountMenu"
        name: "Account"
        readonly property bool first: accountsPage.menuRow === 0
        readonly property bool last: accountsPage.menuRow === rows.count - 1

        onClosed: {
            // Its row may be gone, and the focus with it. What a line of the menu opened keeps the focus.
            if (rows.count > 0 && accountsPage.focusIsLost())
                accountListControl.forceActiveFocus(accountsPage.returnReason)
        }

        MenuItem {
            objectName: "menuSignInAgain"
            text: accountsPage.adding.signInWord(accountsPage.menuAccountId)
            onTriggered: accountsPage.signInAgain(accountsPage.menuAccountId)
        }

        MenuItem {
            objectName: "menuSettings"
            text: "Account settings…"
            onTriggered: accountsPage.pageRequested(accountsPage.menuAccountId, accountsPage.menuFromKeyboard)
        }

        MenuSeparator {}

        MenuItem {
            objectName: "menuMoveUp"
            text: "Move up"
            shortcut: "Alt+Up"
            enabled: !accountMenu.first
            onTriggered: accountsPage.moveAccount(accountsPage.menuRow, accountsPage.menuRow - 1)
        }

        MenuItem {
            objectName: "menuMoveDown"
            text: "Move down"
            shortcut: "Alt+Down"
            enabled: !accountMenu.last
            onTriggered: accountsPage.moveAccount(accountsPage.menuRow, accountsPage.menuRow + 1)
        }

        MenuSeparator {}

        MenuItem {
            objectName: "menuRemove"
            text: "Remove from my-mail"
            shortcut: "Delete"
            destructive: true
            onTriggered: accountsPage.removeAccount(accountsPage.menuRow, accountsPage.returnReason)
        }
    }
}
