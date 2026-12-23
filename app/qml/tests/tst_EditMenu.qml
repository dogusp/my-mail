import QtQuick
import QtQuick.Templates as T
import QtTest
import MyMail
import "mock" as Core

// The menu of a text (DESIGN §3.2): Cut, Copy, Paste and Select all by mouse and keyboard, in every kind
// of field, and what it offers for a misspelt word. The marks in a formatted text and what a suggestion
// does there are checked with the real objects by `tests/spelling.rs`.
TestCase {
    id: testCase

    name: "EditMenu"
    width: 600
    height: 500
    visible: true
    when: windowShown

    Component {
        id: textComponent

        RichTextArea {
            name: "Message"
            width: 400
            height: 200
        }
    }
    Component {
        id: fieldComponent

        TextField {
            label: "Name"
            width: 300
        }
    }
    Component {
        id: lineComponent

        SearchField {
            id: line

            property int edits: 0

            width: 300
            onTextEdited: edits += 1
        }
    }
    Component {
        id: subjectComponent

        TextInputHost {}
    }
    Component {
        id: timeComponent

        TimeField {
            value: "08:00"
        }
    }
    Component {
        id: peopleComponent

        RecipientField {
            id: field

            fieldName: "to"
            label: "To"
            width: 400
            recipients: Core.Recipients {}
            suggestions: Core.Suggestions {}
        }
    }
    Component {
        id: settingsComponent

        SettingsSpelling {
            width: 560
        }
    }

    component TextInputHost: T.TextField {
        id: checked

        property int edits: 0
        property alias tools: tools

        width: 400
        height: 30
        selectByMouse: true
        onTextEdited: edits += 1

        FieldMenu {
            id: tools

            target: checked
            spelling: true
        }
    }

    function init() {
        Editor.calls = []
        Editor.held = "text"
        Editor.pictureOn = -1
        Spelling.calls = []
        Spelling.bad = []
        Spelling.own = []
        Spelling.on = true
        Spelling.languages = ["The languages of my desktop", "English", "Turkish"]
        Spelling.marked = [true, true, true]
        Spelling.canChoose = [true, true, true]
        Spelling.note = "A word is right when one of them knows it."
        Spelling.warning = ""
    }

    function row(menu: var, called: string): var {
        for (let index = 0; index < menu.count; ++index) {
            const item = menu.itemAt(index)
            if (item.objectName === called)
                return item
        }
        return null
    }

    // The rows from top to bottom, `-` for a line.
    function rows(menu: var): list<string> {
        const all = []
        for (let index = 0; index < menu.count; ++index)
            all.push(menu.itemAt(index).text ?? "-")
        return all
    }

    function chosen(menu: var, called: string) {
        const item = row(menu, called)
        verify(item, called)
        verify(item.enabled, called)
        mouseClick(item)
        tryCompare(menu, "visible", false)
    }

    function make(component: Component, properties: var): var {
        const made = createTemporaryObject(component, testCase, properties ?? {})
        verify(made)
        waitForRendering(made)
        return made
    }

    function test_the_right_button_opens_the_menu_where_it_is() {
        const area = make(textComponent)
        area.text = "one two three"
        mouseClick(area, 30, 8, Qt.RightButton)
        const menu = area.editMenu
        tryCompare(menu, "opened", true)
        compare(menu.x, 30)
        compare(menu.y, 8)
        verify(area.cursorPosition > 0)
        compare(rows(menu), ["Cut", "Copy", "Paste", "Paste without formatting", "-", "Select all"])
        const keys = ["cutText", "copyText", "pasteText", "pasteWords", "selectAllText"].map(name => row(menu, name).shortcut)
        compare(keys, ["Ctrl+X", "Ctrl+C", "Ctrl+V", "Ctrl+Shift+V", "Ctrl+A"])
        compare(row(menu, "cutText").enabled, false)
        compare(row(menu, "copyText").enabled, false)
        compare(row(menu, "pasteText").enabled, true)
        chosen(menu, "selectAllText")
        compare(area.selectedText, "one two three")
        tryCompare(area, "activeFocus", true)
    }

    function test_what_is_selected_stays_so_for_the_menu() {
        const area = make(textComponent)
        area.text = "one two three"
        area.selectAll()
        mouseClick(area, 30, 8, Qt.RightButton)
        const menu = area.editMenu
        tryCompare(menu, "opened", true)
        compare(area.selectedText, "one two three")
        compare(row(menu, "selectAllText").enabled, false)
        chosen(menu, "copyText")
        compare(Editor.calls.slice(-1), ["copy 0 13"])
        mouseClick(area, 30, 8, Qt.RightButton)
        tryCompare(menu, "opened", true)
        chosen(menu, "cutText")
        compare(Editor.calls.slice(-1), ["copy 0 13"])
        compare(area.length, 0)
    }

    function test_pasting_from_the_menu() {
        const area = make(textComponent)
        const menu = area.editMenu
        mouseClick(area, 10, 8, Qt.RightButton)
        tryCompare(menu, "opened", true)
        chosen(menu, "pasteText")
        compare(Editor.calls.slice(-1), ["paste false false"])
        mouseClick(area, 10, 8, Qt.RightButton)
        tryCompare(menu, "opened", true)
        chosen(menu, "pasteWords")
        compare(Editor.calls.slice(-1), ["paste false true"])

        // A picture has no words, and nothing cannot be pasted.
        for (const [held, all, words] of [["picture", true, false], ["", false, false]]) {
            Editor.held = held
            mouseClick(area, 10, 8, Qt.RightButton)
            tryCompare(menu, "opened", true)
            compare(row(menu, "pasteText").enabled, all)
            compare(row(menu, "pasteWords").enabled, words)
            keyClick(Qt.Key_Escape)
            tryCompare(menu, "visible", false)
        }
    }

    function test_the_keyboard_opens_it_at_the_cursor_data() {
        return [
            { tag: "Menu", key: Qt.Key_Menu, modifiers: Qt.NoModifier },
            { tag: "Shift+F10", key: Qt.Key_F10, modifiers: Qt.ShiftModifier }
        ]
    }

    function test_the_keyboard_opens_it_at_the_cursor(data) {
        const area = make(textComponent)
        area.text = "one two three"
        area.forceActiveFocus()
        area.cursorPosition = 7
        keyClick(data.key, data.modifiers)
        const menu = area.editMenu
        tryCompare(menu, "opened", true)
        compare(menu.x, area.cursorRectangle.x)
        verify(menu.y >= area.cursorRectangle.y + area.cursorRectangle.height)
        // The first that can be done has the focus.
        tryCompare(row(menu, "pasteText"), "activeFocus", true)
        keyClick(Qt.Key_S)
        tryCompare(row(menu, "selectAllText"), "activeFocus", true)
        keyClick(Qt.Key_Return)
        tryCompare(menu, "visible", false)
        compare(area.selectedText, "one two three")
        tryCompare(area, "activeFocus", true)
        keyClick(data.key, data.modifiers)
        tryCompare(menu, "opened", true)
        keyClick(Qt.Key_Escape)
        tryCompare(menu, "visible", false)
        compare(area.selectedText, "one two three")
    }

    function test_a_text_that_can_only_be_read_is_only_copied() {
        const area = make(textComponent, { readOnly: true })
        area.text = "one two"
        area.forceActiveFocus()
        area.selectAll()
        keyClick(Qt.Key_Menu)
        const menu = area.editMenu
        tryCompare(menu, "opened", true)
        compare(["cutText", "copyText", "pasteText", "pasteWords"].map(name => row(menu, name).enabled), [false, true, false, false])
        keyClick(Qt.Key_Escape)
        tryCompare(menu, "visible", false)
    }

    SignalSpy {
        id: pictureSpy

        signalName: "pictureMenuRequested"
    }

    function test_a_picture_keeps_its_own_menu() {
        const area = make(textComponent)
        area.text = "one two"
        pictureSpy.target = area
        pictureSpy.clear()
        area.forceActiveFocus()
        area.cursorPosition = 2
        Editor.pictureOn = 2
        keyClick(Qt.Key_Menu)
        compare(pictureSpy.count, 1)
        compare(area.editMenu.visible, false)
    }

    function test_the_plain_fields_have_it_too_data() {
        return [
            { tag: "a labelled field", component: fieldComponent, inner: "fieldInput" },
            { tag: "a search field", component: lineComponent, inner: "" },
            { tag: "recipients", component: peopleComponent, inner: "toInput" }
        ]
    }

    function test_the_plain_fields_have_it_too(data) {
        const field = make(data.component)
        const input = data.inner.length > 0 ? findChild(field, data.inner) : field
        input.text = "sam"
        input.forceActiveFocus()
        input.selectAll()
        mouseClick(input, 6, input.height / 2, Qt.RightButton)
        const menu = findChild(input, "fieldPointer").parent.menu
        tryCompare(menu, "opened", true)
        compare(rows(menu), ["Cut", "Copy", "Paste", "-", "Select all"])
        // Opening it leaves the field, but what was typed is still being typed.
        compare(input.text, "sam")
        compare(input.selectedText, "sam")
        chosen(menu, "cutText")
        compare(input.text, "")
        tryCompare(input, "activeFocus", true)
        keyClick(Qt.Key_F10, Qt.ShiftModifier)
        tryCompare(menu, "opened", true)
        chosen(menu, "pasteText")
        compare(input.text, "sam")
    }

    function test_what_the_menu_does_is_an_edit_like_a_key() {
        const field = make(lineComponent)
        field.text = "sam"
        field.forceActiveFocus()
        field.selectAll()
        keyClick(Qt.Key_Menu)
        const menu = findChild(field, "fieldPointer").parent.menu
        tryCompare(menu, "opened", true)
        chosen(menu, "cutText")
        compare(field.edits, 1)
        keyClick(Qt.Key_Z, Qt.ControlModifier)
        compare(field.text, "sam")
    }

    function test_no_suggestions_leave_no_empty_row() {
        Spelling.meant = []
        const area = make(textComponent)
        area.editMenu.openAt(Qt.point(0, 0), false, "teh", true, "teh")
        tryCompare(area.editMenu, "opened", true)
        compare(rows(area.editMenu).slice(0, 3), ["Add to dictionary", "Ignore", "-"])
        Spelling.meant = ["there", "these"]
    }

    function test_a_time_that_is_being_typed_waits_for_the_menu() {
        const field = make(timeComponent)
        field.forceActiveFocus()
        field.selectAll()
        keyClick(Qt.Key_9)
        keyClick(Qt.Key_Menu)
        const menu = findChild(field, "fieldPointer").parent.menu
        tryCompare(menu, "opened", true)
        compare(field.text, "9")
        keyClick(Qt.Key_Escape)
        tryCompare(menu, "visible", false)
        tryCompare(field, "activeFocus", true)
        compare(field.text, "9")
    }

    function test_a_misspelt_word_has_a_line_once_it_is_written() {
        Spelling.bad = ["teh"]
        const field = make(subjectComponent)
        field.forceActiveFocus()
        for (const key of "teh")
            keyClick(key)
        const waves = findChild(field.tools, "spellingWaves")
        wait(Theme.searchDebounce + 60)
        compare(waves.lines.length, 0)
        keyClick(Qt.Key_Space)
        tryVerify(() => waves.lines.length === 3)
        const start = waves.lines[0]
        fuzzyCompare(start, field.positionToRectangle(0).x, 0.5)
        // It goes with its word at once.
        field.cursorPosition = 0
        keyClick(Qt.Key_A)
        keyClick(Qt.Key_Space)
        tryVerify(() => waves.lines.length === 3 && waves.lines[0] > start)
    }

    function test_suggestions_come_first_and_replace_the_word() {
        Spelling.bad = ["teh"]
        const field = make(subjectComponent)
        field.text = "See teh plan"
        field.forceActiveFocus()
        tryVerify(() => field.tools.wrong.length === 2)
        field.cursorPosition = 5
        keyClick(Qt.Key_Menu)
        const menu = field.tools.menu
        tryCompare(menu, "opened", true)
        compare(rows(menu), ["there", "these", "-", "Add to dictionary", "Ignore", "-", "Cut", "Copy", "Paste", "-", "Select all"])
        tryCompare(row(menu, "suggestion0"), "activeFocus", true)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(menu, "visible", false)
        compare(field.text, "See these plan")
        compare(field.cursorPosition, 9)
        verify(field.edits > 0)
        keyClick(Qt.Key_Z, Qt.ControlModifier)
        compare(field.text, "See teh plan")
    }

    function test_a_word_is_added_ignored_and_taken_away() {
        Spelling.bad = ["teh"]
        const field = make(subjectComponent)
        field.text = "teh"
        tryVerify(() => field.tools.wrong.length === 2)
        const menu = field.tools.menu
        const at = field.positionToRectangle(1)
        mouseClick(field, at.x, at.y + 4, Qt.RightButton)
        tryCompare(menu, "opened", true)
        chosen(menu, "ignoreWord")
        mouseClick(field, at.x, at.y + 4, Qt.RightButton)
        tryCompare(menu, "opened", true)
        chosen(menu, "addWord")
        compare(Spelling.calls.slice(-3), ["ignore teh", "suggest teh", "add teh"])
        tryVerify(() => field.tools.wrong.length === 0)
        mouseClick(field, at.x, at.y + 4, Qt.RightButton)
        tryCompare(menu, "opened", true)
        compare(rows(menu), ["Remove from dictionary", "-", "Cut", "Copy", "Paste", "-", "Select all"])
        chosen(menu, "removeWord")
        compare(Spelling.calls.slice(-1), ["remove teh"])
        tryVerify(() => field.tools.wrong.length === 2)
    }

    function test_the_menu_opens_without_suggestions_when_they_take_long() {
        const area = make(textComponent)
        area.editMenu.openAt(Qt.point(0, 0), false, "teh", true, "teh")
        area.editMenu.ticket = 999
        compare(area.editMenu.visible, false)
        tryCompare(area.editMenu, "opened", true, 2 * Theme.tooltipDelay)
        compare(rows(area.editMenu).slice(0, 3), ["Add to dictionary", "Ignore", "-"])
    }

    function test_settings_turn_it_off_and_choose_languages() {
        const part = make(settingsComponent)
        compare(Spelling.calls, ["lookAgain"])
        mouseClick(findChild(part, "checkSpelling"))
        compare(Spelling.calls.slice(-1), ["setOn false"])
        const button = findChild(part, "spellingLanguages")
        compare(button.text, "Turkish, English")
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        const menu = findChild(part, "spellingLanguagesMenu")
        tryCompare(menu, "opened", true)
        compare(rows(menu), Spelling.languages)
        compare(menu.itemAt(2).marked, true)
        keyClick(Qt.Key_T)
        tryCompare(menu.itemAt(0), "activeFocus", false)
        keyClick(Qt.Key_Return)
        tryCompare(menu, "visible", false)
        compare(Spelling.calls.slice(-1), ["choose 2"])
    }

    function test_settings_say_quietly_that_nothing_is_installed() {
        Spelling.languages = []
        Spelling.marked = []
        Spelling.canChoose = []
        Spelling.note = "There is no dictionary on this computer."
        const part = make(settingsComponent)
        compare(findChild(part, "spellingLanguages").enabled, false)
        verify(findChild(part, "checkSpelling").enabled)
        compare(findChild(part, "settingWarning").visible, false)
    }
}
