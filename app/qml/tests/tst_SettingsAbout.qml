import QtQuick
import QtTest
import MyMail
import "mock" as Core

// Settings → Keyboard (DESIGN §3.20), About and Licences (§3.21) in the dialog, driven through the stand-in core
// objects.
TestCase {
    id: testCase

    name: "SettingsAbout"
    width: 1000
    height: 700
    visible: true
    when: windowShown

    Component {
        id: harness

        Item {
            property alias dialog: dialog
            property alias settings: settings
            property alias shortcuts: shortcuts
            property alias about: about
            property alias licences: licences
            property alias paletteSpy: paletteSpy

            width: testCase.width
            height: testCase.height

            Core.Settings { id: settings }
            Core.Accounts { id: accounts }
            Core.SignIn { id: signIn }
            Core.Shortcuts { id: shortcuts }
            Core.About { id: about }
            Core.Licences { id: licences }

            SettingsDialog {
                id: dialog

                settings: settings
                accounts: accounts
                signIn: signIn
                shortcuts: shortcuts
                about: about
                licences: licences
            }

            SignalSpy {
                id: paletteSpy

                target: dialog
                signalName: "paletteRequested"
            }
        }
    }

    function make(section: string): var {
        const h = createTemporaryObject(harness, testCase)
        h.settings.section = h.settings.sections.indexOf(section)
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        // Where the pages come first (DESIGN §3.44).
        if (h.dialog.narrow) {
            keyClick(Qt.Key_Return)
            waitForRendering(h.dialog.contentItem)
        }
        return h
    }

    function cleanup() {
        Session.reset()
        testCase.Window.window.width = testCase.width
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

    function type(words: string) {
        for (const letter of words)
            keyClick(letter)
    }

    function rows(item: var): var {
        const found = item.objectName === "keyRow" ? [item] : []
        for (const child of item.children)
            found.push(...rows(child))
        return found
    }

    // --- Keyboard ---------------------------------------------------------------------------------

    function test_every_key_in_two_columns() {
        const h = make("Keyboard")
        const page = h.dialog.page
        compare(page.columns, 2)
        const all = rows(page.column)
        compare(all.length, h.shortcuts.all.reduce((sum, group) => sum + group.rows.length, 0))
        compare(all[0].Accessible.name, "Archive, Backspace")
        verify(find(h, "keyNote").text.startsWith("The keys Outlook uses"))
    }

    function test_finding_a_key() {
        const h = make("Keyboard")
        const field = find(h, "keyField")
        tabTo(field)
        type("mark")
        compare(h.dialog.page.columns, 1)
        compare(find(h, "keyNote").text, "3 shortcuts")
        compare(rows(h.dialog.page.column).map(row => row.Accessible.name),
                ["Flag or clear the flag, Insert", "Mark as read, Ctrl+Q", "Mark as unread, Ctrl+U"])
        const clear = findChild(field, "clearField")
        verify(clear.visible)
        mouseClick(clear)
        compare(field.text, "")
        verify(field.activeFocus, "it goes on in the field")
        verify(!clear.visible)
        compare(h.dialog.page.columns, 2)
    }

    function test_no_key_leads_to_the_palette() {
        const h = make("Keyboard")
        tabTo(find(h, "keyField"))
        type("print")
        const none = find(h, "keyNone")
        verify(none.visible)
        verify(!find(h, "keyNote").visible)
        compare(rows(h.dialog.page.column).length, 0)
        verify(waitForPolish(testCase.Window.window)) // the page is laid out before anybody can press
        mouseClick(none.button)
        compare(h.paletteSpy.count, 1)
        tryVerify(() => !h.dialog.visible)
    }

    function test_the_field_scrolls_the_page() {
        const h = make("Keyboard")
        const page = h.dialog.page
        tabTo(find(h, "keyField"))
        keyClick(Qt.Key_Down)
        compare(page.contentY, Math.min(Theme.shortcutRowHeight, page.contentHeight - page.height))
        keyClick(Qt.Key_PageDown)
        compare(page.contentY, page.contentHeight - page.height)
        keyClick(Qt.Key_PageUp)
        keyClick(Qt.Key_PageUp)
        compare(page.contentY, 0)
    }

    function test_an_old_search_is_gone() {
        const h = make("Keyboard")
        h.shortcuts.search("mark")
        h.dialog.showSection(0)
        h.dialog.showSection(h.settings.sections.indexOf("Keyboard"))
        compare(h.dialog.page.columns, 2)
    }

    // --- About -------------------------------------------------------------------------------------

    function test_about() {
        const h = make("About")
        compare(find(h, "versionText").text, "Version 1.0.0 · Flatpak")
        const copy = find(h, "copyDetails")
        tabTo(copy)
        compare(copy.text, "Copy details")
        keyClick(Qt.Key_Space)
        compare(copy.text, "Copied")
        tryCompare(copy, "text", "Copy details", 2 * Theme.copiedFeedback)
        tabTo(find(h, "openSource"))
        keyClick(Qt.Key_Space)
        tabTo(find(h, "openReport"))
        keyClick(Qt.Key_Space)
        compare(h.about.calls, ["enter", "copyDetails", "openSource", "openReport"])
        verify(find(h, "openSource").Accessible.name !== find(h, "openReport").Accessible.name)
    }

    // Nobody is asked before the button is pressed, and the keyboard stays on it through all of it.
    function test_a_new_version_by_keyboard() {
        const h = make("About")
        const ask = find(h, "askNewest")
        tabTo(ask)
        compare(ask.text, "Check for a new version")
        compare(h.about.calls, ["enter"])
        keyClick(Qt.Key_Space)
        compare(ask.text, "Cancel")
        verify(ask.activeFocus)
        keyClick(Qt.Key_Escape)
        compare(h.about.calls, ["enter", "ask", "cancel"])
        verify(h.dialog.opened, "Esc gives up asking, not the settings")
        verify(ask.activeFocus)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.visible)
        tryVerify(() => h.about.calls.includes("leave"))
    }

    function test_a_newer_version_is_a_box_with_its_page() {
        const h = make("About")
        const [open, box, sign] = [find(h, "openNewest"), find(h, "newsBox"), find(h, "newsSign")]
        verify(!open.visible && !box.visible && !sign.visible)
        mouseClick(find(h, "askNewest"))
        compare(h.about.calls, ["enter", "ask"])
        h.about.show("news", "my-mail 1.1.0 is out, released on 14 February 2027",
                     "Download the .deb there and open it with your software app. Your accounts and mail stay.",
                     "Check again", "Open its page")
        verify(open.visible && box.visible && sign.visible)
        verify(open.primary && !find(h, "askNewest").primary)
        tryVerify(() => find(h, "askNewest").x > open.x, 1000, "they stand beside each other")
        mouseClick(open)
        compare(h.about.calls, ["enter", "ask", "openNewest"])
        h.about.show("warning", "This version is 3 months old", "Newer ones repair security faults.",
                     "Check for a new version", "")
        h.about.urgent = true
        verify(find(h, "askNewest").primary && !open.visible && !box.visible)
        compare(sign.glyph, "warning")
    }

    // The main menu and the foot of the window lead to the row, not to an answer.
    function test_the_menu_leads_to_the_button() {
        const h = make("Keyboard")
        h.dialog.showSetting("About", "version")
        tryVerify(() => find(h, "askNewest").activeFocus)
        verify(!h.about.calls.includes("ask"))
    }

    function test_licences_there_and_back_data() {
        return [
            { tag: "its own", button: "ownLicence", row: 0 },
            { tag: "the others'", button: "showLicences", row: 1 }
        ]
    }

    function test_licences_there_and_back(data) {
        const h = make("About")
        tabTo(find(h, data.button))
        keyClick(Qt.Key_Space)
        compare(h.dialog.page.title, "Licences")
        compare(h.licences.currentRow, data.row)
        verify(h.dialog.page.backButton.visualFocus)
        keyClick(Qt.Key_Space)
        compare(h.dialog.page.title, "About")
        tryVerify(() => find(h, data.button).activeFocus)
    }

    function test_the_licences_by_keyboard() {
        const h = make("About")
        h.licences.show(false)
        h.dialog.openSubPage("licences", true)
        const names = find(h, "licenceNames")
        const text = find(h, "licenceText")
        tabTo(names)
        keyClick(Qt.Key_Down)
        compare(h.licences.currentRow, 2)
        verify(text.text.startsWith("QT WEBENGINE"))
        keyClick(Qt.Key_End)
        compare(h.licences.currentRow, h.licences.count - 1)
        keyClick(Qt.Key_Down)
        compare(h.licences.currentRow, h.licences.count - 1)
        keyClick(Qt.Key_Home)
        keyClick(Qt.Key_Up)
        compare(h.licences.currentRow, 0)
        mouseClick(find(h, "licence3"))
        compare(h.licences.currentRow, 3)
        verify(!names.visualFocus)
        keyClick(Qt.Key_Tab)
        verify(text.activeFocus)
        verify(text.readOnly)
        const flick = text.parent.parent
        keyClick(Qt.Key_End)
        verify(flick.contentY > 0)
        keyClick(Qt.Key_Tab)
        verify(!text.activeFocus, "Tab leaves the text")
        h.licences.selectRow(4)
        compare(flick.contentY, 0, "another text starts at its top")
    }

    function test_narrow_and_large_data() {
        const all = []
        for (const section of ["Keyboard", "About"])
            for (const [scale, width] of [[0.8, 560], [1.5, 1000], [2, 560]])
                all.push({ tag: section + " " + scale + " " + width, section: section, scale: scale, width: width })
        return all
    }

    function test_narrow_and_large(data) {
        const window = testCase.Window.window
        Session.textScale = data.scale
        window.width = data.width
        const h = make(data.section)
        const page = h.dialog.page
        const names = data.section === "Keyboard" ? ["keyField"] : ["copyDetails", "askNewest", "ownLicence", "openSource", "showLicences"]
        for (const name of names) {
            const control = find(h, name)
            const left = control.mapToItem(page, 0, 0).x
            verify(left >= 0 && left + control.width <= page.width, name + ": " + left + "+" + control.width)
        }
    }

    // The strong words and what goes on behind them stand on one line, with any text size.
    function test_the_promise_is_one_paragraph_data() {
        return [{ tag: "100 %", scale: 1 }, { tag: "150 %", scale: 1.5 }]
    }

    function test_the_promise_is_one_paragraph(data) {
        const h = make("About")
        const promise = find(h, "promise")
        // Changed while it shows, there and back.
        for (const scale of [1.5, 1, data.scale]) {
            Session.textScale = scale
            waitForRendering(promise)
        }
        const strong = find(h, "promiseStart")
        waitForRendering(promise)
        // The first and the last row with ink, of letters that go up and down: "Nothing", "my-mail h".
        const ink = (item, from, to) => {
            const image = grabImage(item)
            const rows = []
            for (let y = 0; y < Math.floor(item.lineHeight); ++y) {
                for (let x = from; x < to; ++x) {
                    if (image.alpha(x, y) > 128) {
                        rows.push(y)
                        break
                    }
                }
            }
            return [item.y + rows[0], item.y + rows[rows.length - 1]]
        }
        const start = Math.ceil(promise.indent)
        const one = ink(strong, 0, Math.floor(strong.width / 2))
        const other = ink(promise, start, start + Math.floor(promise.width / 4))
        verify(Math.abs(one[0] - other[0]) <= 1 && Math.abs(one[1] - other[1]) <= 1, one + " and " + other)
    }
}
