import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Settings (DESIGN §3.9) and Settings → Accounts (§3.10) with the toast of a removal (§3.8),
// driven through the stand-in core objects.
TestCase {
    id: testCase

    name: "SettingsDialog"
    width: 1280
    height: 800
    visible: true
    when: windowShown

    Component {
        id: harness

        FocusScope {
            id: root

            property alias opener: opener
            property alias dialog: dialog
            property alias settings: settings
            property alias accounts: accounts
            property alias toasts: toasts
            property alias signIn: signIn
            property alias adding: adding
            property alias accountPage: accountPage
            property alias host: host

            width: testCase.width
            height: testCase.height
            focus: true

            Core.Settings {
                id: settings
            }
            Core.Toasts {
                id: toasts
            }
            Core.Accounts {
                id: accounts

                toasts: toasts
            }
            Core.SignIn {
                id: signIn
            }
            Core.AddAccount {
                id: adding
            }
            Core.AccountPage {
                id: accountPage
            }

            Button {
                id: opener

                x: 10
                y: 10
                text: "Settings"
                onClicked: dialog.openFromPointer()
            }

            SettingsDialog {
                id: dialog

                settings: settings
                accounts: accounts
                signIn: signIn
                adding: adding
                accountPage: accountPage
            }

            ToastHost {
                id: host

                toasts: toasts
            }
        }
    }

    Component {
        id: notificationsObject

        Core.Notifications {}
    }

    Component {
        id: sendersObject

        Core.PictureSenders {}
    }

    Component {
        id: writingObject

        Core.Writing {}
    }

    function test_the_writing_page_has_the_whole_height() {
        const root = make()
        root.dialog.writing = createTemporaryObject(writingObject, testCase)
        root.settings.sections = ["Accounts", "Writing"]
        root.settings.section = 1
        root.dialog.openFromPointer()
        tryCompare(root.dialog, "opened", true)
        const page = findChild(root.dialog.contentItem, "writingPage")
        const around = findChild(root.dialog.contentItem, "settingsPage")
        tryVerify(() => page.mapToItem(around, 0, page.height).y >= around.height - Theme.settingsContentPaddingBottom - 1)
        // What it shows stands under the title, on both sides.
        const none = findChild(page, "noSignatures")
        compare(none.mapToItem(around, 0, 0).x, Theme.settingsContentPaddingLeft)
        compare(none.mapToItem(around, none.width, 0).x, around.width - Theme.settingsContentPaddingRight)
    }

    // The page has the dialog's whole height: nothing is cut off while there is room under it.
    function test_the_notifications_page_has_the_whole_height() {
        const root = make()
        root.dialog.notifications = createTemporaryObject(notificationsObject, testCase)
        root.settings.sections = ["Accounts", "Notifications"]
        root.settings.section = 1
        root.dialog.openFromPointer()
        tryCompare(root.dialog, "opened", true)
        const control = findChild(root.dialog.contentItem, "showNextMeeting")
        verify(control)
        let page = control
        while (page && page.title !== "Notifications")
            page = page.parent
        verify(page)
        const bottom = page.mapToItem(root.dialog.contentItem, 0, page.height).y
        verify(Math.abs(bottom - root.dialog.contentItem.height) <= 1, bottom)
        root.dialog.notifications = null
    }

    function make() {
        const h = createTemporaryObject(harness, testCase)
        verify(h)
        h.forceActiveFocus()
        return h
    }

    // Opened from the keyboard, as `Ctrl+,` does: the focus shows.
    function openFromKeyboard(h) {
        h.opener.forceActiveFocus(Qt.TabFocusReason)
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        if (h.dialog.accountsPage)
            waitForPolish(h.dialog.accountsPage.list)
        return h.dialog.accountsPage
    }

    function cleanup() {
        const window = testCase.Window.window
        window.width = testCase.width
        window.height = testCase.height
        Session.reset()
    }

    function rowAt(page, index) {
        return page.list.itemAtIndex(index)
    }

    function names(h) {
        const list = []
        for (let i = 0; i < h.accounts.count; ++i)
            list.push(h.accounts.get(i).displayName)
        return list
    }

    // --- The frame (§3.9) -------------------------------------------------------------------

    function test_size_and_place() {
        const h = make()
        openFromKeyboard(h)
        compare(h.dialog.width, Theme.settingsWidth)
        compare(h.dialog.height, Theme.settingsHeight)
        compare(h.dialog.x, (testCase.width - Theme.settingsWidth) / 2)
        compare(h.dialog.y, 90, "10 px above centre: top 90 in an 800 px window")
        compare(h.dialog.title, "Settings")
        compare(findChild(h.dialog.header, "dialogTitle").text, "Settings")
        compare(findChild(h.dialog.header, "dialogTitle").textStyle, Label.Heading)
        compare(h.dialog.header.height, Theme.dialogHeaderHeight)
        verify(h.dialog.modal)
        compare(h.dialog.background.elevation, FloatingSurface.Dialog)
    }

    function test_a_small_window_shrinks_it() {
        const window = testCase.Window.window
        const h = make()
        window.width = 700
        window.height = 500
        openFromKeyboard(h)
        compare(h.dialog.width, 700 - 2 * Theme.dialogMarginNarrow)
        compare(h.dialog.height, 500 - 2 * Theme.dialogMarginNarrow)
        compare(h.dialog.y, Theme.dialogMarginNarrow)
        window.width = testCase.width
        window.height = testCase.height
    }

    // --- One pane at a time (§3.44) -------------------------------------------------------------------

    function makeNarrow(width) {
        const window = testCase.Window.window
        window.width = width ?? 500
        window.height = 600
        tryCompare(window.contentItem, "width", window.width)
        const h = make()
        h.width = Qt.binding(() => window.width)
        h.height = Qt.binding(() => window.height)
        h.dialog.preferences = createTemporaryObject(preferencesObject, testCase)
        h.dialog.writing = createTemporaryObject(writingObject, testCase)
        h.dialog.senders = createTemporaryObject(sendersObject, testCase)
        return h
    }

    function part(h, name) {
        const found = findChild(h.dialog.contentItem, name)
        verify(found, name)
        return found
    }

    function onTheList(h) {
        tryVerify(() => h.dialog.navigation.visible && !part(h, "settingsPage").visible)
        verify(!h.dialog.backButton.visible)
        compare(findChild(h.dialog.header, "dialogTitle").text, "Settings")
    }

    function test_the_sections_are_a_list_first() {
        const h = makeNarrow()
        h.settings.section = 2
        openFromKeyboard(h)
        compare(h.dialog.width, 476)
        onTheList(h)
        verify(h.dialog.navigation.activeFocus)
        const list = h.dialog.navigation.contentItem
        compare(list.itemAtIndex(2).height, Theme.controlLg)
        compare(h.dialog.navigation.width, h.dialog.width - 0)
        keyClick(Qt.Key_Up)
        compare(h.settings.section, 1)
        onTheList(h)
        keyClick(Qt.Key_Return)
        tryVerify(() => part(h, "settingsPage").visible && !h.dialog.navigation.visible)
        compare(h.dialog.backText, "Settings")
        compare(h.dialog.backButton.Accessible.name, "Back to Settings")
        let at = testCase.Window.window.activeFocusItem
        while (at && at !== part(h, "settingsPage"))
            at = at.parent
        verify(at, "the keyboard is in the page")
        keyClick(Qt.Key_Escape)
        onTheList(h)
        verify(h.dialog.navigation.activeFocus && h.dialog.navigation.visualFocus)
        compare(h.settings.section, 1, "the one last used is selected")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.visible)
        verify(h.opener.activeFocus)
        // Opened again it begins with the list.
        openFromKeyboard(h)
        onTheList(h)
    }

    function test_a_click_opens_a_section_and_the_arrow_goes_back() {
        const h = makeNarrow()
        h.dialog.openFromPointer()
        tryVerify(() => h.dialog.opened)
        const list = h.dialog.navigation.contentItem
        mouseClick(list.itemAtIndex(1))
        tryVerify(() => part(h, "settingsPage").visible)
        compare(h.settings.section, 1)
        mouseClick(h.dialog.backButton)
        onTheList(h)
        verify(!h.dialog.navigation.visualFocus)
    }

    // From a link or the palette the page comes at once.
    function test_a_setting_comes_at_once_data() {
        return [{ tag: "before it opens", early: true }, { tag: "while it is open", early: false }]
    }

    function test_a_setting_comes_at_once(data) {
        const h = makeNarrow()
        if (!data.early)
            openFromKeyboard(h)
        h.dialog.showSetting("Mail", "senders")
        if (data.early)
            openFromKeyboard(h)
        tryVerify(() => part(h, "settingsPage").visible && !h.dialog.navigation.visible)
        compare(h.dialog.section, "Mail")
        const row = h.dialog.page.rowOf(h.dialog.page.column, "senders")
        tryVerify(() => row.controlItem.activeFocus)
        keyClick(Qt.Key_Left, Qt.AltModifier)
        onTheList(h)
        verify(h.dialog.navigation.activeFocus)
    }

    // Two steps: the page inside a section, then the section, then the list.
    function test_a_page_inside_a_section_goes_back_there() {
        const h = makeNarrow()
        h.dialog.showSetting("Mail", "senders")
        openFromKeyboard(h)
        const row = h.dialog.page.rowOf(h.dialog.page.column, "senders")
        tryVerify(() => row.controlItem.activeFocus)
        keyClick(Qt.Key_Space)
        tryCompare(h.dialog, "subPage", "senders")
        compare(h.dialog.backText, "Mail")
        verify(!h.dialog.page.backButton.visible, "the header has it")
        verify(h.dialog.backButton.activeFocus)
        keyClick(Qt.Key_Escape)
        compare(h.dialog.subPage, "")
        compare(h.dialog.backText, "Settings")
        tryVerify(() => h.dialog.page.rowOf(h.dialog.page.column, "senders").controlItem.activeFocus)
        keyClick(Qt.Key_Escape)
        onTheList(h)
    }

    function test_an_accounts_page_has_accounts_beside_its_arrow() {
        const h = makeNarrow()
        openFromKeyboard(h)
        keyClick(Qt.Key_Return)
        tryVerify(() => part(h, "settingsPage").visible)
        h.dialog.openAccount("a2", true)
        compare(h.dialog.backText, "Accounts")
        verify(h.dialog.backButton.activeFocus)
        mouseClick(h.dialog.backButton)
        compare(h.dialog.subPage, "")
        compare(h.accountPage.shown, false)
        verify(h.dialog.accountsPage.listControl.activeFocus)
        // Removed meanwhile, the same.
        h.dialog.openAccount("a2", true)
        h.accountPage.shown = false
        compare(h.dialog.subPage, "")
        compare(h.dialog.backText, "Settings")
    }

    // A signature is a third step.
    function test_a_signature_goes_back_to_the_page() {
        const h = makeNarrow()
        h.settings.section = h.settings.sections.indexOf("Writing")
        openFromKeyboard(h)
        keyClick(Qt.Key_Return)
        const names = part(h, "signatureNames")
        tryVerify(() => names.activeFocus)
        compare(h.dialog.backText, "Settings")
        keyClick(Qt.Key_Return)
        tryCompare(h.dialog, "backText", "Writing")
        verify(h.dialog.writingPage.editor.activeFocus)
        keyClick(Qt.Key_Escape)
        compare(h.dialog.backText, "Settings")
        verify(names.activeFocus)
        keyClick(Qt.Key_Escape)
        onTheList(h)
    }

    // The window gets wide and narrow again while it is open.
    function test_the_window_changes_while_it_is_open() {
        const window = testCase.Window.window
        const h = makeNarrow()
        openFromKeyboard(h)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Home)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryVerify(() => part(h, "settingsPage").visible)
        window.width = 1000
        tryVerify(() => h.dialog.navigation.visible && part(h, "settingsPage").visible)
        verify(!h.dialog.backButton.visible)
        window.width = 500
        tryVerify(() => !h.dialog.navigation.visible && part(h, "settingsPage").visible,
                  1000, "what has the keyboard stays")
        keyClick(Qt.Key_Escape)
        onTheList(h)
    }

    // --- Getting narrow and wide while something is open over a page ---------------------------------------

    function resize(h, width) {
        const window = testCase.Window.window
        window.width = width
        tryCompare(window.contentItem, "width", width)
        waitForRendering(h)
        wait(20)
    }

    function onAPage(h) {
        let at = testCase.Window.window.activeFocusItem
        verify(at.visible)
        while (at && at !== part(h, "settingsPage"))
            at = at.parent
        verify(at, "the keyboard is in the page")
    }

    function test_the_card_keeps_its_page_data() {
        return [{ tag: "keyboard", pointer: false }, { tag: "pointer", pointer: true }]
    }

    function test_the_card_keeps_its_page(data) {
        const h = makeNarrow(1000)
        openFromKeyboard(h)
        const add = h.dialog.accountsPage.addButton
        if (data.pointer) {
            // It leaves the keyboard on the sections.
            mouseClick(add)
        } else {
            add.forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Space)
        }
        const card = h.dialog.signInDialog
        tryVerify(() => card.opened)
        const at = testCase.Window.window.activeFocusItem
        const page = part(h, "settingsPage")
        for (const width of [500, 1000, 500]) {
            resize(h, width)
            verify(card.opened && testCase.Window.window.activeFocusItem === at, "the card has the keyboard")
            verify(page.visible, "its page is there")
            compare(h.dialog.navigation.visible, width === 1000)
        }
        keyClick(Qt.Key_Escape)
        tryVerify(() => !card.visible)
        verify(h.dialog.opened && page.visible)
        tryVerify(() => h.dialog.accountsPage && testCase.Window.window.activeFocusItem.visible)
        wait(20)
        if (!data.pointer)
            verify(add.activeFocus)
        onAPage(h)
        keyClick(Qt.Key_Escape)
        onTheList(h)
        verify(h.dialog.navigation.activeFocus)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.visible)
    }

    // With the keyboard on Close the page is as open as before.
    function test_the_page_stays_with_the_keyboard_on_close() {
        const h = makeNarrow(1000)
        openFromKeyboard(h)
        h.dialog.closeButton.forceActiveFocus(Qt.TabFocusReason)
        resize(h, 500)
        verify(part(h, "settingsPage").visible && h.dialog.closeButton.activeFocus)
        resize(h, 1000)
        verify(h.dialog.closeButton.activeFocus)
    }

    // On the sections it stays there.
    function test_the_sections_stay_with_the_keyboard_on_them() {
        const h = makeNarrow(1000)
        openFromKeyboard(h)
        resize(h, 500)
        onTheList(h)
        verify(h.dialog.navigation.activeFocus)
    }

    // The arrow of the header is in narrow windows only, and that of a page inside a section in wide ones.
    function test_the_keyboard_goes_from_one_arrow_to_the_other() {
        const h = makeNarrow(500)
        h.dialog.showSetting("Mail", "senders")
        openFromKeyboard(h)
        const row = h.dialog.page.rowOf(h.dialog.page.column, "senders")
        tryVerify(() => row.controlItem.activeFocus)
        h.dialog.backButton.forceActiveFocus(Qt.TabFocusReason)
        resize(h, 1000)
        onAPage(h)
        resize(h, 500)
        verify(part(h, "settingsPage").visible)
        h.dialog.openSubPage("senders", true)
        verify(h.dialog.backButton.activeFocus)
        resize(h, 1000)
        compare(h.dialog.subPage, "senders")
        verify(h.dialog.page.backButton.activeFocus)
        resize(h, 500)
        compare(h.dialog.subPage, "senders")
        verify(h.dialog.backButton.activeFocus)
    }

    // A menu over the text of a signature keeps the signature.
    function test_a_signature_stays_under_its_menu() {
        const h = makeNarrow(1000)
        h.settings.section = h.settings.sections.indexOf("Writing")
        openFromKeyboard(h)
        const name = part(h, "signatureNameField")
        name.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Menu)
        const menu = () => {
            let at = testCase.Window.window.activeFocusItem
            for (; at; at = at.parent) {
                if (at === h.dialog.contentItem)
                    return false
            }
            return true
        }
        tryVerify(menu)
        for (const width of [500, 1000, 500]) {
            resize(h, width)
            verify(menu(), "the menu has the keyboard")
            compare(h.dialog.writingPage.editing, width === 500)
            verify(part(h, "signatureNameField").visible)
        }
        keyClick(Qt.Key_Escape)
        tryVerify(() => name.activeFocus)
        compare(h.dialog.backText, "Writing")
        keyClick(Qt.Key_Escape)
        compare(h.dialog.backText, "Settings")
    }

    // Closed, it begins with the list whatever happened to the window.
    function test_a_window_that_gets_narrow_while_it_is_closed() {
        const h = makeNarrow(1000)
        openFromKeyboard(h)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.visible)
        resize(h, 500)
        openFromKeyboard(h)
        onTheList(h)
    }

    function test_it_opens_on_the_navigation_and_returns_the_focus_data() {
        return [
            { tag: "Esc", how: "esc" },
            { tag: "Close button", how: "close" },
            { tag: "Ctrl+,", how: "shortcut" }
        ]
    }

    function test_it_opens_on_the_navigation_and_returns_the_focus(data) {
        const h = make()
        openFromKeyboard(h)
        verify(h.dialog.navigation.activeFocus)
        verify(h.dialog.navigation.visualFocus, "opened from the keyboard, the focus shows")
        if (data.how === "esc")
            keyClick(Qt.Key_Escape)
        else if (data.how === "close")
            mouseClick(h.dialog.closeButton)
        else
            keySequence("Ctrl+,")
        tryVerify(() => !h.dialog.visible)
        tryVerify(() => h.opener.activeFocus, 1000, "the focus goes back to what opened it")
    }

    function test_opened_with_the_pointer_the_focus_does_not_show() {
        const h = make()
        mouseClick(h.opener)
        tryVerify(() => h.dialog.opened)
        verify(h.dialog.navigation.activeFocus)
        verify(!h.dialog.navigation.visualFocus)
    }

    function test_tab_cycles_inside() {
        const h = make()
        const page = openFromKeyboard(h)
        page.list.currentIndex = 0
        const order = [page.listControl, rowAt(page, 0).moreButton, page.addButton,
                       h.dialog.closeButton, h.dialog.navigation, page.listControl]
        for (const item of order) {
            keyClick(Qt.Key_Tab)
            verify(item.activeFocus, item + " has the focus")
        }
        keyClick(Qt.Key_Backtab)
        verify(h.dialog.navigation.activeFocus)
        keyClick(Qt.Key_Backtab)
        verify(h.dialog.closeButton.activeFocus, "Shift+Tab goes round too")
        verify(!h.opener.activeFocus)
    }

    function test_the_navigation_keys() {
        const h = make()
        openFromKeyboard(h)
        const title = findChild(h.dialog.contentItem, "sectionTitle")
        compare(title.text, "Accounts")
        verify(h.dialog.accountsPage)
        keyClick(Qt.Key_Down)
        compare(h.settings.section, 1)
        compare(title.text, "Appearance")
        verify(!h.dialog.accountsPage, "a section without its object has no page")
        keyClick(Qt.Key_End)
        compare(h.settings.section, 11)
        keyClick(Qt.Key_Down)
        compare(h.settings.section, 11, "the last stays the last")
        keyClick(Qt.Key_Up)
        compare(h.settings.section, 10)
        keyClick(Qt.Key_Home)
        compare(h.settings.section, 0)
        keyClick(Qt.Key_Up)
        compare(h.settings.section, 0)
        compare(h.settings.calls, ["showSection 1", "showSection 11", "showSection 10", "showSection 0"])
        verify(h.dialog.navigation.activeFocus, "the navigation keeps the focus")
    }

    function test_the_navigation_with_the_pointer() {
        const h = make()
        openFromKeyboard(h)
        const list = h.dialog.navigation.contentItem
        const item = list.itemAtIndex(5)
        compare(item.modelData, "Writing")
        mouseClick(item)
        compare(h.settings.section, 5)
        verify(h.dialog.navigation.activeFocus)
        verify(!h.dialog.navigation.visualFocus)
    }

    function test_the_navigation_looks_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_the_navigation_looks(data) {
        Session.dark = data.dark
        const h = make()
        openFromKeyboard(h)
        const list = h.dialog.navigation.contentItem
        const selected = list.itemAtIndex(0)
        const other = list.itemAtIndex(1)
        compare(selected.height, Theme.control)
        compare(selected.radius, Theme.radiusControl)
        verify(Qt.colorEqual(selected.color, Theme.selection))
        compare(other.color.a, 0)
        compare(selected.Accessible.role, Accessible.PageTab)
        verify(selected.Accessible.selected)
        verify(!other.Accessible.selected)
        compare(h.dialog.navigation.Accessible.role, Accessible.PageTabList)
        compare(list.width, Theme.settingsNavWidth - 2 * Theme.space10 - Theme.borderWidth)
        const ring = findChild(selected, "focusRing")
        verify(ring.visible, "keyboard focus shows on the selected section")
        verify(!findChild(other, "focusRing").visible)
    }

    function test_settings_reopens_at_the_section_last_shown() {
        const h = make()
        h.settings.section = 2
        openFromKeyboard(h)
        compare(findChild(h.dialog.contentItem, "sectionTitle").text, "Mail")
        compare(h.dialog.navigation.contentItem.currentIndex, 2)
    }

    // --- Accounts (§3.10) -------------------------------------------------------------------

    function test_the_rows() {
        const h = make()
        const page = openFromKeyboard(h)
        compare(page.list.count, 3)
        const first = rowAt(page, 0)
        const third = rowAt(page, 2)
        compare(findChild(first, "nameLine").text, "Alex Morgan")
        compare(findChild(first, "addressText").text, "<alex.morgan@example.com>")
        compare(findChild(first, "kindLine").text, "Work · Microsoft 365")
        verify(!findChild(first, "needsSignInLine").visible)
        verify(!first.signInButton.visible)
        verify(findChild(third, "needsSignInLine").visible)
        verify(third.signInButton.visible)
        compare(third.signInButton.size, Button.Small)
        compare(findChild(third, "kindLine").text,
                "Work · Microsoft 365 · your organisation's own app registration")
        compare(first.Accessible.role, Accessible.ListItem)
        compare(first.Accessible.name, "Alex Morgan, alex.morgan@example.com, Work, Microsoft 365")
        verify(third.Accessible.name.endsWith(", needs you to sign in again"))
        verify(findChild(first, "grip").Accessible.ignored, "the grip is decorative")
        compare(first.moreButton.text, "More for this account")
        compare(page.listControl.Accessible.role, Accessible.List)
        // The kind line and the warning line are 2 px apart (§3.10).
        verify(third.height > first.height)
    }

    // An account without a name is shown by its address alone (DESIGN §6).
    function test_a_row_without_a_name() {
        const h = make()
        h.accounts.setProperty(1, "displayName", "")
        const page = openFromKeyboard(h)
        const row = rowAt(page, 1)
        compare(findChild(row, "nameLine").text, "sam.lee@example.org")
        verify(!findChild(row, "addressText").visible, "the address is not repeated")
    }

    // The card's first action has the keys from the start, not from the end of the fade, and Tab stays
    // where it went.
    function test_a_key_while_the_sign_in_card_opens() {
        const h = make()
        const page = openFromKeyboard(h)
        page.addButton.forceActiveFocus(Qt.TabFocusReason)
        const dialog = h.dialog.signInDialog
        dialog.openFromKeyboard()
        verify(dialog.visible && !dialog.opened, "it still fades in")
        const first = dialog.card.firstAction()
        verify(first.activeFocus)
        keyClick(Qt.Key_Tab)
        verify(!first.activeFocus)
        const next = h.Window.window.activeFocusItem
        tryVerify(() => dialog.opened)
        wait(0)
        compare(h.Window.window.activeFocusItem, next)
    }

    // The sign-in dialog closes when the core says the sign-in is over; showing the account it
    // ended with is the window's (one handler, tst_Main), not the dialog's.
    function test_a_finished_sign_in_closes_the_card() {
        const h = make()
        const page = openFromKeyboard(h)
        page.addButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => h.dialog.signInDialog.opened)
        h.signIn.finished("a3")
        tryVerify(() => !h.dialog.signInDialog.visible)
        tryVerify(() => page.addButton.activeFocus, 1000, "the focus goes back to Add an account")
        compare(page.list.currentIndex, 0, "the dialog itself moves nothing")
    }

    // The window opens Settings and shows the new account in the same turn (first start's
    // sign-in): the account wins over the dialog's own first focus, once it has opened.
    function test_an_account_shown_while_opening_gets_the_focus() {
        const h = make()
        h.opener.forceActiveFocus(Qt.TabFocusReason)
        h.dialog.openFromKeyboard()
        h.dialog.showAccount("a2")
        verify(!h.dialog.opened, "still opening")
        tryVerify(() => h.dialog.opened)
        const page = h.dialog.accountsPage
        tryCompare(page.list, "currentIndex", 1)
        tryVerify(() => page.listControl.activeFocus)
        verify(page.listControl.visualFocus)
        compare(h.dialog.pendingAccount, "")
    }

    function test_back_to_the_start_closes_the_card() {
        const h = make()
        const page = openFromKeyboard(h)
        h.dialog.signInDialog.show(false, "Sign in again", true)
        tryVerify(() => h.dialog.signInDialog.opened)
        h.signIn.finished("")
        tryVerify(() => !h.dialog.signInDialog.visible)
        compare(page.list.currentIndex, 0, "nothing to show")
        verify(h.dialog.opened, "Settings stays")
    }

    function test_the_list_keys() {
        const h = make()
        const page = openFromKeyboard(h)
        keyClick(Qt.Key_Tab)
        verify(page.listControl.activeFocus)
        verify(page.listControl.visualFocus)
        compare(page.list.currentIndex, 0)
        verify(findChild(rowAt(page, 0), "focusRing").visible, "the current row shows the focus")
        keyClick(Qt.Key_Down)
        compare(page.list.currentIndex, 1)
        verify(findChild(rowAt(page, 1), "focusRing").visible)
        verify(!findChild(rowAt(page, 0), "focusRing").visible)
        keyClick(Qt.Key_End)
        compare(page.list.currentIndex, 2)
        keyClick(Qt.Key_Down)
        compare(page.list.currentIndex, 2)
        keyClick(Qt.Key_Home)
        compare(page.list.currentIndex, 0)
        keyClick(Qt.Key_Up)
        compare(page.list.currentIndex, 0)
        compare(h.accounts.calls, [], "moving the focus changes nothing")
    }

    // Delete removes the current account, as in every mail and file app; Undo is on the toast.
    function test_delete_removes_the_current_account() {
        const h = make()
        const page = openFromKeyboard(h)
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Delete, Qt.ShiftModifier)
        compare(page.list.count, 3, "Shift+Delete is not this key")
        keyClick(Qt.Key_Delete)
        compare(names(h), ["Alex Morgan", "Jordan Ellis"])
        compare(h.accounts.calls, ["askRemoval 1"])
        compare(page.list.currentIndex, 1, "the next account takes its place")
        verify(page.listControl.activeFocus)
        verify(page.listControl.visualFocus, "the keyboard's focus shows")
        keyClick(Qt.Key_Delete)
        keyClick(Qt.Key_Delete)
        compare(page.list.count, 0)
        verify(page.addButton.activeFocus, "with no account left, Add an account has the focus")
        verify(page.addButton.visualFocus)
        keyClick(Qt.Key_Delete)
        compare(h.accounts.calls.length, 3, "nothing more to remove")
    }

    // The last account removed, then brought back (Undo): the list has a current row again,
    // so the keys act on it.
    function test_a_row_that_comes_back_is_current() {
        const h = make()
        const page = openFromKeyboard(h)
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Delete)
        keyClick(Qt.Key_Delete)
        keyClick(Qt.Key_Delete)
        compare(page.list.count, 0)
        h.accounts.append({ accountId: "a1", displayName: "Alex Morgan",
                            address: "alex.morgan@example.com", initials: "AM",
                            kindLine: "Work · Microsoft 365", needsSignIn: false,
                            spokenName: "Alex Morgan, alex.morgan@example.com, Work, Microsoft 365" })
        tryCompare(page.list, "currentIndex", 0)
        page.listControl.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Delete)
        compare(page.list.count, 0, "Delete acts on the row that came back")
    }

    function test_the_menu_shows_the_delete_key() {
        const h = make()
        const page = openFromKeyboard(h)
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Return)
        const menu = findChild(page, "accountMenu")
        tryVerify(() => menu.opened)
        compare(findChild(menu, "menuRemove").shortcut, "Delete")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menu.visible)
    }

    function test_alt_arrows_move_the_account() {
        const h = make()
        const page = openFromKeyboard(h)
        const spy = createTemporaryQmlObject("import QtTest; SignalSpy { signalName: 'announcement' }",
                                             testCase)
        spy.target = h.accounts
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Down, Qt.AltModifier)
        compare(names(h), ["Sam Lee", "Alex Morgan", "Jordan Ellis"])
        compare(page.list.currentIndex, 1, "the focus stays on the moved account")
        compare(spy.count, 1)
        compare(spy.signalArguments[0][0], "Moved Alex Morgan to position 2 of 3")
        keyClick(Qt.Key_Down, Qt.AltModifier)
        compare(names(h), ["Sam Lee", "Jordan Ellis", "Alex Morgan"])
        keyClick(Qt.Key_Down, Qt.AltModifier)
        compare(names(h), ["Sam Lee", "Jordan Ellis", "Alex Morgan"], "the last stays the last")
        keyClick(Qt.Key_Up, Qt.AltModifier)
        keyClick(Qt.Key_Up, Qt.AltModifier)
        keyClick(Qt.Key_Up, Qt.AltModifier)
        compare(names(h), ["Alex Morgan", "Sam Lee", "Jordan Ellis"])
        compare(page.list.currentIndex, 0)
        compare(h.accounts.calls, ["move 0 1", "move 1 2", "move 2 1", "move 1 0"])
        compare(spy.count, 4)
        compare(spy.signalArguments[3][0], "Moved Alex Morgan to position 1 of 3")
    }

    function test_the_menu_opens_from_the_keyboard_data() {
        return [
            { tag: "Enter", key: Qt.Key_Return, modifiers: Qt.NoModifier },
            { tag: "Menu", key: Qt.Key_Menu, modifiers: Qt.NoModifier },
            { tag: "Shift+F10", key: Qt.Key_F10, modifiers: Qt.ShiftModifier }
        ]
    }

    function test_the_menu_opens_from_the_keyboard(data) {
        const h = make()
        const page = openFromKeyboard(h)
        keyClick(Qt.Key_Tab)
        keyClick(data.key, data.modifiers)
        tryVerify(() => page.menu.opened)
        compare(page.menuRow, 0)
        // Under the More button, right edges aligned.
        const more = rowAt(page, 0).moreButton
        const edge = more.mapToItem(page, more.width, more.height)
        compare(page.menu.x + page.menu.width, edge.x)
        verify(page.menu.y > edge.y)
        compare(page.menu.width, Theme.menuWidth)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !page.menu.visible)
        verify(h.dialog.visible, "the first Esc closes only the menu")
        tryVerify(() => page.listControl.activeFocus, 1000, "the focus goes back to the list")
        verify(page.listControl.visualFocus, "and shows, as the keyboard moved it")
    }

    function test_the_menu_items_data() {
        return [
            { tag: "first row", row: 0, up: false, down: true },
            { tag: "middle row", row: 1, up: true, down: true },
            { tag: "last row", row: 2, up: true, down: false }
        ]
    }

    function test_the_menu_items(data) {
        const h = make()
        const page = openFromKeyboard(h)
        page.openMenu(data.row, null, false)
        tryVerify(() => page.menu.opened)
        const signIn = findChild(page.menu.contentItem, "menuSignInAgain")
        const up = findChild(page.menu.contentItem, "menuMoveUp")
        const down = findChild(page.menu.contentItem, "menuMoveDown")
        const remove = findChild(page.menu.contentItem, "menuRemove")
        compare(signIn.text, "Sign in again")
        verify(signIn.enabled, "always offered")
        compare(up.shortcut, "Alt+Up")
        compare(down.shortcut, "Alt+Down")
        compare(up.enabled, data.up)
        compare(down.enabled, data.down)
        verify(remove.destructive)
        compare(remove.text, "Remove from my-mail")
        compare(page.menu.count, 7, "five items and two separators")
    }

    function test_move_from_the_menu() {
        const h = make()
        const page = openFromKeyboard(h)
        page.openMenu(1, null, false)
        tryVerify(() => page.menu.opened)
        mouseClick(findChild(page.menu.contentItem, "menuMoveUp"))
        compare(names(h), ["Sam Lee", "Alex Morgan", "Jordan Ellis"])
        tryVerify(() => !page.menu.visible)
        page.openMenu(0, null, false)
        tryVerify(() => page.menu.opened)
        mouseClick(findChild(page.menu.contentItem, "menuMoveDown"))
        compare(names(h), ["Alex Morgan", "Sam Lee", "Jordan Ellis"])
    }

    function test_first_letters_jump_in_the_menu() {
        const h = make()
        const page = openFromKeyboard(h)
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Return)
        tryVerify(() => page.menu.opened)
        verify(findChild(page.menu.contentItem, "menuSignInAgain").activeFocus,
               "opened from the keyboard, the first item has the focus")
        verify(findChild(page.menu.contentItem, "menuSignInAgain").visualFocus)
        keyClick("r")
        verify(findChild(page.menu.contentItem, "menuRemove").activeFocus)
        keyClick("m")
        // "Move up" is disabled on the first row, so M finds "Move down".
        verify(findChild(page.menu.contentItem, "menuMoveDown").activeFocus)
        keyClick("s")
        verify(findChild(page.menu.contentItem, "menuSignInAgain").activeFocus)
        keyClick(Qt.Key_Return)
        tryVerify(() => h.dialog.signInDialog.opened)
        compare(h.signIn.calls, ["signInAgain a1"])
        compare(h.accounts.calls, [])
        compare(h.dialog.signInDialog.title, "Sign in again")
    }

    // The menu is still fading when the sign-in opens over it: it does not take the keyboard back to the list,
    // which is behind the sign-in then.
    function test_the_menu_leaves_the_keyboard_to_the_sign_in() {
        const h = make()
        const page = openFromKeyboard(h)
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Return)
        tryVerify(() => page.menu.opened)
        const list = page.listControl
        let taken = 0
        const count = () => taken += list.activeFocus && h.dialog.signInDialog.opened ? 1 : 0
        list.activeFocusChanged.connect(count)
        keyClick(Qt.Key_Return)
        tryVerify(() => h.dialog.signInDialog.opened)
        tryVerify(() => !page.menu.visible)
        wait(100)
        list.activeFocusChanged.disconnect(count)
        compare(taken, 0, "the list behind had the keyboard")
        verify(h.dialog.signInDialog.card.activeFocus)
    }

    function test_remove_and_undo_with_the_toast() {
        const h = make()
        const page = openFromKeyboard(h)
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryVerify(() => page.menu.opened)
        mouseClick(findChild(page.menu.contentItem, "menuRemove"))
        compare(names(h), ["Alex Morgan", "Jordan Ellis"])
        compare(h.accounts.calls, ["askRemoval 1"])
        tryVerify(() => h.host.toast.opened)
        compare(h.host.toast.message, "Removed sam.lee@example.org from my-mail. Its mail stays on the server.")
        compare(h.host.toast.actionText, "Undo")
        tryVerify(() => page.listControl.activeFocus, 1000, "the focus stays in the list")
        compare(page.list.currentIndex, 1)
        verify(h.dialog.visible)

        mouseClick(h.host.toast.actionButton)
        compare(names(h), ["Alex Morgan", "Sam Lee", "Jordan Ellis"], "back where it was")
        compare(h.toasts.calls, ["act"])
        tryVerify(() => !h.host.toast.visible)
    }

    // --- Asking before a removal that would lose something (§3.10) --------------------------

    readonly property string lost: "2 unsent messages and 1 change that hasn't reached the server would be lost. Everything else stays on the server."

    // Delete on the second account opens the question, with Cancel focused.
    function ask(h) {
        const page = openFromKeyboard(h)
        h.accounts.lost = lost
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Delete)
        tryVerify(() => page.removalQuestion.opened)
        return page
    }

    function test_a_removal_that_loses_something_asks_first() {
        const h = make()
        const page = ask(h)
        const question = page.removalQuestion
        compare(question.title, "Remove sam.lee@example.org?")
        compare(findChild(question.contentItem, "confirmMessage").text, lost)
        const cancel = findChild(question.contentItem, "confirmCancel")
        const act = findChild(question.contentItem, "confirmAct")
        compare(act.text, "Remove anyway")
        verify(act.destructive)
        tryVerify(() => cancel.visualFocus, 1000, "Cancel has the focus, and shows it")
        compare(h.accounts.count, 3)
        verify(!h.host.toast.visible)
        keyClick(Qt.Key_Tab)
        verify(act.activeFocus)
        keyClick(Qt.Key_Return)
        tryVerify(() => h.accounts.count === 2)
        compare(names(h), ["Alex Morgan", "Jordan Ellis"])
        compare(h.accounts.calls, ["askRemoval 1", "answerRemoval true"])
        tryVerify(() => !question.visible)
        tryVerify(() => page.listControl.visualFocus)
        compare(page.list.currentIndex, 1)
        tryVerify(() => h.host.toast.opened)
        keySequence("Ctrl+Z")
        compare(names(h), ["Alex Morgan", "Sam Lee", "Jordan Ellis"])
    }

    function test_the_account_stays_data() {
        return [
            { tag: "Esc", how: "esc" },
            { tag: "Enter on Cancel", how: "enter" },
            { tag: "a click on Cancel", how: "click" }
        ]
    }

    function test_the_account_stays(data) {
        const h = make()
        const page = ask(h)
        const cancel = findChild(page.removalQuestion.contentItem, "confirmCancel")
        tryVerify(() => cancel.activeFocus)
        if (data.how === "esc")
            keyClick(Qt.Key_Escape)
        else if (data.how === "enter")
            keyClick(Qt.Key_Return)
        else
            mouseClick(cancel)
        tryVerify(() => !page.removalQuestion.visible)
        compare(h.accounts.count, 3)
        compare(h.accounts.calls, ["askRemoval 1", "answerRemoval false"])
        verify(h.dialog.visible, "Settings stays open")
        tryVerify(() => page.listControl.activeFocus)
        compare(page.list.currentIndex, 1)
        // It can be asked again.
        keyClick(Qt.Key_Delete)
        tryVerify(() => page.removalQuestion.opened)
    }

    function test_the_question_from_the_menu_with_the_pointer() {
        const h = make()
        const page = openFromKeyboard(h)
        h.accounts.lost = lost
        page.list.currentIndex = 1
        waitForRendering(rowAt(page, 1))
        mouseClick(rowAt(page, 1), 60, 20, Qt.RightButton)
        tryVerify(() => page.menu.opened)
        mouseClick(findChild(page.menu.contentItem, "menuRemove"))
        const question = page.removalQuestion
        tryVerify(() => question.opened && !page.menu.visible)
        const cancel = findChild(question.contentItem, "confirmCancel")
        verify(cancel.activeFocus, "the closing menu does not take the focus")
        verify(!cancel.visualFocus)
        mouseClick(findChild(question.contentItem, "confirmAct"))
        compare(names(h), ["Alex Morgan", "Jordan Ellis"])
        tryVerify(() => page.listControl.activeFocus)
        verify(!page.listControl.visualFocus)
    }

    function test_the_last_account_after_the_question_data() {
        return [
            { tag: "removed", undo: false },
            { tag: "undone at once", undo: true }
        ]
    }

    function test_the_last_account_after_the_question(data) {
        const h = make()
        h.accounts.remove(1, 2)
        const page = openFromKeyboard(h)
        h.accounts.lost = lost
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Delete)
        tryVerify(() => page.removalQuestion.opened)
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Space)
        compare(h.accounts.count, 0)
        if (data.undo) {
            verify(page.removalQuestion.visible, "still going")
            h.accounts.undoRemove()
        }
        tryVerify(() => !page.removalQuestion.visible)
        const next = data.undo ? page.listControl : page.addButton
        tryVerify(() => next.visualFocus)
    }

    function test_a_slow_answer() {
        const h = make()
        const page = openFromKeyboard(h)
        h.accounts.slow = true
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Delete)
        keyClick(Qt.Key_Delete)
        compare(h.accounts.count, 3, "nothing goes before the answer")
        h.accounts.reply()
        compare(names(h), ["Sam Lee", "Jordan Ellis"], "one account, however often Delete was pressed")
        h.accounts.reply()
        compare(h.accounts.count, 2)
    }

    function test_leaving_withdraws_the_removal_data() {
        return [
            { tag: "another section", how: "section" },
            { tag: "Settings closed", how: "close" },
            { tag: "a sign-in", how: "add" }
        ]
    }

    function test_leaving_withdraws_the_removal(data) {
        const h = make()
        const page = openFromKeyboard(h)
        h.accounts.slow = true
        h.accounts.lost = lost
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Delete)
        if (data.how === "section")
            h.settings.showSection(1)
        else if (data.how === "close")
            h.dialog.close()
        else
            page.addAccount()
        tryCompare(h.accounts, "calls", ["askRemoval 0", "answerRemoval false"])
        h.accounts.reply()
        compare(h.accounts.count, 3)
        const question = findChild(h.dialog, "removalQuestion")
        verify(!question || !question.visible)
    }

    function test_the_account_goes_while_it_is_asked_about() {
        const h = make()
        const page = ask(h)
        h.accounts.vanish()
        tryVerify(() => !page.removalQuestion.visible)
        compare(names(h), ["Alex Morgan", "Jordan Ellis"], "and no other goes with it")
        compare(h.accounts.calls, ["askRemoval 1"])
        tryVerify(() => page.listControl.activeFocus)
    }

    function test_ctrl_z_undoes_a_removal_inside_settings() {
        const h = make()
        const page = openFromKeyboard(h)
        page.removeAccount(0)
        tryVerify(() => h.host.toast.opened)
        keySequence("Ctrl+Z")
        compare(names(h), ["Alex Morgan", "Sam Lee", "Jordan Ellis"])
        compare(h.toasts.calls, ["act"])
        tryVerify(() => !h.host.toast.visible)
        verify(h.dialog.visible, "Settings stays open")
    }

    function test_removing_the_last_account_moves_the_focus_to_add() {
        const h = make()
        const page = openFromKeyboard(h)
        page.removeAccount(2)
        page.removeAccount(1)
        page.removeAccount(0)
        compare(h.accounts.count, 0)
        verify(page.addButton.activeFocus)
    }

    function test_sign_in_again_from_the_row() {
        const h = make()
        const page = openFromKeyboard(h)
        page.list.currentIndex = 2
        keyClick(Qt.Key_Tab)
        verify(page.listControl.activeFocus)
        keyClick(Qt.Key_Tab)
        verify(rowAt(page, 2).signInButton.activeFocus, "the current row's Sign in again")
        keyClick(Qt.Key_Tab)
        verify(rowAt(page, 2).moreButton.activeFocus)
        keyClick(Qt.Key_Tab)
        verify(page.addButton.activeFocus)
        keyClick(Qt.Key_Backtab)
        keyClick(Qt.Key_Backtab)
        keyClick(Qt.Key_Space)
        tryVerify(() => h.dialog.signInDialog.opened)
        compare(h.signIn.calls, ["signInAgain a3"])
        // Closing it cancels the sign-in and gives the focus back to the button.
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.signInDialog.visible)
        compare(h.signIn.calls, ["signInAgain a3", "cancel"])
        verify(h.dialog.visible)
        tryVerify(() => rowAt(page, 2).signInButton.activeFocus)
    }

    function test_add_an_account_opens_the_card_over_settings() {
        const h = make()
        const page = openFromKeyboard(h)
        // The account before was the first start's, where no dialog was closed after it.
        h.signIn.state = "signed-in"
        mouseClick(page.addButton)
        tryVerify(() => h.dialog.signInDialog.opened)
        // The address comes first, without the welcome of the first start.
        compare(h.adding.calls, ["open"])
        compare(h.signIn.calls, ["cancel"])
        compare(h.signIn.state, "first-start")
        verify(!findChild(h.dialog.signInDialog.contentItem, "welcome").visible)
        compare(h.accounts.calls, [])
        compare(h.dialog.signInDialog.title, "Add an account")
        verify(!h.dialog.signInDialog.card.framed)
        compare(h.dialog.signInDialog.width, Theme.signInCardWidth)
        const field = findChild(h.dialog.signInDialog.card, "addressField")
        tryVerify(() => field.input.activeFocus, 1000, "the address has the focus")
        // An address at Microsoft: its sign-in, and Esc back to the address.
        h.signIn.state = "waiting"
        tryVerify(() => findChild(h.dialog.signInDialog.card, "secondaryAction").activeFocus,
                  1000, "Cancel has the focus")
        keyClick(Qt.Key_Escape)
        h.signIn.finished("")
        verify(h.dialog.signInDialog.visible, "the address is there again")
        tryVerify(() => field.input.activeFocus)
        // A card of another provider: Esc is Back there, and closes the first card.
        h.adding.put("looking")
        tryVerify(() => findChild(h.dialog.signInDialog.card, "button-cancel").activeFocus)
        keyClick(Qt.Key_Escape)
        tryVerify(() => field.input.activeFocus)
        verify(h.dialog.signInDialog.visible)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.signInDialog.visible)
        verify(h.dialog.visible, "Settings is still open")
        // Its Cancel closes at once.
        mouseClick(page.addButton)
        tryVerify(() => h.dialog.signInDialog.opened)
        h.adding.finished("")
        tryVerify(() => !h.dialog.signInDialog.visible)
    }

    // The menu's "Account settings…" leads to the account's own page, and back to the list.
    function test_an_accounts_own_page() {
        const h = make()
        const page = openFromKeyboard(h)
        page.openMenu(1, null, true)
        tryVerify(() => page.menu.opened)
        const line = findChild(page.menu.contentItem, "menuSettings")
        compare(line.text, "Account settings…")
        line.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(h.dialog, "subPage", "account")
        compare(h.accountPage.calls, ["open a2"])
        tryVerify(() => h.dialog.page.backButton.activeFocus)
        // The card for what is changed opens over it, under the row's name.
        const change = findChild(h.dialog.page, "change-servers")
        change.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => h.accountPage.calls.length === 2)
        h.adding.put("by hand")
        h.dialog.showCard()
        tryVerify(() => h.dialog.signInDialog.opened)
        compare(h.dialog.signInDialog.title, "Servers and password")
        h.adding.finished("a2")
        tryVerify(() => !h.dialog.signInDialog.visible)
        h.dialog.page.backButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(h.dialog, "subPage", "")
        tryVerify(() => h.dialog.accountsPage && h.dialog.accountsPage.listControl.activeFocus)
        compare(h.accountPage.shown, false)
        // Removed meanwhile: the list is shown again.
        h.dialog.openAccount("a2", true)
        compare(h.dialog.subPage, "account")
        h.accountPage.shown = false
        compare(h.dialog.subPage, "")
    }

    // While its server is asked, a row has no button. The keyboard comes back to it, unless the user went on meanwhile.
    function test_the_keyboard_comes_back_to_the_row_of_a_server_data() {
        return [{ tag: "the row stays", gone: false, moves: false }, { tag: "it has no button for a while", gone: true, moves: false },
                { tag: "the user goes on", gone: true, moves: true }]
    }
    function test_the_keyboard_comes_back_to_the_row_of_a_server(data) {
        const h = make()
        openFromKeyboard(h)
        h.dialog.openAccount("a2", true)
        const button = () => findChild(h.dialog.page, "change-calendar")
        const calendar = text => [h.accountPage.row("servers", "Servers and password", "imap.example.org"),
                                  h.accountPage.row("calendar", "Calendar", "dav.example.org", { button: text })]
        h.accountPage.rows = calendar("Change…")
        tryVerify(() => button() !== null)
        button().forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        h.dialog.beside.show("password")
        tryVerify(() => h.dialog.besideDialog.opened)
        if (data.gone)
            h.accountPage.rows = calendar("")
        h.dialog.beside.shown = false
        tryVerify(() => !h.dialog.besideDialog.visible)
        if (data.gone) {
            compare(button(), null)
            verify(insideOf(testCase.Window.window.activeFocusItem, h.dialog), "the keyboard stays in the dialog that is open")
            if (data.moves)
                keyClick(Qt.Key_Tab)
            h.accountPage.rows = calendar("Change…")
        }
        if (data.moves) {
            wait(50)
            verify(!button().activeFocus)
        } else {
            tryVerify(() => button().activeFocus)
            // Qt puts the keyboard there first, the ring comes after it.
            tryVerify(() => button().visualFocus)
        }
    }

    // `Esc` twice, the second time while the card still fades: Settings closes too, and nothing in it takes the keyboard back, though the
    // row has another button by now.
    function test_settings_closed_right_after_a_card_leaves_the_keyboard_alone() {
        const h = make()
        openFromKeyboard(h)
        h.dialog.openAccount("a2", true)
        const calendar = text => [h.accountPage.row("calendar", "Calendar", "dav.example.org", { button: text })]
        h.accountPage.rows = calendar("Change…")
        findChild(h.dialog.page, "change-calendar").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        h.dialog.beside.show("password")
        tryVerify(() => h.dialog.besideDialog.opened)
        h.accountPage.rows = calendar("")
        h.dialog.beside.shown = false
        tryVerify(() => h.dialog.besideDialog.keeper.leaving)
        h.accountPage.rows = calendar("Change…")
        const taken = []
        const window = testCase.Window.window
        const note = () => {
            if (window.activeFocusItem?.objectName === "change-calendar")
                taken.push("the row")
        }
        h.dialog.close()
        verify(h.dialog.keeper.leaving && h.dialog.besideDialog.visible)
        verify(h.opener.activeFocus)
        window.activeFocusItemChanged.connect(note)
        tryVerify(() => !h.dialog.besideDialog.visible)
        tryVerify(() => !h.dialog.visible)
        // The page is gone with it, and the button.
        window.activeFocusItemChanged.disconnect(note)
        compare(taken, [])
        verify(!insideOf(window.activeFocusItem, h.dialog))
        // Opened again, it has the keyboard.
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened && insideOf(window.activeFocusItem, h.dialog))
    }

    // An account with a password asks for one, not for a sign-in.
    function test_the_word_of_an_account_with_a_password() {
        const h = make()
        h.adding.withPassword = ["a3"]
        const page = openFromKeyboard(h)
        compare(rowAt(page, 2).signInButton.text, "Enter password")
        compare(rowAt(page, 0).signInWord, "Sign in again")
        page.openMenu(2, null, true)
        tryVerify(() => page.menu.opened)
        compare(findChild(page.menu.contentItem, "menuSignInAgain").text, "Enter password")
    }

    // The card remembers where its focus was ("Go to it" in state 5); opened again on a state
    // where that button is hidden, the focus never lands on it, not even while it fades in.
    function test_a_reopened_sign_in_never_focuses_a_hidden_button() {
        const h = make()
        const page = openFromKeyboard(h)
        h.signIn.state = "already-here"
        page.addAccount()
        tryVerify(() => h.dialog.signInDialog.opened)
        h.signIn.state = "already-here"
        tryVerify(() => findChild(h.dialog.signInDialog.card, "primaryAction").activeFocus,
                  1000, "Go to it has the focus")
        // Back to the address, and out.
        keyClick(Qt.Key_Escape)
        tryVerify(() => findChild(h.dialog.signInDialog.card, "addressField").input.activeFocus)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.signInDialog.visible)
        const hidden = []
        const record = () => {
            const item = h.host.Window.window.activeFocusItem
            if (item && !item.visible)
                hidden.push(item.objectName)
        }
        h.host.Window.window.activeFocusItemChanged.connect(record)
        page.addAccount()
        record()
        tryVerify(() => h.dialog.signInDialog.opened)
        record()
        h.host.Window.window.activeFocusItemChanged.disconnect(record)
        compare(hidden, [])
        verify(findChild(h.dialog.signInDialog.card, "addressField").input.activeFocus,
               "the address has the focus")
    }

    function test_a_click_on_a_row_selects_it() {
        const h = make()
        const page = openFromKeyboard(h)
        mouseClick(rowAt(page, 1), 200, 10)
        compare(page.list.currentIndex, 1)
        verify(page.listControl.activeFocus)
        verify(!page.listControl.visualFocus, "no ring after a click")
        verify(!findChild(rowAt(page, 1), "focusRing").visible)
    }

    function test_right_click_opens_the_menu_at_the_pointer() {
        const h = make()
        const page = openFromKeyboard(h)
        const row = rowAt(page, 1)
        mouseClick(row, 300, 20, Qt.RightButton)
        tryVerify(() => page.menu.opened)
        compare(page.menuRow, 1)
        const at = row.mapToItem(page, 300, 20)
        compare(page.menu.x, at.x)
        compare(page.menu.y, at.y)
        mouseClick(row.moreButton)
        tryVerify(() => !page.menu.visible || page.menuRow === 1)
    }

    function test_the_more_button_opens_the_menu_from_the_keyboard() {
        const h = make()
        const page = openFromKeyboard(h)
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Tab)
        verify(rowAt(page, 0).moreButton.activeFocus)
        keyClick(Qt.Key_Space)
        tryVerify(() => page.menu.opened)
        verify(findChild(page.menu.contentItem, "menuSignInAgain").activeFocus)
        keyClick(Qt.Key_Down)
        verify(findChild(page.menu.contentItem, "menuSettings").activeFocus)
        keyClick(Qt.Key_Down)
        verify(findChild(page.menu.contentItem, "menuMoveDown").activeFocus,
               "Down skips the disabled Move up")
        keyClick(Qt.Key_Return)
        compare(names(h), ["Sam Lee", "Alex Morgan", "Jordan Ellis"])
    }

    function test_the_more_button_opens_the_menu() {
        const h = make()
        const page = openFromKeyboard(h)
        mouseClick(rowAt(page, 2).moreButton)
        tryVerify(() => page.menu.opened)
        compare(page.menuRow, 2)
        verify(!findChild(page.menu.contentItem, "menuMoveDown").enabled)
    }

    function test_drag_a_row() {
        const h = make()
        const page = openFromKeyboard(h)
        const first = rowAt(page, 0)
        const line = findChild(page, "dropLine")
        const step = first.height
        mousePress(first, 300, 20)
        for (let y = 20; y <= 20 + 2 * step + 4; y += 8)
            mouseMove(first, 300, y)
        tryVerify(() => page.dragFrom === 0)
        compare(page.dropIndex, 2)
        verify(line.visible, "the drop line shows")
        compare(line.height, Theme.focusRingWidth)
        verify(Qt.colorEqual(line.color, Theme.accent))
        const target = rowAt(page, 2)
        compare(line.y, target.y + target.height - line.height / 2, "under the last row")
        mouseRelease(first, 300, 20 + 2 * step + 4)
        compare(names(h), ["Sam Lee", "Jordan Ellis", "Alex Morgan"])
        verify(!line.visible)
        compare(page.dragFrom, -1)
    }

    function test_dropping_a_row_where_it_was_changes_nothing() {
        const h = make()
        const page = openFromKeyboard(h)
        const second = rowAt(page, 1)
        mousePress(second, 300, 20)
        for (let y = 20; y <= 60; y += 8)
            mouseMove(second, 300, y)
        for (let y = 60; y >= 20; y -= 8)
            mouseMove(second, 300, y)
        mouseRelease(second, 300, 20)
        compare(h.accounts.calls, [])
        compare(names(h), ["Alex Morgan", "Sam Lee", "Jordan Ellis"])
    }

    Component {
        id: preferencesObject

        Core.Preferences {}
    }

    function insideOf(item, dialog) {
        for (let at = item; at; at = at.parent) {
            if (at === dialog.contentItem.parent)
                return true
        }
        return false
    }

    // The first drop-down of a page.
    function dropDownIn(item) {
        for (const child of item.children) {
            if (child.visible && child.choices !== undefined && child.enabled)
                return child
            const found = dropDownIn(child)
            if (found)
                return found
        }
        return null
    }

    // The keyboard stays in Settings when something opened from it closes, also after the fade.
    function test_the_keyboard_stays_in_settings_data() {
        const rows = []
        for (const from of ["keyboard", "pointer"]) {
            for (const what of ["drop-down", "sign-in"]) {
                for (const end of what === "drop-down" ? ["escape", "choice", "outside", "again"]
                                                       : ["escape", "close", "finished"])
                    for (const reduced of from === "keyboard" ? [false, true] : [false])
                        rows.push({ tag: what + ", " + from + ", " + end + (reduced ? ", reduced motion" : ""),
                                    from: from, what: what, end: end, reduced: reduced })
            }
        }
        return rows
    }

    function test_the_keyboard_stays_in_settings(data) {
        Session.reduceMotion = data.reduced
        const h = make()
        const dialog = h.dialog
        dialog.preferences = createTemporaryObject(preferencesObject, testCase)
        h.settings.sections = ["Accounts", "Mail"]
        h.settings.section = data.what === "sign-in" ? 0 : 1
        if (data.from === "keyboard")
            dialog.openFromKeyboard()
        else
            dialog.openFromPointer()
        tryCompare(dialog, "opened", true)
        wait(0)
        const button = data.what === "sign-in" ? dialog.accountsPage.addButton
                                               : dropDownIn(dialog.contentItem)
        verify(button)
        const rounds = data.end === "again" ? 3 : 1
        for (let round = 0; round < rounds; ++round) {
            if (data.from === "keyboard") {
                button.forceActiveFocus(Qt.TabFocusReason)
                keyClick(Qt.Key_Space)
            } else {
                mouseClick(button)
            }
            const popup = data.what === "sign-in" ? dialog.signInDialog : menuOf(button)
            tryCompare(popup, "opened", true)
            const window = testCase.Window.window
            const outside = []
            const record = () => {
                const item = window.activeFocusItem
                if (!insideOf(item, dialog) && !insideOf(item, popup))
                    outside.push(String(item))
            }
            window.activeFocusItemChanged.connect(record)
            if (data.end === "choice") {
                keyClick(Qt.Key_Down)
                keyClick(Qt.Key_Return)
            } else if (data.end === "outside") {
                mouseClick(dialog.contentItem, dialog.contentItem.width - 4, dialog.contentItem.height - 4)
            } else if (data.end === "close") {
                popup.close()
            } else if (data.end === "finished") {
                h.signIn.finished("a3")
                dialog.signInDialog.close()
            } else {
                keyClick(Qt.Key_Escape)
            }
            tryCompare(popup, "visible", false)
            wait(50)
            window.activeFocusItemChanged.disconnect(record)
            compare(outside, [], "the keyboard was outside for a moment")
            verify(insideOf(testCase.Window.window.activeFocusItem, dialog),
                   "the keyboard is on " + testCase.Window.window.activeFocusItem)
        }
        verify(dialog.opened)
        keyClick(Qt.Key_Escape)
        tryCompare(dialog, "visible", false)
    }

    function menuOf(button) {
        for (const one of button.data) {
            if (one.objectName === "dropDownMenu")
                return one
        }
        return null
    }

    // Its calendar server leaves open who sends the invitations (DESIGN §3.35).
    function test_who_sends_the_invitations_is_chosen_by_keyboard() {
        const h = make()
        openFromKeyboard(h)
        h.dialog.openAccount("a2", true)
        compare(h.dialog.subPage, "account")
        verify(!findChild(h.dialog.page, "choose-invitations"))
        h.accountPage.undecided()
        const button = () => findChild(h.dialog.page, "choose-invitations")
        tryVerify(() => button() !== null && button().visible)
        compare(button().text, "Ask each time")
        compare(button().Accessible.name, "Invitations: Ask each time")
        h.accountPage.calls = []
        button().forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        const menu = findChild(button(), "rowChoices")
        tryCompare(menu, "opened", true)
        tryVerify(() => findChild(menu.contentItem, "menu-0").activeFocus)
        verify(findChild(menu.contentItem, "menu-0").marked)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(button(), "open", false)
        compare(h.accountPage.calls, ["choose invitations 1"])
        // The page says what the core has by now, and the keyboard is where it was.
        tryCompare(button(), "text", "By mail from my-mail")
        tryVerify(() => button().activeFocus)
    }

    // --- Labels in the folder list (DESIGN §3.35) -------------------------------------------------------

    function openLabels(): var {
        const h = make()
        openFromKeyboard(h)
        h.dialog.openAccount("a2", true)
        compare(h.dialog.subPage, "account")
        h.accountPage.gmail()
        const button = () => findChild(h.dialog.page, "change-labels")
        tryVerify(() => button() !== null && button().visible)
        compare(button().Accessible.name, "Choose… Labels in the folder list")
        button().forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        const panel = findChild(h.dialog.page, "labelsPanel")
        tryCompare(panel, "opened", true)
        return { h: h, panel: panel, button: button() }
    }

    function test_labels_are_ticked_by_keyboard() {
        const { h, panel, button } = openLabels()
        const field = findChild(panel.contentItem, "labelsField")
        verify(field.activeFocus)
        compare(field.Accessible.name, "Labels in the folder list")
        compare(field.placeholderText, "Find a label")
        const row = at => findChild(panel.contentItem, "label-" + at)
        compare(row(0).Accessible.role, Accessible.CheckBox)
        compare(row(0).Accessible.checked, true)
        compare(row(3).Accessible.checked, false)
        verify(row(3).indent > row(2).indent, "one inside another")
        h.accountPage.calls = []
        keyClick(Qt.Key_Space)
        compare(row(0).Accessible.checked, false)
        compare(findChild(row(0), "labelBox").value, CheckMark.Off)
        for (let step = 0; step < 3; ++step)
            keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        compare(h.accountPage.calls, ["toggleLabel 0", "toggleLabel 3"])
        compare(row(3).Accessible.checked, true)
        verify(row(3).marked, "the mark stays for the next one")
        verify(panel.opened)
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        verify(h.dialog.opened, "only the panel closes")
        tryVerify(() => button.activeFocus)
        h.dialog.close()
        tryCompare(h.dialog, "visible", false)
    }

    function test_all_labels_are_shown_or_hidden_at_once() {
        const { h, panel } = openLabels()
        const field = findChild(panel.contentItem, "labelsField")
        const show = findChild(panel.contentItem, "labelsShowAll")
        const hide = findChild(panel.contentItem, "labelsHideAll")
        const shown = () => h.accountPage.allLabels.map(one => one[3])
        compare([show.text, hide.text], ["Show all", "Hide all"])
        verify(show.visible && hide.visible)
        h.accountPage.calls = []
        keyClick(Qt.Key_Tab)
        verify(show.activeFocus)
        keyClick(Qt.Key_Space)
        tryVerify(() => shown().every(one => one))
        compare(h.accountPage.calls, ["showLabels true"])
        verify(!show.enabled, "nothing is left to show")
        verify(field.activeFocus, "the keys are not lost with the button")
        keyClick(Qt.Key_Tab)
        verify(hide.activeFocus)
        keyClick(Qt.Key_Return)
        tryVerify(() => shown().every(one => !one))
        verify(!hide.enabled && show.enabled)
        verify(field.activeFocus && panel.opened)
        // With something typed: those that are listed, and only those.
        for (const letter of "nor")
            keyClick(letter)
        compare(h.accountPage.labels.length, 1)
        mouseClick(show)
        tryVerify(() => shown()[3])
        compare(shown(), [false, false, false, true])
        verify(!show.enabled && hide.enabled)
        keyClick(Qt.Key_X)
        verify(!show.enabled && !hide.enabled, "none is listed")
        panel.close()
        tryCompare(panel, "visible", false)
        h.dialog.close()
        tryCompare(h.dialog, "visible", false)
    }

    function test_labels_are_found_and_ticked_with_the_pointer() {
        const { h, panel } = openLabels()
        for (const letter of "nor")
            keyClick(letter)
        compare(h.accountPage.labels.length, 1)
        const row = findChild(panel.contentItem, "label-0")
        compare(row.text, "Travel/Norway")
        mouseClick(row)
        compare(h.accountPage.labels[0].shown, true)
        keyClick(Qt.Key_X)
        const none = findChild(panel.contentItem, "labelsNone")
        compare(none.text, "No label matches “norx”.")
        verify(none.visible)
        panel.close()
        tryCompare(panel, "visible", false)
        compare(h.accountPage.labels.length, 4, "the next time all of them are there")
        h.dialog.close()
        tryCompare(h.dialog, "visible", false)
    }
}
