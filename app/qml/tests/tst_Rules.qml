import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The rule editor, its short form and the question before the first change (DESIGN §3.42), driven through the
// stand-in core objects.
TestCase {
    id: testCase

    name: "Rules"
    width: 1000
    height: 760
    visible: true
    when: windowShown

    Component {
        id: harness

        Item {
            property alias host: host
            property alias rules: rules
            property alias editor: editor
            property alias picker: picker

            width: testCase.width
            height: testCase.height

            Core.Rules { id: rules }
            Core.RuleEditor { id: editor }
            Core.FolderPicker { id: picker }

            RulesHost {
                id: host

                anchors.fill: parent
                rules: rules
                editor: editor
                folderPicker: picker
            }
        }
    }

    function make(page: string): var {
        const h = createTemporaryObject(harness, testCase)
        verify(h)
        if (page.length > 0) {
            h.editor.show(page)
            const dialog = page === "like" ? h.host.likeDialog : h.host.editorDialog
            tryVerify(() => dialog.opened)
            verify(h.host.engaged)
        }
        return h
    }

    function cleanup() {
        const window = testCase.Window.window
        window.width = testCase.width
        window.height = testCase.height
        tryCompare(window.contentItem, "width", testCase.width)
        Session.reset()
    }

    function find(dialog: var, name: string): var {
        const item = findChild(dialog.contentItem, name)
        verify(item, name)
        return item
    }

    function tabTo(item: var) {
        for (let step = 0; step < 50 && !item.activeFocus; ++step)
            keyClick(Qt.Key_Tab)
        verify(item.activeFocus, item + " is reached with Tab")
    }

    function test_the_editor_shows_the_rule() {
        const h = make("editor")
        const dialog = h.host.editorDialog
        compare(dialog.width, Theme.ruleDialogWidth)
        compare(find(dialog, "ruleEditorTitle").text, "New rule for Work")
        const name = find(dialog, "ruleName")
        verify(name.input.activeFocus, "one writes at once")
        compare(name.placeholder, "From Green Line Travel · move to Travel")
        keyClick("T")
        compare(h.editor.calls, ["writeName T"])
        const first = find(dialog, "test-0")
        verify(!first.stacked)
        compare(findChild(first, "lineWhat").text, "From")
        compare(findChild(first, "lineHow").text, "is")
        compare(findChild(first, "lineText").text, "Green Line Travel <booking@example.com>")
        compare(findChild(first, "lineText").input.cursorPosition, 0, "a long name shows its start")
        compare(findChild(find(dialog, "action-0"), "lineFolder").text, "Travel")
        compare(find(dialog, "ruleHowMany").text, "all of these")
        verify(find(dialog, "ruleRunsIcon").visible)
        verify(find(dialog, "ruleStops").visible)
        h.editor.canStop = false
        verify(!find(dialog, "ruleStops").visible)
    }

    function test_what_is_typed_keeps_the_keyboard() {
        const h = make("editor")
        const input = findChild(find(h.host.editorDialog, "test-1"), "lineText").input
        input.forceActiveFocus()
        input.cursorPosition = input.length
        keyClick("s")
        keyClick("x")
        verify(input.activeFocus)
        compare(input.text, "bookingsx")
        compare(h.editor.calls, ["writeText test 1 bookings", "writeText test 1 bookingsx"])
    }

    function test_lines_come_and_go_with_the_keyboard() {
        const h = make("editor")
        const dialog = h.host.editorDialog
        tabTo(find(dialog, "add-test"))
        keyClick(Qt.Key_Space)
        compare(h.editor.calls, ["addLine test"])
        verify(findChild(find(dialog, "test-2"), "lineWhat").activeFocus, "the new line has the keyboard")
        tabTo(findChild(find(dialog, "test-2"), "lineRemove"))
        keyClick(Qt.Key_Space)
        compare(h.editor.tests.length, 2)
        verify(findChild(find(dialog, "test-1"), "lineWhat").activeFocus)
        tabTo(findChild(find(dialog, "action-0"), "lineRemove"))
        keyClick(Qt.Key_Space)
        compare(h.editor.actions.length, 0)
        verify(find(dialog, "add-action").activeFocus)
    }

    function test_the_fields_of_a_line() {
        const h = make("editor")
        const line = find(h.host.editorDialog, "test-0")
        findChild(line, "lineWhat").chosen(2)
        findChild(line, "lineHow").chosen(1)
        compare(h.editor.calls, ["chooseWhat test 0 2", "chooseHow test 0 1"])
        h.editor.put("test", 0, { field: "choice", hows: ["is"], choices: ["Club", "Travel"], choice: 1 })
        const choice = findChild(line, "lineChoice")
        verify(choice.visible)
        verify(!findChild(line, "lineText").visible)
        compare(choice.text, "Travel")
        choice.chosen(0)
        compare(choice.text, "Club")
        h.editor.put("test", 0, { choice: -1, text: "Club, Travel" })
        compare(choice.text, "Club, Travel", "several, of a rule made elsewhere")
        h.editor.put("test", 0, { field: "none", hows: [] })
        verify(!choice.visible)
        verify(!findChild(line, "lineHow").visible)
    }

    function test_the_line_that_is_wrong_gets_the_keyboard_data() {
        return [
            { tag: "text", group: "test", line: 1, field: "lineText" },
            { tag: "folder", group: "action", line: 0, field: "lineFolder" }
        ]
    }

    function test_the_line_that_is_wrong_gets_the_keyboard(data) {
        const h = make("editor")
        const dialog = h.host.editorDialog
        const line = find(dialog, data.group + "-" + data.line)
        verify(!findChild(line, "lineMistake").visible)
        h.editor.put(data.group, data.line, { wrong: true, mistake: "Write what the subject has, or remove the line." })
        h.editor.refused()
        verify(findChild(line, "lineMistake").visible)
        const field = findChild(line, data.field)
        verify((field.input ?? field).activeFocus)
        // Wrong without words: the field alone is marked.
        h.editor.put(data.group, data.line, { mistake: "" })
        verify(!findChild(line, "lineMistake").visible)
        verify(field.invalid)
    }

    function test_nothing_is_done() {
        const h = make("editor")
        h.editor.actions = []
        h.editor.actionMistake = "Choose what happens with the message."
        h.editor.refused()
        verify(find(h.host.editorDialog, "ruleActionMistake").visible)
        verify(find(h.host.editorDialog, "add-action").activeFocus)
    }

    function test_the_way_back_to_the_server() {
        const h = make("editor")
        const dialog = h.host.editorDialog
        const notice = find(dialog, "ruleNotice")
        verify(!notice.visible)
        h.editor.notice = "Google can give only one label in a rule. So this one runs on this computer, while my-mail is running."
        h.editor.noticeAction = "Take one label away"
        h.editor.runsAtServer = false
        h.editor.runsText = "Runs on this computer, while my-mail is running."
        verify(notice.visible)
        verify(!find(dialog, "ruleRunsIcon").visible)
        notice.acted()
        compare(h.editor.calls, ["settle"])
    }

    function test_the_messages_that_are_there() {
        const h = make("editor")
        const dialog = h.host.editorDialog
        verify(!find(dialog, "ruleFound").visible)
        tabTo(find(dialog, "ruleAlso"))
        keyClick(Qt.Key_Space)
        tabTo(find(dialog, "ruleShowThem"))
        keyClick(Qt.Key_Space)
        compare(h.editor.calls, ["chooseAlso true", "showFound true"])
        verify(find(dialog, "ruleFound").visible)
        compare(find(dialog, "ruleFoundTitle").text, "Fitting now: 18 in the Inbox")
        compare(find(dialog, "ruleFoundMessage").Accessible.name, "Green Line Travel, Your booking 4711 to Oslo")
        compare(find(dialog, "ruleFoundMore").text, "and 14 more")
    }

    function test_saving_and_leaving() {
        const h = make("editor")
        const dialog = h.host.editorDialog
        keyClick(Qt.Key_S, Qt.ControlModifier)
        compare(h.editor.calls, ["save"])
        h.editor.canSave = false
        keyClick(Qt.Key_S, Qt.ControlModifier)
        compare(h.editor.calls, ["save"], "it is on its way")
        h.editor.page = ""
        h.editor.finished()
        tryVerify(() => !dialog.visible)
        compare(h.editor.calls, ["save"], "it is not thrown away")
        h.editor.show("editor")
        tryVerify(() => dialog.opened)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !dialog.visible)
        compare(h.editor.calls, ["save", "close"])
    }

    function test_the_short_form() {
        const h = make("like")
        const dialog = h.host.likeDialog
        compare(dialog.width, Theme.ruleLikeWidth)
        verify(find(dialog, "likeFolder").activeFocus)
        compare(find(dialog, "likeFrom").value, CheckMark.On)
        compare(find(dialog, "likeWord").value, CheckMark.Off)
        tabTo(find(dialog, "likeWord"))
        keyClick(Qt.Key_Space)
        compare(h.editor.calls, ["tick word true"])
        tabTo(find(dialog, "likeSave"))
        keyClick(Qt.Key_Space)
        compare(h.editor.calls, ["tick word true", "save"])
        h.editor.put("action", 0, { wrong: true, mistake: "Choose a folder." })
        h.editor.refused()
        verify(find(dialog, "likeMistake").visible)
        verify(find(dialog, "likeFolder").activeFocus)
        h.editor.wordText = ""
        verify(!find(dialog, "likeWord").visible)
    }

    function test_more_opens_the_whole_editor() {
        const h = make("like")
        const like = h.host.likeDialog
        tabTo(find(like, "likeMore"))
        keyClick(Qt.Key_Space)
        tryVerify(() => h.host.editorDialog.opened)
        tryVerify(() => !like.visible)
        compare(h.editor.calls, ["more"], "nothing is closed in the core")
        compare(h.editor.page, "editor")
        keyClick(Qt.Key_Escape)
        tryCompare(h.editor, "calls", ["more", "close"])
    }

    function test_a_folder_is_chosen_data() {
        return [
            { tag: "editor", page: "editor", field: "lineFolder" },
            { tag: "like", page: "like", field: "likeFolder" }
        ]
    }

    function test_a_folder_is_chosen(data) {
        const h = make(data.page)
        const dialog = data.page === "like" ? h.host.likeDialog : h.host.editorDialog
        const field = find(data.page === "like" ? dialog : { contentItem: find(dialog, "action-0") }, data.field)
        tabTo(field)
        keyClick(Qt.Key_Space)
        tryVerify(() => h.host.folders.visible)
        compare(h.editor.calls, ["chooseFolder 0"])
        compare(h.picker.calls[0], "open choose")
        keyClick(Qt.Key_Return)
        tryVerify(() => !h.host.folders.visible)
        verify(dialog.visible)
        tryVerify(() => field.activeFocus)
    }

    function test_the_question_before_the_first_change_data() {
        return [
            { tag: "Enter goes back", key: Qt.Key_Return, tab: false, answer: "answer false" },
            { tag: "Esc goes back", key: Qt.Key_Escape, tab: false, answer: "answer false" },
            { tag: "it is changed", key: Qt.Key_Space, tab: true, answer: "answer true" }
        ]
    }

    function test_the_question_before_the_first_change(data) {
        const h = make("")
        h.rules.warningAsked()
        const warning = h.host.warning
        tryVerify(() => warning.opened)
        compare(warning.width, Theme.rulesWarningWidth)
        verify(h.host.engaged)
        verify(find(warning, "warningCancel").activeFocus)
        if (data.tab)
            keyClick(Qt.Key_Tab)
        keyClick(data.key)
        tryVerify(() => !warning.visible)
        compare(h.rules.calls, [data.answer], "once")
    }

    // --- One pane at a time (§3.44) -------------------------------------------------------------------

    function resize(width: int) {
        const window = testCase.Window.window
        window.width = width
        tryCompare(window.contentItem, "width", width)
        waitForRendering(testCase)
        wait(20)
    }

    function makeNarrow(page: string): var {
        resize(500)
        const h = make("")
        if (page.length > 0)
            h.editor.show(page)
        return h
    }

    function test_a_narrow_window() {
        const h = makeNarrow("editor")
        const dialog = h.host.editorDialog
        tryVerify(() => dialog.opened)
        compare(dialog.width, 500 - 2 * Theme.dialogMarginNarrow)
        const line = find(dialog, "test-0")
        verify(line.stacked, "a condition takes two lines")
        const words = findChild(line, "lineText")
        verify(words.y >= findChild(line, "lineWhat").height && words.width > 200)
        verify(!find(dialog, "action-0").stacked, "there is room for a folder")
        for (const name of ["lineWhat", "lineHow", "lineText", "lineRemove"]) {
            const part = findChild(line, name)
            verify(part.x + part.width <= line.width, name)
        }
        resize(1000)
        compare(dialog.width, Theme.ruleDialogWidth)
        verify(!line.stacked)
    }

    // The text scrolls, the buttons stay in sight.
    function test_the_buttons_stay_in_the_smallest_window() {
        const h = makeNarrow("editor")
        h.height = 560
        const window = testCase.Window.window
        window.height = 560
        tryCompare(window.contentItem, "height", 560)
        const dialog = h.host.editorDialog
        tryVerify(() => dialog.opened)
        const page = find(dialog, "rulePage")
        verify(page.contentHeight > page.height)
        const save = find(dialog, "ruleSave")
        const seen = item => {
            const at = item.mapToItem(null, 0, 0)
            return at.y >= Theme.dialogMarginNarrow && at.y + item.height <= 560 - Theme.dialogMarginNarrow
                && at.x + item.width <= 500 - Theme.dialogMarginNarrow
        }
        verify(seen(save) && seen(find(dialog, "ruleRuns")))
        tabTo(find(dialog, "ruleAlso"))
        tryVerify(() => seen(find(dialog, "ruleAlso")), 1000, "the keyboard brings it on screen")
        verify(seen(save))
        // The keys scroll from the buttons under it, too.
        find(dialog, "ruleCancel").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Home)
        compare(page.contentY, 0)
        keyClick(Qt.Key_End)
        compare(page.contentY, page.contentHeight - page.height)
    }

    function test_what_is_open_stays_in_every_width_data() {
        return [
            { tag: "editor", open: h => h.editor.show("editor"), popup: h => h.host.editorDialog },
            { tag: "like", open: h => h.editor.show("like"), popup: h => h.host.likeDialog },
            { tag: "question", open: h => h.rules.warningAsked(), popup: h => h.host.warning },
            { tag: "folder, editor", page: "editor", field: "lineFolder", popup: h => h.host.folders },
            { tag: "folder, like", page: "like", field: "likeFolder", popup: h => h.host.folders }
        ]
    }

    function test_what_is_open_stays_in_every_width(data) {
        const h = make(data.page ?? "")
        const under = data.page === "like" ? h.host.likeDialog : h.host.editorDialog
        let field = null
        if (data.page) {
            // Each line has one, seen or not.
            field = find(data.page === "like" ? under : { contentItem: find(under, "action-0") }, data.field)
            tabTo(field)
            keyClick(Qt.Key_Space)
        } else {
            data.open(h)
        }
        const popup = data.popup(h)
        tryVerify(() => popup.opened)
        const window = testCase.Window.window
        const at = window.activeFocusItem
        if (data.tag === "editor")
            keyClick(Qt.Key_X)
        for (const width of [500, 1000, 500]) {
            resize(width)
            verify(popup.opened && window.activeFocusItem === at, "it has the keyboard")
            verify(!data.page || under.opened)
            const place = popup.contentItem.mapToItem(null, 0, 0)
            verify(place.x >= 0 && place.x + popup.contentItem.width <= width, "it is in the window")
        }
        if (data.tag === "editor")
            compare(at.text, "x", "what was typed stays")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !popup.visible)
        if (data.page) {
            verify(under.opened)
            tryVerify(() => field.activeFocus)
        }
    }
}
