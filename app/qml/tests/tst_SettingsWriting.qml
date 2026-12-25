import QtQuick
import QtTest
import MyMail
import "mock" as Core
import "mock/singletons" as Singletons

// Settings → Writing (DESIGN §3.9): signatures, where they go, and undo send (ARCHITECTURE §9.7).
TestCase {
    id: testCase

    name: "SettingsWriting"
    width: 700
    height: 700
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        Item {
            property alias writing: writing
            property alias page: page

            width: 640
            height: 500

            Core.Writing { id: writing }
            SettingsWriting {
                id: page

                anchors.fill: parent
                writing: writing
            }
        }
    }

    function init() {
        Editor.calls = []
        Editor.texts = []
        Editor.held = "text"
    }

    function cleanup() {
        Session.reset()
    }

    function make(): var {
        const host = createTemporaryObject(hostComponent, testCase)
        verify(waitForPolish(testCase.Window.window))
        return host
    }

    function test_the_pictures_are_asked_for_once_there_is_an_editor() {
        const host = make()
        compare(host.writing.calls, ["open"])
    }

    function part(owner: var, name: string): var {
        const found = findChild(owner, name)
        verify(found, name)
        return found
    }

    function test_choosing_a_signature_keeps_what_was_written() {
        const host = make()
        host.page.editor.forceActiveFocus()
        keyClick("x")
        verify(host.page.editor.dirty)
        const names = part(host.page, "signatureNames")
        names.forceActiveFocus(Qt.TabFocusReason)
        verify(host.writing.calls[1].startsWith("setHtml"))
        keyClick(Qt.Key_Down)
        compare(host.writing.current, 1)
        verify(Editor.calls.includes("load Short"))
        keyClick(Qt.Key_Down)
        compare(host.writing.current, 1)
        mouseClick(part(host.page, "signatureName0"))
        compare(host.writing.current, 0)
        compare(host.writing.calls.filter(call => call.startsWith("setHtml")).length, 1)
    }

    function test_a_signature_that_is_not_whole_says_so() {
        const host = make()
        const bar = part(host.page, "signatureMissing")
        const box = part(host.page, "signatureBox")
        const editor = host.page.editor
        const top = () => editor.mapToItem(box, 0, 0).y
        const alone = top()
        const [tall, room] = [box.height, editor.height]
        verify(!bar.visible)
        host.writing.textMissing = "This text is too long to show in full here, so a part of it is missing."
        tryVerify(() => bar.visible && top() > alone)
        verify(bar.mapToItem(box, 0, bar.height).y <= top(), "over the text, not on it")
        compare(editor.height, room, "the text keeps its room")
        compare(bar.Accessible.name, host.writing.textMissing)
        verify(!editor.readOnly, "it can be changed")
        // In a narrow dialog the list stands over the editor.
        host.width = 380
        tryVerify(() => bar.mapToItem(box, bar.width, 0).x <= box.width && bar.mapToItem(box, 0, bar.height).y <= top())
        host.width = 640
        host.writing.textMissing = ""
        tryVerify(() => top() === alone && box.height === tall, 5000, "it goes back")
    }

    function test_without_signatures_nothing_is_missing() {
        const host = make()
        host.writing.textMissing = "This text is too long to show in full here, so a part of it is missing."
        host.writing.signatureNames = []
        tryCompare(part(host.page, "signatureMissing"), "visible", false)
    }

    function test_pasted_words_that_stand_for_more_are_told() {
        const host = make()
        Editor.held = "part"
        host.page.editor.pasteFrom(false, false)
        verify(host.writing.calls.includes("pastedInPart"))
    }

    function test_the_menu_of_the_name_does_not_end_naming() {
        const host = make()
        const name = part(host.page, "signatureNameField")
        name.forceActiveFocus()
        name.selectAll()
        keyClick(Qt.Key_D)
        keyClick(Qt.Key_Menu)
        const menu = part(name, "fieldPointer").parent.menu
        tryCompare(menu, "opened", true)
        compare(host.writing.signatureNames[0], "Work")
        keyClick(Qt.Key_Escape)
        tryCompare(name, "activeFocus", true)
        keyClick(Qt.Key_Return)
        compare(host.writing.signatureNames[0], "d")
    }

    function test_a_signature_is_named_added_and_deleted() {
        const host = make()
        const name = part(host.page, "signatureNameField")
        compare(name.text, "Work")
        name.forceActiveFocus()
        name.selectAll()
        for (const letter of "Desk")
            keyClick(letter)
        keyClick(Qt.Key_Return)
        compare(host.writing.signatureNames[0], "Desk")
        mouseClick(part(host.page, "addSignature"))
        compare(host.writing.current, 2)
        verify(name.activeFocus)
        compare(name.text, "New signature")
        tryCompare(name, "selectedText", "New signature")
        for (let step = 0; step < 3; ++step)
            mouseClick(part(host.page, "deleteSignature"))
        compare(host.writing.signatureNames.length, 0)
        verify(part(host.page, "noSignatures").visible)
        verify(!part(host.page, "signatureBox").visible)
        verify(!part(host.page, "signatureChoices").visible)
        verify(waitForPolish(testCase.Window.window))
        mouseClick(part(host.page, "addFirstSignature"))
        compare(host.writing.signatureNames.length, 1)
    }

    function test_which_goes_where() {
        const host = make()
        const button = part(host.page, "replyChoice0")
        compare(button.text, "Short")
        compare(part(host.page, "newChoice1").text, "No signature")
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        const menu = part(button, "dropDownMenu")
        tryCompare(menu, "opened", true)
        verify(menu.itemAt(1).marked)
        keyClick(Qt.Key_End)
        menu.itemAt(2).triggered()
        verify(host.writing.calls.includes("choose 0 true -1"))
        compare(button.text, "No signature")
    }

    function test_undo_send() {
        const host = make()
        const times = part(host.page, "undoTimes")
        times.forceActiveFocus(Qt.TabFocusReason)
        // The focus brings it into sight.
        verify(times.mapToItem(host.page, 0, times.height).y <= host.page.height)
        keyClick(Qt.Key_Right)
        compare(host.writing.undoTime, 3)
        keyClick(Qt.Key_Home)
        compare(host.writing.undoTime, 0)
    }

    function test_pictures_come_from_the_core() {
        const host = make()
        host.page.editor.forceActiveFocus()
        Editor.held = "picture"
        keyClick(Qt.Key_V, Qt.ControlModifier)
        verify(host.writing.calls.includes("takeClipboard false"))
        host.writing.pictureReady("image://compose/a", "", true)
        verify(Editor.calls.includes("insertPicture 0 image://compose/a"))
    }

    function test_what_was_written_is_kept_when_the_page_goes() {
        const host = make()
        const writing = host.writing
        host.page.editor.forceActiveFocus()
        keyClick("x")
        host.page.keep()
        verify(writing.calls.some(call => call.startsWith("setHtml")))
        verify(!host.page.editor.dirty)
    }

    // --- One pane at a time (§3.44): the signatures, then the one that is edited -----------------------------

    function makeNarrow(): var {
        const host = make()
        host.width = 420
        host.page.narrow = true
        waitForRendering(host)
        return host
    }

    function test_narrow_a_list_and_then_the_one_that_is_edited_data() {
        return [{ tag: "Enter", open: (host, names) => { names.forceActiveFocus(Qt.TabFocusReason); keyClick(Qt.Key_Return) } },
                { tag: "Space", open: (host, names) => { names.forceActiveFocus(Qt.TabFocusReason); keyClick(Qt.Key_Space) } },
                { tag: "a click", open: (host, names) => mouseClick(part(host.page, "signatureName0")) }]
    }

    function test_narrow_a_list_and_then_the_one_that_is_edited(data) {
        const host = makeNarrow()
        const names = part(host.page, "signatureNames")
        verify(names.visible && !part(host.page, "signatureNameField").visible)
        compare(part(host.page, "signatureName0").height, Theme.controlLg)
        verify(part(host.page, "signatureChoices").visible)
        data.open(host, names)
        tryVerify(() => host.page.editor.activeFocus)
        verify(host.page.editing && !names.visible)
        verify(!part(host.page, "signatureChoices").visible, "in the page's place")
        keyClick("x")
        verify(host.page.leaveEditor(Qt.TabFocusReason))
        verify(names.visible && names.activeFocus && !host.page.editing)
        verify(host.writing.calls.some(call => call.startsWith("setHtml")), "what was written is kept")
        verify(!host.page.leaveEditor(Qt.TabFocusReason))
    }

    function test_narrow_adding_and_deleting() {
        const host = makeNarrow()
        const names = part(host.page, "signatureNames")
        mouseClick(part(host.page, "addSignature"))
        const name = part(host.page, "signatureNameField")
        tryVerify(() => name.activeFocus)
        verify(host.page.editing)
        waitForRendering(host)
        mouseClick(part(host.page, "deleteSignature"))
        verify(!host.page.editing && names.activeFocus)
        compare(host.writing.signatureNames, ["Work", "Short"])
        // The last one goes: there is only the way to make one.
        for (const left of [1, 0]) {
            names.forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Return)
            tryVerify(() => host.page.editing)
            const remove = part(host.page, "deleteSignature")
            remove.forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Space)
            compare(host.writing.signatureNames.length, left)
        }
        verify(!host.page.editing)
        verify(part(host.page, "noSignatures").visible)
        tryVerify(() => part(host.page, "addFirstSignature").activeFocus)
    }

    // As in a window of 800 x 560 with the largest text: nothing lies over anything else, or is cut.
    function test_large_text_puts_things_below_each_other() {
        const host = make()
        verify(!part(host.page, "signatureBox").stacked)
        compare(part(host.page, "signatureBox").height, 2 * Theme.headerHeight + Theme.signatureBoxHeight)
        Session.textScale = 1.5
        host.width = 440
        waitForRendering(host)
        const box = part(host.page, "signatureBox")
        verify(box.stacked)
        const place = (name) => {
            const item = part(host.page, name)
            const at = item.mapToItem(box, 0, 0)
            verify(at.x >= 0 && at.x + item.width <= box.width, name + " is inside, " + at.x + " + " + item.width + " of " + box.width)
            return { top: at.y, bottom: at.y + item.height, width: item.width }
        }
        const add = place("addSignature")
        const name = place("signatureNameField")
        const bold = place("formatBold")
        const more = place("formatMore")
        verify(place("signatureNames").bottom <= add.top)
        verify(add.bottom <= name.top)
        verify(name.width > Theme.scaled(120), "a name has room: " + name.width)
        verify(name.bottom <= bold.top)
        verify(more.bottom <= part(host.page, "signatureEditor").mapToItem(box, 0, 0).y)
        const table = part(host.page, "signatureChoices")
        const one = part(host.page, "newChoice0")
        const other = part(host.page, "replyChoice0")
        const end = one.mapToItem(table, 0, one.height).y
        const next = other.mapToItem(table, 0, 0).y
        verify(end <= next, end + " and " + next)
        verify(one.width >= 200, one.width)
    }
}
