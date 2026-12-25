import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Settings → Rules (DESIGN §3.42) in the dialog, driven through the stand-in core objects.
TestCase {
    id: testCase

    name: "SettingsRules"
    width: 1000
    height: 700
    visible: true
    when: windowShown

    Component {
        id: harness

        Item {
            property alias dialog: dialog
            property alias rules: rules

            width: testCase.width
            height: testCase.height

            Core.Settings {
                id: settings

                section: sections.indexOf("Rules")
            }
            Core.Accounts { id: accounts }
            Core.SignIn { id: signIn }
            Core.Rules { id: rules }

            SettingsDialog {
                id: dialog

                settings: settings
                accounts: accounts
                signIn: signIn
                rules: rules
            }
        }
    }

    function make(place: var): var {
        const h = createTemporaryObject(harness, testCase)
        verify(h)
        if (place !== null)
            h.rules.fill(place)
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        compare(h.rules.calls, ["open"], "the page is read when it opens")
        h.rules.calls = []
        return h
    }

    function cleanup() {
        Session.system = "linux"
        const window = testCase.Window.window
        window.width = testCase.width
        window.height = testCase.height
        tryCompare(window.contentItem, "width", testCase.width)
        Session.reset()
    }

    function find(h: var, name: string): var {
        const item = findChild(h.dialog.contentItem, name)
        verify(item, name)
        return item
    }

    function tabTo(item: var) {
        for (let step = 0; step < 40 && !item.activeFocus; ++step)
            keyClick(Qt.Key_Tab)
        verify(item.activeFocus, item + " is reached with Tab")
    }

    function row(h: var, at: int): var {
        const view = find(h, "ruleRows")
        tryVerify(() => view.itemAtIndex(at) !== null)
        return view.itemAtIndex(at)
    }

    function test_a_rule_reads_as_a_sentence() {
        const h = make("microsoft")
        const first = row(h, 0)
        compare(first.height, Theme.ruleRow + Theme.borderWidth)
        compare(findChild(first, "ruleTitle").text, "Travel")
        compare(findChild(first, "ruleLine").text, "From Green Line Travel · move to Travel")
        compare(first.Accessible.name, h.rules.get(0).spokenText)
        verify(findChild(first, "ruleGrip").visible)
        verify(!findChild(first, "ruleProblem").visible)
        verify(findChild(row(h, 1), "ruleProblem").visible)
        verify(find(h, "rulesHidden").visible)
        verify(find(h, "rulesFoot").text.endsWith("at Microsoft."))
        verify(!find(h, "rulesOffNote").visible)
    }

    // A long sentence goes on under itself, and its row grows.
    function test_a_long_rule_is_read_whole() {
        const h = make("microsoft")
        const first = row(h, 0)
        first.line = "From Green Line Travel, Rowing club or Harbour Museum · except subject has “newsletter” · "
            + "move to Travel, mark as read, mark as important"
        const line = findChild(first, "ruleLine")
        verify(line.lineCount > 1 && !line.truncated)
        tryVerify(() => first.height > Theme.ruleRow + Theme.borderWidth)
    }

    function test_a_rule_made_elsewhere_is_locked() {
        const h = make("microsoft")
        const locked = row(h, 3)
        verify(findChild(locked, "ruleLock").visible)
        verify(!findChild(locked, "ruleSwitch").visible)
        compare(findChild(locked, "ruleOnText").text, "On")
        const view = find(h, "ruleList")
        tabTo(view)
        for (let step = 0; step < 3; ++step)
            keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Space)
        keyClick(Qt.Key_Up, Qt.AltModifier)
        compare(h.rules.calls, [])
        keyClick(Qt.Key_Menu)
        const menu = h.dialog.page.menu
        tryVerify(() => menu.opened)
        const enabled = []
        for (let at = 0; at < menu.count; ++at)
            enabled.push(menu.itemAt(at)?.enabled && menu.itemAt(at).text !== undefined)
        verify(!enabled[0] && !enabled[1] && !enabled[2] && !enabled[3], enabled.join(" "))
        keyClick(Qt.Key_Escape)
    }

    function test_google_has_no_order() {
        const h = make("google")
        verify(!findChild(row(h, 0), "ruleGrip").visible)
        verify(!find(h, "rulesHidden").visible)
        verify(find(h, "rulesOffNote").visible)
        tabTo(find(h, "ruleList"))
        keyClick(Qt.Key_Down, Qt.AltModifier)
        compare(h.rules.calls, [])
    }

    function test_the_keys_of_the_list() {
        const h = make("microsoft")
        const list = find(h, "ruleList")
        const view = find(h, "ruleRows")
        tabTo(list)
        keyClick(Qt.Key_Down, Qt.AltModifier)
        compare(h.rules.calls, ["moveRule 0 1"])
        compare(view.currentIndex, 1, "the keyboard goes with the rule")
        keyClick(Qt.Key_Home)
        compare(view.currentIndex, 0)
        keyClick(Qt.Key_End)
        compare(view.currentIndex, 4)
        keyClick(Qt.Key_Up, Qt.AltModifier)
        keyClick(Qt.Key_Space)
        keyClick(Qt.Key_Delete)
        compare(h.rules.calls, ["moveRule 0 1", "moveRule 4 3", "setOn 3 false", "remove 3"])
        keyClick(Qt.Key_Return)
        compare(h.rules.calls[4], "edit 3")
        verify(!h.dialog.page.menu.visible)
    }

    function test_a_mac_s_keys_on_a_rule() {
        Session.system = "macos"
        const h = make("microsoft")
        tabTo(find(h, "ruleList"))
        keyClick(Qt.Key_Down, Qt.AltModifier)
        keyClick(Qt.Key_Backspace)
        compare(h.rules.calls, ["moveRule 0 1", "remove 1"])
        keyClick(Qt.Key_Return, Qt.MetaModifier)
        tryVerify(() => h.dialog.page.menu.opened)
        keyClick(Qt.Key_Escape)
    }

    // One that is locked is changed only where it was made: Enter shows what there is to do.
    function test_enter_on_a_locked_rule() {
        const h = make("microsoft")
        tabTo(find(h, "ruleList"))
        for (let down = 0; down < 3; ++down)
            keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryVerify(() => h.dialog.page.menu.opened)
        compare(h.rules.calls, [])
        keyClick(Qt.Key_Escape)
        tryVerify(() => find(h, "ruleList").activeFocus)
    }

    function test_the_switch_and_the_menu_with_the_pointer() {
        const h = make("microsoft")
        wait(50)
        mouseClick(findChild(row(h, 2), "ruleSwitch"))
        compare(h.rules.calls, ["setOn 2 true"])
        let point
        const taps = row(h, 1).taps
        taps.tapped.connect(at => { point = at })
        mouseClick(findChild(row(h, 1), "ruleTitle"))
        compare(find(h, "ruleRows").currentIndex, 1)
        // The test's mouse makes no second tap of two clicks.
        taps.doubleTapped(point, Qt.LeftButton)
        compare(h.rules.calls, ["setOn 2 true", "edit 1"])
    }

    function test_the_menu() {
        const h = make("microsoft")
        tabTo(find(h, "ruleList"))
        keyClick(Qt.Key_Menu)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(h.rules, "calls", ["runNow 0"])
        tryVerify(() => !h.dialog.page.menu.visible && find(h, "ruleList").activeFocus)
        keyClick(Qt.Key_F10, Qt.ShiftModifier)
        tryVerify(() => h.dialog.page.menu.opened)
        keyClick(Qt.Key_Return)
        tryCompare(h.rules, "calls", ["runNow 0", "edit 0"])
        // Of the rule the keyboard went to, at once.
        tryVerify(() => find(h, "ruleList").activeFocus)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Menu)
        keyClick(Qt.Key_Return)
        tryCompare(h.rules, "calls", ["runNow 0", "edit 0", "edit 1"])
    }

    function test_the_buttons_of_the_current_row_are_tab_stops() {
        const h = make("microsoft")
        tabTo(find(h, "ruleList"))
        keyClick(Qt.Key_Tab)
        verify(findChild(row(h, 0), "ruleMore").activeFocus)
        compare(findChild(row(h, 0), "ruleMore").text, "More")
        keyClick(Qt.Key_Tab)
        verify(findChild(row(h, 0), "ruleSwitch").activeFocus)
        keyClick(Qt.Key_Tab)
        verify(find(h, "rulesWhere").activeFocus)
    }

    function test_the_states_of_the_page() {
        const h = make(null)
        verify(find(h, "rulesReading").visible)
        verify(!find(h, "newRule").enabled)
        h.rules.showNone()
        const empty = find(h, "rulesPage")
        verify(empty.visible)
        compare(empty.title, "No rules for Personal")
        empty.acted()
        compare(h.rules.calls, ["newRule"])
        h.rules.state = "failed"
        compare(empty.action, "Try again")
        empty.acted()
        compare(h.rules.calls, ["newRule", "tryAgain"])
    }

    function test_the_bar_over_the_list_data() {
        return [
            { tag: "offline", action: "", other: "", icon: "offline" },
            { tag: "forbidden", action: "", other: "", icon: "lock" },
            { tag: "refused", action: "Try again", other: "Edit", icon: "warning" },
            { tag: "failed", action: "Try again", other: "", icon: "warning" }
        ]
    }

    function test_the_bar_over_the_list(data) {
        const h = make("google")
        const bar = find(h, "rulesNotice")
        verify(!bar.visible)
        h.rules.notice = "Google didn't take the rule Rowing."
        h.rules.noticeKind = data.tag
        verify(bar.visible)
        compare(bar.actionText, data.action)
        compare(bar.otherText, data.other)
        compare(bar.iconName, data.icon)
        bar.acted()
        bar.otherActed()
        compare(h.rules.calls, ["tryAgain", "editRefused"])
    }

    function test_another_account() {
        const h = make("microsoft")
        const accounts = find(h, "ruleAccounts")
        verify(accounts.visible)
        accounts.chosen(1)
        compare(h.rules.calls, ["selectAccount 1"])
        h.rules.accountTitles = ["Work"]
        verify(!accounts.visible)
    }

    function test_where_rules_run_and_what_may_be_lost() {
        const h = make("microsoft")
        tabTo(find(h, "rulesWhere"))
        keyClick(Qt.Key_Space)
        tryVerify(() => h.dialog.page.where.opened)
        compare(h.dialog.page.where.width, Theme.rulesWhereWidth)
        keyClick(Qt.Key_Escape)
        tryVerify(() => find(h, "rulesWhere").activeFocus)
        tabTo(find(h, "rulesReadMore"))
        keyClick(Qt.Key_Space)
        tryVerify(() => h.dialog.page.losses.opened)
        verify(!findChild(h.dialog.page.losses.contentItem, "warningChange").visible)
        keyClick(Qt.Key_Escape)
        tryVerify(() => find(h, "rulesReadMore").activeFocus)
        compare(h.rules.calls, [], "reading it again answers nothing")
    }

    function test_leaving_the_page_closes_it() {
        const h = make("microsoft")
        h.dialog.showSection(0)
        tryCompare(h.rules, "calls", ["close"])
    }

    // --- One pane at a time (§3.44) -------------------------------------------------------------------

    function resize(width: int) {
        const window = testCase.Window.window
        window.width = width
        tryCompare(window.contentItem, "width", width)
        waitForRendering(testCase)
        wait(20)
    }

    function inside(item: var, name: var): bool {
        for (let at = item; at; at = at.parent) {
            if (at === name)
                return true
        }
        return false
    }

    function test_the_page_after_the_list_of_sections() {
        resize(500)
        const h = createTemporaryObject(harness, testCase)
        h.rules.fill("microsoft")
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        compare(h.dialog.width, 500 - 2 * Theme.dialogMarginNarrow)
        verify(h.dialog.navigation.activeFocus)
        verify(!find(h, "settingsPage").visible)
        keyClick(Qt.Key_Return)
        tryVerify(() => find(h, "settingsPage").visible && !h.dialog.navigation.visible)
        compare(h.dialog.backText, "Settings")
        verify(inside(testCase.Window.window.activeFocusItem, find(h, "settingsPage")))
        // Everything has its place beside or under the other.
        const page = h.dialog.page
        tryVerify(() => page.column.width > 300, 1000, "it has its width")
        const end = page.column.width
        const accounts = find(h, "ruleAccounts")
        const add = find(h, "newRule")
        verify(accounts.x + accounts.width <= end && add.x + add.width <= end)
        verify(add.y >= accounts.y + accounts.height || add.x >= accounts.x + accounts.width)
        for (let at = 0; at < 5; ++at) {
            const one = row(h, at)
            const more = findChild(one, "ruleMore")
            verify(more.mapToItem(page.column, more.width, 0).x <= end)
            const title = findChild(one, "ruleTitle")
            verify(title.mapToItem(one, title.width, 0).x <= more.mapToItem(one, 0, 0).x)
            verify(!title.truncated && !findChild(one, "ruleLine").truncated, "rule " + at + " is read whole")
        }
        tabTo(find(h, "ruleList"))
        keyClick(Qt.Key_End)
        const last = row(h, 4)
        tryVerify(() => last.mapToItem(page, 0, last.height).y <= page.height, 1000, "the last one is on screen")
        keyClick(Qt.Key_Left, Qt.AltModifier)
        tryVerify(() => h.dialog.navigation.visible && h.dialog.navigation.activeFocus)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.visible)
    }

    function test_what_is_open_stays_in_every_width_data() {
        return [
            { tag: "menu", from: "ruleList", key: Qt.Key_Menu, popup: h => h.dialog.page.menu },
            { tag: "where", from: "rulesWhere", key: Qt.Key_Space, popup: h => h.dialog.page.where },
            { tag: "losses", from: "rulesReadMore", key: Qt.Key_Space, popup: h => h.dialog.page.losses }
        ]
    }

    function test_what_is_open_stays_in_every_width(data) {
        const h = make("microsoft")
        const from = find(h, data.from)
        tabTo(from)
        keyClick(data.key)
        const popup = data.popup(h)
        tryVerify(() => popup.opened && !inside(testCase.Window.window.activeFocusItem, h.dialog.contentItem))
        const at = testCase.Window.window.activeFocusItem
        for (const width of [500, 1000, 500]) {
            resize(width)
            verify(popup.opened && testCase.Window.window.activeFocusItem === at, "it has the keyboard")
            verify(find(h, "settingsPage").visible, "its page is there")
            compare(h.dialog.navigation.visible, width === 1000)
            const place = popup.contentItem.mapToItem(null, 0, 0)
            verify(place.x >= 0 && place.x + popup.contentItem.width <= width, "it is in the window")
            if (data.tag === "menu") {
                const more = findChild(row(h, 0), "ruleMore")
                fuzzyCompare(popup.background.mapToItem(more, popup.width, 0).x, more.width, 1, "under its button")
                fuzzyCompare(popup.background.mapToItem(more, 0, 0).y, more.height + Theme.space4, 1)
            }
        }
        keyClick(Qt.Key_Escape)
        tryVerify(() => !popup.visible && from.activeFocus)
        keyClick(Qt.Key_Escape)
        tryVerify(() => h.dialog.navigation.visible && h.dialog.navigation.activeFocus)
    }
}
