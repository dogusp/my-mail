import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The command palette (DESIGN §3.4) and the shortcut sheet (§3.14).
TestCase {
    id: tests

    name: "Palette"
    width: 1000
    height: 760
    visible: true
    when: windowShown

    Component {
        id: scene

        Item {
            property alias panel: panel
            property alias finder: finder
            property alias commands: commands
            property alias sheet: sheet
            property alias shortcuts: shortcuts
            property alias before: before

            width: tests.width
            height: tests.height

            Core.Commands { id: commands }
            Core.CommandPalette { id: finder }
            Core.Shortcuts { id: shortcuts }

            Button { id: before; x: 20; y: 20; text: "Before" }

            PalettePanel { id: panel; commandPalette: finder; commands: commands }
            PaletteShortcuts { id: sheet; shortcuts: shortcuts }
        }
    }

    function init() {
        Session.reset()
    }

    function open(): var {
        const w = createTemporaryObject(scene, tests)
        w.before.forceActiveFocus(Qt.TabFocusReason)
        return w
    }

    function openPalette(): var {
        const w = open()
        w.panel.show()
        tryCompare(w.panel, "opened", true)
        verify(part(w.panel, "paletteField").activeFocus)
        return w
    }

    function part(popup: var, name: string): Item {
        tryVerify(() => findChild(popup.contentItem, name) !== null, 2000, name)
        return findChild(popup.contentItem, name)
    }

    function type(text: string) {
        for (const letter of text)
            keyClick(letter)
    }

    function test_place_and_width() {
        const w = openPalette()
        compare(w.panel.y, Theme.paletteTop)
        compare(w.panel.width, Theme.paletteWidth)
        compare(w.panel.x, (w.width - w.panel.width) / 2)
        compare(w.panel.modal, false)
    }

    function test_find_and_run() {
        const w = openPalette()
        type("acc")
        compare(w.finder.query, "acc")
        compare(findChild(part(w.panel, "result-0"), "matchedRun").text, "Acc")
        keyClick(Qt.Key_Down)
        verify(part(w.panel, "result-1").marked)
        keyClick(Qt.Key_Return)
        tryCompare(w.panel, "visible", false)
        compare(w.finder.calls.slice(-2), ["run 1", "close"])
        verify(w.before.activeFocus && w.before.visualFocus)
    }

    function test_unavailable_says_why_and_does_nothing() {
        const w = openPalette()
        type("re")
        const row = part(w.panel, "result-3")
        compare(row.available, false)
        compare(row.trailing, "Select a message first")
        mouseClick(row)
        verify(w.panel.opened)
        verify(!w.finder.calls.some(call => call.startsWith("run")))
        for (let step = 0; step < 6; ++step)
            keyClick(Qt.Key_Down)
        compare(w.finder.markedRow, 2, "the arrows pass over what cannot run")
    }

    function test_nothing_found_searches_mail() {
        const w = openPalette()
        type("xyz")
        compare(part(w.panel, "paletteNone").text, "No command matches “xyz”")
        compare(part(w.panel, "result-0").text, "Search mail for “xyz”")
        verify(part(w.panel, "result-0").marked)
    }

    function test_several_messages() {
        const w = open()
        w.finder.selected = 12
        w.panel.show()
        tryCompare(w.panel, "opened", true)
        verify(part(w.panel, "paletteChip").visible)
        compare(part(w.panel, "paletteBack").visible, false)
        compare(part(w.panel, "paletteField").Accessible.name, "12 messages, Type a command or a folder…")
    }

    function test_step_and_back() {
        for (const key of [Qt.Key_Escape, Qt.Key_Backspace]) {
            const w = openPalette()
            w.finder.run(6)
            verify(w.panel.opened)
            verify(part(w.panel, "paletteBack").visible)
            compare(w.finder.placeholder, "Until when?")
            keyClick(key)
            compare(w.finder.step, "")
            verify(w.panel.opened)
            keyClick(Qt.Key_Escape)
            tryCompare(w.panel, "visible", false)
            verify(w.before.activeFocus)
        }
    }

    function test_step_with_words_typed() {
        const w = openPalette()
        w.finder.run(6)
        type("to")
        keyClick(Qt.Key_Backspace)
        compare(w.finder.step, "snooze", "Backspace takes letters first")
        compare(part(w.panel, "paletteField").text, "t")
    }

    function test_its_own_keys_close_it() {
        const w = open()
        w.commands.append({ commandId: "command-palette", keys: "Ctrl+K", ready: true })
        w.panel.show()
        tryCompare(w.panel, "opened", true)
        // Unlike a key, a shortcut is heard only in the active window, which a Wayland compositor
        // makes this one some time after it is shown.
        tryVerify(() => w.Window.active)
        keyClick(Qt.Key_K, Qt.ControlModifier)
        tryCompare(w.panel, "visible", false)
        w.panel.show()
        tryCompare(w.panel, "opened", true)
        w.panel.show()
        tryCompare(w.panel, "visible", false)
    }

    function test_press_outside_closes_it() {
        const w = openPalette()
        mouseClick(w, 10, 740)
        tryCompare(w.panel, "visible", false)
    }

    function test_narrow_window_and_large_text() {
        Session.textScale = 1.5
        const w = open()
        w.finder.selected = 12
        w.width = 420
        w.panel.show()
        tryCompare(w.panel, "opened", true)
        const at = w.panel.background.mapToItem(null, 0, 0)
        verify(at.y + w.panel.height <= tests.height)
    }

    // --- The shortcuts ------------------------------------------------------------------------------

    function rows(sheet: var): var {
        const found = []
        const walk = (item) => {
            if (item.objectName === "shortcutRow")
                found.push(item)
            for (const child of item.children)
                walk(child)
        }
        walk(sheet.contentItem)
        return found
    }

    function test_sheet_finds() {
        const w = open()
        w.sheet.show(true)
        tryCompare(w.sheet, "opened", true)
        const field = findChild(w.sheet.header, "shortcutField")
        verify(field.activeFocus)
        compare(rows(w.sheet).length, 35)
        type("folder")
        compare(rows(w.sheet).map(row => row.modelData.name), ["Folder…", "New folder", "Folder list"])
        field.clear()
        type("ctrl+z")
        compare(rows(w.sheet).map(row => row.Accessible.name), ["Undo, Ctrl+Z"])
        type("zz")
        compare(part(w.sheet, "shortcutNone").text, "No shortcut matches “ctrl+zzz”.")
        keyClick(Qt.Key_Escape)
        tryCompare(w.sheet, "visible", false)
        verify(w.before.activeFocus)
        w.sheet.show(true)
        tryCompare(w.sheet, "opened", true)
        compare(field.text, "")
        compare(rows(w.sheet).length, 35)
    }

    function test_sheet_with_large_text_scrolls_by_keys() {
        Session.textScale = 1.5
        const w = open()
        w.sheet.show(true)
        tryCompare(w.sheet, "opened", true)
        verify(w.sheet.columns < 3)
        compare(rows(w.sheet).length, 35, "no group is lost")
        const page = w.sheet.contentItem
        verify(page.interactive)
        keyClick(Qt.Key_PageDown)
        verify(page.contentY > 0)
        for (let step = 0; step < 20; ++step)
            keyClick(Qt.Key_PageDown)
        compare(page.contentY, page.contentHeight - page.height)
        keyClick(Qt.Key_Up)
        verify(page.contentY < page.contentHeight - page.height)
    }
}
