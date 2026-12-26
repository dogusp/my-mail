import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Settings → Appearance, Mail and Allowed senders (DESIGN §3.18, §3.19) in the dialog, driven through the
// stand-in core objects.
TestCase {
    id: testCase

    name: "SettingsPages"
    width: 1000
    height: 760
    visible: true
    when: windowShown

    Component {
        id: harness

        Item {
            id: root

            property alias dialog: dialog
            property alias settings: settings
            property alias preferences: preferences
            property alias senders: senders

            width: testCase.width
            height: testCase.height

            Core.Settings {
                id: settings
            }
            Core.Accounts {
                id: accounts
            }
            Core.SignIn {
                id: signIn
            }
            Core.Preferences {
                id: preferences
            }
            Core.PictureSenders {
                id: senders
            }

            SettingsDialog {
                id: dialog

                settings: settings
                accounts: accounts
                signIn: signIn
                preferences: preferences
                senders: senders
            }

            SignalSpy {
                id: helpSpy

                objectName: "helpSpy"
                target: dialog
                signalName: "mailLinkHelpRequested"
            }
        }
    }

    function make(section: string): var {
        const h = createTemporaryObject(harness, testCase)
        h.settings.section = h.settings.sections.indexOf(section)
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        verify(h.dialog.page, section)
        return h
    }

    function cleanup() {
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
        verify(item.visualFocus ?? true)
    }

    // --- Appearance -------------------------------------------------------------------------------

    function test_the_theme_cards() {
        const h = make("Appearance")
        const cards = find(h, "themeCards")
        compare(cards.labels, ["System", "Light", "Dark"])
        compare(find(h, "themeNote").text, "Your desktop is dark now, and my-mail follows it.")
        tabTo(cards)
        keyClick(Qt.Key_Right)
        compare(h.preferences.calls, ["setTheme 1"])
        compare(cards.currentIndex, 1)
        compare(find(h, "themeNote").text, "my-mail stays light, whatever your desktop does.")
        const picture = findAll(cards, "themePicture")[2]
        mouseClick(picture)
        compare(h.preferences.calls, ["setTheme 1", "setTheme 2"])
        verify(!cards.visualFocus, "a click shows no ring")
        const outlines = findAll(cards, "themeOutline")
        compare(outlines[2].border.width, Theme.pictureOutline)
        compare(outlines[0].border.width, Theme.borderWidth)
        verify(Qt.colorEqual(outlines[2].border.color, Theme.accent))
    }

    function test_the_accents() {
        const h = make("Appearance")
        const accents = find(h, "accents")
        compare(accents.labels, ["System", "Blue", "Purple", "Pink", "Red", "Orange", "Yellow", "Green", "Graphite"])
        const dots = findAll(accents, "accentDot")
        verify(Qt.colorEqual(dots[1].color, "#0088ff"))
        verify(Qt.colorEqual(dots[0].color, Theme.none), "the desktop's is a wheel")
        compare(findAll(accents, "accentRing").filter(ring => ring.visible).length, 1)
        tabTo(accents)
        keyClick(Qt.Key_Home)
        compare(h.preferences.calls, ["setAccent 0"])
        mouseClick(dots[3])
        compare(h.preferences.calls, ["setAccent 0", "setAccent 3"])
    }

    // The choices stand beside each other again after the text grew with the page open.
    function test_choices_stay_on_one_line_when_the_text_grows() {
        const h = make("Appearance")
        const motion = find(h, "motion")
        compare(motion.height, Theme.control)
        try {
            for (const size of [1.1, 1.2, 1.3, 1.4, 1.5]) {
                Session.textScale = size
                waitForRendering(h, 100)
            }
            tryVerify(() => motion.width >= motion.implicitWidth)
            tryVerify(() => motion.height < 2 * motion.contentItem.children[0].height,
                      1000, "one line")
        } finally {
            Session.reset()
        }
    }

    function test_the_text_size() {
        const h = make("Appearance")
        const size = find(h, "textSize")
        tabTo(size)
        compare(size.Accessible.name, "Text size")
        compare([size.value, size.minimumValue, size.maximumValue, size.stepSize], [100, 90, 150, 10])
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Left)
        mouseClick(find(h, "stepMore"))
        compare(h.preferences.calls, ["stepTextSize 1", "stepTextSize -1", "stepTextSize 1"])
        compare(find(h, "stepValue").text, "110%")
        compare(size.value, 110)
        h.preferences.canTextGrow = false
        verify(!find(h, "stepMore").enabled)
        keyClick(Qt.Key_Right)
        mouseClick(find(h, "stepMore"))
        compare(h.preferences.calls.length, 3, "at the largest it goes no further")
        h.preferences.canTextShrink = false
        keyClick(Qt.Key_Left)
        compare(h.preferences.calls.length, 3)
    }

    function test_density_motion_and_title_bar() {
        const h = make("Appearance")
        tabTo(find(h, "density"))
        keyClick(Qt.Key_Right)
        tabTo(find(h, "motion"))
        keyClick(Qt.Key_End)
        const bar = find(h, "titleBar")
        tabTo(bar)
        compare(bar.Accessible.role, Accessible.Switch)
        verify(!bar.Accessible.checked)
        keyClick(Qt.Key_Space)
        verify(bar.Accessible.checked)
        keyClick(Qt.Key_Return)
        verify(!bar.Accessible.checked)
        mouseClick(bar)
        compare(h.preferences.calls, ["setDensity 1", "setMotion 2", "setDesktopTitleBar true",
                                      "setDesktopTitleBar false", "setDesktopTitleBar true"])
    }

    function test_messages_are_darkened_or_not() {
        const h = make("Appearance")
        const dark = find(h, "darkMessages")
        verify(dark.Accessible.checked)
        tabTo(dark)
        keyClick(Qt.Key_Space)
        verify(!dark.Accessible.checked)
        compare(h.preferences.calls, ["setDarkMessages false"])
    }

    // The core refuses: the switch shows what is, not what was asked.
    function test_a_switch_shows_only_what_the_core_says() {
        const item = createTemporaryQmlObject('import MyMail; Switch { text: "One" }', testCase)
        let asked = 0
        item.toggleRequested.connect((on) => { asked += on ? 1 : 100 })
        mouseClick(item)
        compare(asked, 1)
        verify(!item.on)
        item.enabled = false
        mouseClick(item)
        compare(asked, 1)
    }

    // --- Mail -------------------------------------------------------------------------------------

    function test_mail_switches_and_choices() {
        const h = make("Mail")
        mouseClick(find(h, "conversations"))
        mouseClick(find(h, "previews"))
        const read = find(h, "markRead")
        compare(read.text, "When I open it")
        tabTo(read)
        keyClick(Qt.Key_Return)
        const menu = findChild(read, "dropDownMenu")
        tryVerify(() => menu.opened)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryVerify(() => !menu.visible)
        compare(h.preferences.calls, ["setConversations false", "setPreviews false", "setMarkRead 1"])
        compare(read.text, "After 3 seconds")
        verify(read.activeFocus)
        tabTo(find(h, "afterMove"))
        tabTo(find(h, "focused1"))
        keyClick(Qt.Key_Space)
        compare(h.preferences.calls[3], "setFocused 1 true")
    }

    function test_the_focus_scrolls_the_page() {
        const h = make("Mail")
        const page = h.dialog.page
        verify(page.contentHeight > page.height)
        compare(page.contentY, 0)
        const last = find(h, "mailLinkHelp")
        tabTo(last)
        const bottom = last.mapToItem(page, 0, last.height).y
        verify(bottom <= page.height, "the last button is in sight: " + bottom)
        keyClick(Qt.Key_Space)
        compare(findChild(h, "helpSpy").count, 1)
        tabTo(find(h, "conversations"))
        const top = find(h, "conversations").mapToItem(page, 0, 0).y
        verify(top >= 0 && top < page.height, "up again: " + top)
    }

    function test_space_used() {
        const h = make("Mail")
        const kept = h.dialog.page.rowOf(h.dialog.page.column, "keep")
        compare(kept.note, "Newer mail opens without a connection.")
        h.preferences.keepText = "Mail that came after you freed up space opens without a connection."
        compare(kept.note, h.preferences.keepText)
        const row = h.dialog.page.rowOf(h.dialog.page.column, "space")
        verify(!findChild(row, "settingWarning").visible)
        h.preferences.spaceWarning = "Only 1.1 GB free on this disk"
        h.preferences.spaceText = "Work 9.4 GB · Personal 2.1 GB"
        verify(findChild(row, "settingWarning").visible)
        const free = find(h, "freeSpace")
        tabTo(free)
        keyClick(Qt.Key_Space)
        compare(h.preferences.calls, ["freeSpace"])
        h.preferences.canFreeSpace = false
        verify(!free.enabled)
        verify(find(h, "keepFor").activeFocus, "the keyboard is not lost with the button")
    }

    function test_the_mail_page_asks_while_it_is_seen() {
        const h = make("Mail")
        compare(h.preferences.seen, true)
        h.dialog.showSetting("Appearance", "")
        tryCompare(h.preferences, "seen", false)
    }

    function test_no_account_sorts_its_mail() {
        const h = make("Mail")
        h.preferences.focusedAccounts = []
        verify(!findChild(h.dialog.contentItem, "focused0"), "no account sorts its mail: no such group")
    }

    // The palette opens a setting (DESIGN §3.9): its row is marked and the keyboard is on its control.
    function test_a_setting_is_shown() {
        const h = make("Appearance")
        h.dialog.showSetting("Mail", "keep")
        const page = h.dialog.page
        compare(page.title, "Mail")
        const row = page.rowOf(page.column, "keep")
        verify(row.marked)
        verify(find(h, "keepFor").activeFocus)
        const y = row.mapToItem(page, 0, 0).y
        verify(y >= 0 && y + row.height <= page.height, "in sight: " + y)
        verify(page.reveal("space"))
        verify(!row.marked, "one at a time")
        verify(!page.reveal("nothing"))
        tryVerify(() => !page.rowOf(page.column, "space").marked, 2 * Theme.settingMarkTime)
        h.dialog.showSetting("Nowhere", "keep")
        compare(h.dialog.page, page)
    }

    function test_a_setting_opens_the_dialog_at_it() {
        const h = createTemporaryObject(harness, testCase)
        h.dialog.showSetting("Mail", "senders")
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        tryVerify(() => find(h, "showSenders").activeFocus)
    }

    // --- Allowed senders --------------------------------------------------------------------------

    function openSenders(h: var): var {
        tabTo(find(h, "showSenders"))
        keyClick(Qt.Key_Space)
        compare(h.dialog.page.title, "Pictures: allowed senders")
        verify(h.dialog.page.backButton.visualFocus)
        return h.dialog.page
    }

    function test_senders_there_and_back() {
        const h = make("Mail")
        const page = openSenders(h)
        compare(page.list.count, 3)
        verify(!find(h, "senderField").visible, "three need no search")
        compare(page.list.itemAtIndex(0).Accessible.name,
                "Mara Lindqvist, mara.lindqvist@example.com, Allowed 12 December")
        page.backButton.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(h.dialog.page.title, "Mail")
        tryVerify(() => find(h, "showSenders").activeFocus)
    }

    function test_removing_keeps_the_place() {
        const h = make("Mail")
        const page = openSenders(h)
        tabTo(find(h, "removeSender1"))
        keyClick(Qt.Key_Space)
        compare(h.senders.calls, ["removeRow 1"])
        tryVerify(() => find(h, "removeSender1").activeFocus, 1000, "the next one")
        // A quick second press doesn't remove that one too.
        const next = find(h, "removeSender1")
        keyClick(Qt.Key_Space)
        keyClick(Qt.Key_Return)
        wait(next.hold.gap + 20)
        compare(h.senders.calls, ["removeRow 1"])
        keyClick(Qt.Key_Space)
        compare(h.senders.calls, ["removeRow 1", "removeRow 1"])
        tryVerify(() => find(h, "removeSender0").activeFocus, 1000, "the one before")
        wait(find(h, "removeSender0").hold.gap + 20)
        keyClick(Qt.Key_Space)
        verify(find(h, "noSenders").visible)
        verify(page.backButton.activeFocus)
    }

    function test_many_senders() {
        const h = make("Mail")
        h.senders.many(500)
        const page = openSenders(h)
        verify(page.list.contentItem.children.length < 40, "only what is seen is made")
        const field = find(h, "senderField")
        verify(field.visible)
        tabTo(field)
        keyClick(Qt.Key_4)
        keyClick(Qt.Key_9)
        keyClick(Qt.Key_9)
        compare(page.list.count, 1)
        keyClick(Qt.Key_X)
        verify(find(h, "senderNotFound").visible)
        compare(find(h, "senderNotFound").text, "No sender matches “499x”.")
    }

    // Searched right after the page opened, before the rows further down were made: Qt warns when it was at
    // one that is gone.
    function test_a_quick_search_among_many_senders() {
        failOnWarning(/DelegateModel/)
        const h = make("Mail")
        for (let round = 0; round < 10; ++round) {
            h.senders.query = ""
            h.senders.many(500)
            h.dialog.subPage = "senders"
            waitForRendering(h.dialog.page.list, 30)
            h.senders.search("nobody")
            compare(h.dialog.page.list.count, 0)
            h.dialog.subPage = ""
        }
    }

    function test_leaving_the_section_leaves_the_page_inside() {
        const h = make("Mail")
        openSenders(h)
        h.dialog.showSection(1)
        h.dialog.showSection(2)
        compare(h.dialog.page.title, "Mail")
    }

    // --- Sizes ------------------------------------------------------------------------------------

    function test_large_text_and_narrow_windows_data() {
        const rows = []
        for (const section of ["Appearance", "Mail"])
            for (const scale of [0.8, 1.3, 2.0])
                for (const width of [560, 1000])
                    rows.push({ tag: section + " " + scale + " " + width, section: section, scale: scale, width: width })
        return rows
    }

    function test_large_text_and_narrow_windows(data) {
        const window = testCase.Window.window
        Session.textScale = data.scale
        window.width = data.width
        const h = make(data.section)
        const page = h.dialog.page
        verify(page.contentWidth <= page.width)
        for (const name of data.section === "Mail" ? ["conversations", "markRead", "keepFor", "freeSpace"]
                                                   : ["accents", "darkMessages", "density", "textSize", "motion", "titleBar"]) {
            const control = find(h, name)
            const left = control.mapToItem(page, 0, 0).x
            verify(left >= 0 && left + control.width <= page.width, name + " is inside: " + left + "+" + control.width)
            for (let owner = control.parent; owner; owner = owner.parent) {
                const setting = owner as SettingRow
                if (setting) {
                    const words = findChild(setting, "settingName")
                    verify(words.width >= Math.min(60, words.implicitWidth), name + " leaves its name room: " + words.width)
                    break
                }
            }
        }
        window.width = testCase.width
    }

    function findAll(item: var, name: string): var {
        const found = item.objectName === name ? [item] : []
        for (const child of item.children)
            found.push(...findAll(child, name))
        return found
    }
}
