import QtQuick
import QtTest
import MyMail
import "mock" as Core
import "mock/singletons" as Singletons

// Writing a mail (DESIGN §3.2), in its window and in the reading pane, and what it asks the core for
// (ARCHITECTURE §9.7). What the formatting does to the text is C++ (`tests/editor.rs`).
TestCase {
    id: testCase

    name: "Compose"
    width: 1000
    height: 760
    visible: true
    when: windowShown

    Component {
        id: partsComponent

        ComposeParts {
            draft: Core.Draft {}
            to: Core.Recipients { field: "to" }
            cc: Core.Recipients { field: "cc" }
            bcc: Core.Recipients { field: "bcc" }
            suggestions: Core.Suggestions {}
            chipPeople: Core.ChipPeople {}
            files: Core.DraftFiles {}
        }
    }

    Component {
        id: viewComponent

        ComposeView {
            parts: null
        }
    }

    Component {
        id: inlineComponent

        ComposeInline {
            parts: null
            width: 640
        }
    }

    Component {
        id: windowComponent

        ComposeWindow {
            parts: null
            visible: true
        }
    }

    Component {
        id: windowsComponent

        ComposeWindows {}
    }

    Component {
        id: composeComponent

        Core.Compose {}
    }

    function init() {
        // A test before may have had a window of its own.
        testCase.Window.window.requestActivate()
        tryVerify(() => testCase.Window.window.active)
        Editor.calls = []
        Editor.texts = []
        Editor.on = []
        Editor.ink = ""
        Editor.target = ""
        Editor.targetRange = []
        Editor.pictureOn = -1
        Editor.held = "text"
        Editor.address = ""
        Editor.emptyLine = false
    }

    Component { id: notesComponent; Core.DraftNotes {} }

    function makeParts(names: var): ComposeParts {
        // The view that takes them keeps them alive, as in the application.
        const parts = partsComponent.createObject(null) as ComposeParts
        parts.to.fill(names ?? [])
        parts.suggestions.into = parts.to
        return parts
    }

    function make(names: var, changes: var): ComposeView {
        const parts = makeParts(names)
        const view = createTemporaryObject(viewComponent, testCase,
                                           Object.assign({ parts: parts, width: 1000, height: 716 }, changes ?? {}))
        verify(view)
        view.focusStart()
        wait(0)
        return view
    }

    function part(owner: var, name: string): var {
        const found = findChild(owner, name)
        verify(found, name)
        return found
    }

    function focusName(): string {
        const item = testCase.Window.window.activeFocusItem
        return item ? item.objectName : ""
    }

    // The second press of a quick pair, with either key, does nothing on a button that was just given the keyboard; afterwards a press counts.
    function pressTooSoon(button: var) {
        verify(button.activeFocus)
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        rest(button)
    }
    function rest(button: var) {
        wait(button.hold.gap + 20)
    }

    function type(words: string) {
        for (const letter of words)
            keyClick(letter)
    }

    // --- The fields -------------------------------------------------------------------------------

    function test_a_new_mail_starts_at_to_and_an_answer_at_the_text() {
        make([])
        compare(focusName(), "toInput")
        make(["Tom Becker <tom.becker@example.com>"])
        compare(focusName(), "bodyArea")
    }

    function test_tab_goes_from_to_to_the_text_and_on() {
        const view = make([])
        for (const name of ["subjectInput", "bodyArea", "signatureArea", "formatBold"]) {
            keyClick(Qt.Key_Tab)
            compare(focusName(), name)
        }
        keyClick(Qt.Key_Tab)
        verify(view.activeFocus)
        for (let step = 0; step < 3; ++step)
            keyClick(Qt.Key_Tab, Qt.ShiftModifier)
        compare(focusName(), "bodyArea")
        keyClick(Qt.Key_Tab, Qt.ShiftModifier)
        compare(focusName(), "subjectInput")
    }

    function test_what_is_typed_becomes_chips_data() {
        return [{ tag: "comma", key: "," }, { tag: "semicolon", key: ";" }, { tag: "enter", key: Qt.Key_Return },
                { tag: "tab", key: Qt.Key_Tab }]
    }

    function test_what_is_typed_becomes_chips(data) {
        const view = make([])
        type("a@example.com")
        keyClick(data.key)
        compare(view.parts.to.count, 1)
        compare(part(view, "toInput").text, "")
        // The first Tab makes the chip and stays, as Enter does.
        compare(focusName(), "toInput")
    }

    function test_leaving_the_field_keeps_what_was_typed() {
        const view = make([])
        type("mara@")
        part(view, "subjectInput").forceActiveFocus()
        compare(view.parts.to.count, 1)
        verify(view.parts.to.get(0).invalid)
        const chip = part(view, "toChip0")
        compare(chip.background.border.width, Theme.borderWidth)
        verify(chip.Accessible.name.includes("isn't a valid address"))
    }

    function test_suggestions_are_chosen_with_the_keyboard() {
        const view = make([])
        type("pri")
        const popup = part(view, "completion")
        tryCompare(popup, "opened", true)
        compare(view.parts.suggestions.count, 2)
        compare(popup.marked, 0)
        keyClick(Qt.Key_Down)
        compare(popup.marked, 1)
        keyClick(Qt.Key_Down)
        compare(popup.marked, 1)
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Return)
        compare(view.parts.to.get(0).name, "Priya Nair")
        compare(part(view, "toInput").text, "")
        tryCompare(popup, "visible", false)
    }

    // The focus stays in the field, so whom Enter would take is said.
    function test_the_suggestion_that_enter_takes_is_said() {
        const view = make([])
        const popup = part(view, "completion")
        const said = []
        popup.announced.connect(text => said.push(text))
        type("pri")
        tryCompare(popup, "opened", true)
        tryVerify(() => said.length > 0)
        verify(said[said.length - 1].startsWith("Priya Nair, "))
        const before = said.length
        keyClick(Qt.Key_Down)
        tryVerify(() => said.length === before + 1)
        verify(said[before].startsWith("Priyanka Desai, "))
        // At the end it is still the same one.
        keyClick(Qt.Key_Down)
        wait(20)
        compare(said.length, before + 1)
    }

    // A group is one chip among those of the mail, with a menu of its own; the directory's line is taken by nobody but the user.
    function test_a_group_is_taken_and_its_people_open_in_the_window() {
        const view = make([])
        view.parts.suggestions.answer = [
            { name: "Platform team", address: "Group · 11 people · Work", kind: "group" },
            { name: "Search Example Ltd for “pl”", kind: "ask-directory" }]
        type("pl")
        tryCompare(part(view, "completion"), "opened", true)
        keyClick(Qt.Key_Return)
        compare(view.parts.to.count, 1)
        const chip = part(view, "toChip0")
        verify(chip.isGroup)
        chip.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const menu = part(view, "groupChipMenu")
        tryCompare(menu, "opened", true)
        keyClick(Qt.Key_Escape)
        tryCompare(menu, "visible", false)
        tryCompare(chip, "activeFocus", true)
    }

    function test_escape_closes_the_suggestions_and_keeps_the_words() {
        const view = make([])
        type("pri")
        tryCompare(part(view, "completion"), "opened", true)
        keyClick(Qt.Key_Escape)
        compare(view.parts.suggestions.count, 0)
        compare(part(view, "toInput").text, "pri")
    }

    function test_a_suggestion_is_clicked() {
        const view = make([])
        type("pri")
        tryCompare(part(view, "completion"), "opened", true)
        mouseClick(part(part(view, "completion").contentItem, "suggestion1"))
        compare(view.parts.to.count, 1)
        compare(view.parts.to.get(0).name, "Priyanka Desai")
        compare(focusName(), "toInput")
    }

    function test_chips_by_keyboard() {
        const view = make(["a@example.com", "b@example.com", "c@example.com"])
        part(view, "toInput").forceActiveFocus()
        keyClick(Qt.Key_Backspace)
        compare(focusName(), "toChip2")
        compare(view.parts.to.count, 3)
        keyClick(Qt.Key_Backspace)
        compare(view.parts.to.count, 2)
        tryVerify(() => focusName() === "toInput")
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Left)
        compare(focusName(), "toChip0")
        keyClick(Qt.Key_Right)
        compare(focusName(), "toChip1")
        // Enter takes it back as text.
        keyClick(Qt.Key_Return)
        compare(part(view, "toInput").text, "b@example.com")
        compare(part(view, "toInput").selectedText, "b@example.com")
        compare(view.parts.to.count, 1)
    }

    // Whose address a name stands for is there without a pointer.
    function test_a_chip_says_its_address_by_keyboard() {
        const view = make(["Mara Lindqvist <mara@example.com>"])
        part(view, "toInput").forceActiveFocus()
        keyClick(Qt.Key_Left)
        const chip = part(view, "toChip0")
        verify(chip.activeFocus)
        const tip = part(chip, "chipToolTip")
        tryCompare(tip, "opened", true)
        compare(tip.text, "mara@example.com")
        keyClick(Qt.Key_Right)
        tryCompare(tip, "visible", false)
    }

    function test_typing_on_a_chip_goes_to_the_field() {
        const view = make(["a@example.com"])
        part(view, "toInput").forceActiveFocus()
        keyClick(Qt.Key_Left)
        keyClick("x")
        compare(focusName(), "toInput")
        compare(part(view, "toInput").text, "x")
        compare(view.parts.to.count, 1)
    }

    function test_a_chip_is_removed_with_its_button_and_edited_with_a_double_click() {
        const view = make(["a@example.com", "b@example.com"])
        verify(waitForPolish(testCase.Window.window))
        // The circle is 16, what can be pressed is 24 around it.
        const cross = part(part(view, "toChip0"), "chipRemove")
        compare(cross.width, 24)
        compare(cross.background.width, 16)
        compare(cross.iconSize, 8)
        verify(Qt.colorEqual(cross.background.color, Theme.titleButton))
        compare(cross.background.radius, 8)
        mouseClick(cross, 1, 12)
        compare(view.parts.to.count, 1)
        tryVerify(() => view.toField.chipAt(0).name === "b@example.com")
        wait(600)
        mouseDoubleClickSequence(view.toField.chipAt(0), 20, 10)
        compare(part(view, "toInput").text, "b@example.com")
    }

    function test_many_people_take_three_lines_until_they_are_edited() {
        const names = []
        for (let at = 0; at < 40; ++at)
            names.push("somebody.number" + at + "@example.com")
        const view = make(names)
        const list = part(part(view, "toField"), "recipientChips")
        tryCompare(list, "lines", 3)
        const more = part(view, "moreRecipients")
        verify(more.visible)
        compare(more.text, view.toField.hiddenCount + " more")
        verify(more.x + more.width <= list.width)
        verify(!part(view, "toChip39").visible)
        mouseClick(more)
        tryVerify(() => part(view, "toChip39").visible)
        verify(list.lines > 3)
        // Half of the window stays the text's, and the field in use is in sight.
        verify(view.text.height > 150)
    }

    function test_cc_and_bcc_show_with_their_buttons_and_keys() {
        const view = make([])
        verify(!part(view, "ccField").visible)
        mouseClick(part(view, "showCc"))
        compare(focusName(), "ccInput")
        verify(!part(view, "showCc").visible)
        verify(part(view, "showBcc").visible)
        keyClick(Qt.Key_B, Qt.ControlModifier | Qt.ShiftModifier)
        compare(focusName(), "bccInput")
        compare(view.draft.calls.filter(call => call.startsWith("showField")), ["showField cc", "showField bcc"])
    }

    function test_the_subject_is_the_cores_and_enter_goes_to_the_text() {
        const view = make([])
        part(view, "subjectInput").forceActiveFocus()
        type("Hi")
        compare(view.draft.subject, "Hi")
        keyClick(Qt.Key_Return)
        compare(focusName(), "bodyArea")
    }

    function test_from_and_the_signature() {
        const view = make([])
        const account = part(view, "accountButton")
        compare(account.text, "Work · Microsoft 365")
        account.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        const accounts = part(account, "accountMenu")
        tryCompare(accounts, "opened", true)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        compare(view.draft.account, 1)
        tryCompare(accounts, "visible", false)
        mouseClick(part(view, "signatureButton"))
        const signatures = part(view, "signatureMenu")
        tryCompare(signatures, "opened", true)
        compare(signatures.count, 5)
        signatures.itemAt(2).triggered()
        compare(view.draft.signature, -1)
        verify(!part(view, "signatureArea").visible)
        compare(part(view, "signatureButton").text, "None")
        // One account: nothing to choose.
        view.draft.account = 0
        view.draft.accountNames = ["Work · Microsoft 365"]
        verify(!account.visible)
        verify(part(view, "accountText").visible)
    }

    // --- The text ----------------------------------------------------------------------------------

    function test_the_text_is_handed_over_when_the_core_asks() {
        const view = make(["a@example.com"])
        compare(Editor.calls.filter(call => call.startsWith("load")).length, 3)
        type("x")
        verify(view.draft.calls.includes("edited body"))
        view.draft.calls = []
        view.draft.contentWanted()
        verify(view.draft.calls[0].startsWith("setContent"))
        // What the core puts in is no edit.
        view.draft.calls = []
        view.draft.bodyHtml = "<p>new</p>"
        view.draft.contentReplaced("body")
        verify(Editor.calls.includes("load <p>new</p>"))
        verify(!view.draft.calls.includes("edited body"))
    }

    // The last text is taken when the mail goes, and no key after it.
    function test_a_mail_that_goes_takes_nothing_more() {
        const view = make([])
        const field = view.toField.input
        view.focusSubject()
        type("Plan")
        field.forceActiveFocus()
        type("tom@example.com")
        view.draft.calls = []
        view.draft.held = true
        compare(field.text, "")
        compare(view.toField.recipients.count, 1)
        verify(view.draft.calls.some(call => call.startsWith("setContent")))
        type("x")
        compare(field.text, "")
        view.focusSubject()
        type("x")
        compare(view.draft.subject, "Plan")
        view.text.focusText(Qt.TabFocusReason)
        const before = view.text.bodyArea.length
        type("x")
        compare(view.text.bodyArea.length, before)
        // It stays after all.
        view.draft.held = false
        type("x")
        compare(view.text.bodyArea.length, before + 1)
    }

    function test_formatting_keys_data() {
        const both = Qt.ControlModifier | Qt.ShiftModifier
        return [
            { tag: "bold", key: Qt.Key_B, modifiers: Qt.ControlModifier, call: "toggle bold" },
            { tag: "italic", key: Qt.Key_I, modifiers: Qt.ControlModifier, call: "toggle italic" },
            { tag: "underline", key: Qt.Key_U, modifiers: Qt.ControlModifier, call: "toggle underline" },
            { tag: "bulleted", key: Qt.Key_8, modifiers: both, call: "toggle bulleted" },
            { tag: "bulleted, Outlook", key: Qt.Key_L, modifiers: both, call: "toggle bulleted" },
            { tag: "numbered", key: Qt.Key_7, modifiers: both, call: "toggle numbered" },
            { tag: "quote", key: Qt.Key_9, modifiers: both, call: "toggle quote" },
            { tag: "clear", key: Qt.Key_Backslash, modifiers: Qt.ControlModifier, call: "clearFormat" },
            { tag: "paste", key: Qt.Key_V, modifiers: Qt.ControlModifier, call: "paste false false" },
            { tag: "paste plain", key: Qt.Key_V, modifiers: both, call: "paste false true" }]
    }

    function test_formatting_keys(data) {
        make(["a@example.com"])
        Editor.calls = []
        keyClick(data.key, data.modifiers)
        compare(Editor.calls, [data.call])
    }

    function test_the_bar_shows_what_is_on_and_keeps_the_focus_in_the_text() {
        const view = make(["a@example.com"])
        const bold = part(view, "formatBold")
        verify(!bold.on)
        mouseClick(bold)
        verify(bold.on)
        verify(bold.Accessible.checked)
        compare(focusName(), "bodyArea")
        mouseClick(bold)
        verify(!bold.on)
    }

    function test_copy_and_cut_go_through_the_core() {
        const view = make(["a@example.com"])
        type("word")
        keyClick(Qt.Key_A, Qt.ControlModifier)
        Editor.calls = []
        keyClick(Qt.Key_C, Qt.ControlModifier)
        compare(Editor.calls, ["copy 0 4"])
        keyClick(Qt.Key_X, Qt.ControlModifier)
        compare(view.text.bodyArea.length, 0)
        // Nothing selected, nothing copied.
        Editor.calls = []
        keyClick(Qt.Key_C, Qt.ControlModifier)
        compare(Editor.calls, [])
    }

    function test_a_middle_click_pastes_the_selection_through_the_core() {
        const view = make(["a@example.com"])
        Editor.calls = []
        mouseClick(view.text.bodyArea, 5, 5, Qt.MiddleButton)
        compare(Editor.calls.filter(call => call.startsWith("paste")), ["paste true false"])
    }

    function test_pictures_and_files_on_the_clipboard_are_the_drafts_data() {
        return [{ tag: "picture" }, { tag: "files" }]
    }

    function test_pictures_and_files_on_the_clipboard_are_the_drafts(data) {
        const view = make(["a@example.com"])
        Editor.held = data.tag
        keyClick(Qt.Key_V, Qt.ControlModifier)
        verify(view.draft.calls.includes("takeClipboard false"))
        view.draft.pictureReady("image://compose/a", "", true)
        verify(Editor.calls.includes("insertPicture 0 image://compose/a"))
    }

    function test_the_colours_by_keyboard() {
        const view = make(["a@example.com"])
        const button = part(view, "formatColour")
        mouseClick(button)
        const picker = part(view, "colourPicker")
        tryCompare(picker, "opened", true)
        compare(focusName(), "colourAutomatic")
        keyClick(Qt.Key_Up)
        compare(focusName(), "colour5")
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Up)
        compare(focusName(), "colour1")
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        tryCompare(picker, "visible", false)
        compare(Editor.ink, Theme.inkRed.toString())
        compare(focusName(), "bodyArea")
        // It is the colour that is sent; what shows is the shade that reads on this theme.
        for (const dark of [true, false]) {
            Session.dark = dark
            compare(part(view, "colourSwatch").color, Theme.inkRedShown)
        }
        compare(Editor.ink, Theme.inkRed.toString())
        // Automatic takes the colour away.
        mouseClick(button)
        tryCompare(picker, "opened", true)
        compare(focusName(), "colour2")
        mouseClick(part(picker, "colourAutomatic"))
        compare(Editor.ink, "")
    }

    // The keys are on the colour from the start, not from the end of the fade, and stay where they went.
    function test_a_key_while_the_colours_open() {
        const view = make(["a@example.com"])
        mouseClick(part(view, "formatColour"))
        const picker = part(view, "colourPicker")
        verify(picker.visible && !picker.opened, "it still fades in")
        compare(focusName(), "colourAutomatic")
        keyClick(Qt.Key_Up)
        compare(focusName(), "colour5")
        tryCompare(picker, "opened", true)
        compare(focusName(), "colour5")
        // Taken in the middle of the next fade.
        keyClick(Qt.Key_Escape)
        tryCompare(picker, "visible", false)
        mouseClick(part(view, "formatColour"))
        verify(!picker.opened)
        keyClick(Qt.Key_Up)
        keyClick(Qt.Key_Return)
        tryCompare(picker, "visible", false)
        compare(Editor.ink, Theme.inkGreen.toString())
        compare(focusName(), "bodyArea")
    }

    function test_a_link_is_put_in() {
        const view = make(["a@example.com"])
        type("see")
        keyClick(Qt.Key_A, Qt.ControlModifier)
        Editor.address = "https://example.com/plan"
        keyClick(Qt.Key_K, Qt.ControlModifier)
        const panel = part(view, "linkPanel")
        tryCompare(panel, "opened", true)
        const address = part(panel, "linkTarget")
        compare(part(panel, "linkWords").text, "see")
        compare(address.text, "https://example.com/plan")
        verify(address.input.activeFocus)
        // What is no address stays in the panel and says so.
        address.text = "nothing"
        keyClick(Qt.Key_Return)
        verify(panel.opened)
        verify(address.invalid)
        address.text = "example.com"
        verify(!address.invalid)
        keyClick(Qt.Key_Return)
        verify(Editor.calls.includes("setLink 0 3 see example.com"))
        tryCompare(panel, "visible", false)
        compare(focusName(), "bodyArea")
    }

    function test_the_link_bar() {
        const view = make(["a@example.com"])
        type("see")
        Editor.target = "https://example.com/plan"
        Editor.targetRange = [0, 3]
        view.text.bodyArea.refresh()
        const bar = part(view, "linkBar")
        verify(bar.visible)
        compare(part(bar, "linkAddress").text, "example.com/plan")
        mouseClick(part(bar, "linkAddress"))
        verify(view.draft.calls.includes("openLink https://example.com/plan"))
        mouseClick(part(bar, "linkCopy"))
        verify(Editor.calls.includes("copyLink https://example.com/plan"))
        mouseClick(part(bar, "linkEdit"))
        const panel = part(view, "linkPanel")
        tryCompare(panel, "opened", true)
        compare(panel.title, "Edit the link")
        compare(part(panel, "linkTarget").text, "https://example.com/plan")
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        mouseClick(part(bar, "linkRemove"))
        verify(!bar.visible)
    }

    // A link that came with a quote can name another place than it leads to: the bar shows where before it opens.
    function test_a_link_is_shown_before_it_opens() {
        const view = make(["a@example.com"])
        const area = view.text.bodyArea
        area.text = "<a href=\"https://example.com/plan\">https://example.org</a> and more"
        area.cursorPosition = area.length
        area.refresh()
        compare(area.link, "")
        Editor.target = "https://example.com/plan"
        Editor.targetRange = [0, 19]
        const place = area.positionToRectangle(5)
        const opened = () => view.draft.calls.includes("openLink https://example.com/plan")
        mouseClick(area, place.x, place.y + place.height / 2, Qt.LeftButton, Qt.ControlModifier)
        verify(!opened())
        verify(area.cursorPosition < 19)
        tryCompare(part(view, "linkBar"), "visible", true)
        mouseClick(area, place.x, place.y + place.height / 2, Qt.LeftButton, Qt.ControlModifier)
        verify(opened())
    }

    // What the bar does with the pointer: a link without an address is none.
    function test_a_link_is_removed_with_the_keyboard() {
        const view = make(["a@example.com"])
        type("see")
        Editor.target = "https://example.com/plan"
        Editor.targetRange = [0, 3]
        view.text.bodyArea.refresh()
        keyClick(Qt.Key_K, Qt.ControlModifier)
        const panel = part(view, "linkPanel")
        tryCompare(panel, "opened", true)
        compare(part(panel, "linkInsert").text, "Change link")
        verify(part(panel, "linkTarget").input.activeFocus)
        keyClick(Qt.Key_A, Qt.ControlModifier)
        keyClick(Qt.Key_Delete)
        compare(part(panel, "linkInsert").text, "Remove link")
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        verify(Editor.calls.includes("removeLink"))
        compare(focusName(), "bodyArea")
    }

    function test_a_picture_is_resized_described_and_attached() {
        const view = make(["a@example.com"])
        type("x")
        Editor.pictureOn = 0
        Editor.pictureCalled = "image://compose/a"
        const area = view.text.bodyArea
        area.choosePicture(0)
        verify(part(area, "pictureFrame").visible)
        const menu = part(view, "pictureMenuItems")
        keyClick(Qt.Key_Menu)
        tryCompare(menu, "opened", true)
        compare(menu.itemAt(0).text, "Fit to the text")
        menu.itemAt(1).triggered()
        verify(Editor.calls.includes("setPictureWidth " + Math.round(area.pictureRoom / 3)))
        menu.itemAt(4).triggered()
        menu.close()
        const panel = part(view, "pictureWordsPanel")
        tryCompare(panel, "opened", true)
        type("A map")
        keyClick(Qt.Key_Return)
        compare(Editor.pictureWords, "A map")
        tryCompare(panel, "visible", false)
        area.choosePicture(0)
        // A corner makes it wider, at most as wide as the text.
        const corner = part(area, "pictureCorner3")
        mousePress(corner)
        mouseMove(corner, 60, 6)
        mouseRelease(corner, 60, 6)
        verify(Editor.pictureSizes[0] > 240)
        view.text.children.length
        area.choosePicture(0)
        area.pictureMenuRequested()
        tryCompare(menu, "opened", true)
        menu.itemAt(5).triggered()
        verify(view.draft.calls.includes("attachPicture image://compose/a"))
        compare(area.length, 0)
    }

    function test_a_copy_that_is_not_whole_says_so_above_the_text() {
        const view = make(["a@example.com"])
        const bar = part(view, "textMissing")
        verify(!bar.visible)
        view.draft.textMissing = "This text is too long to show in full here, so a part of it is missing."
        tryVerify(() => bar.visible && view.text.y >= bar.y + bar.height)
        compare(bar.Accessible.name, view.draft.textMissing)
        verify(!view.text.bodyArea.readOnly)
        // A question stands under it.
        view.draft.askText = "There's no subject."
        view.draft.askKind = "subject"
        const ask = part(view, "askBar")
        tryVerify(() => ask.y >= bar.y + bar.height && view.text.y >= ask.y + ask.height)
    }

    // The first letter of the subject answers the question; the others go into the subject too.
    function test_a_subject_that_is_typed_keeps_the_keyboard() {
        const view = make(["a@example.com"])
        view.draft.askText = "There's no subject."
        view.draft.askKind = "subject"
        const subject = part(view, "subjectInput")
        tryVerify(() => subject.activeFocus)
        keyClick("p")
        view.draft.askKind = ""
        keyClick("l")
        verify(subject.activeFocus)
        compare(subject.text, "pl")
        // From its button, which goes with it, the keyboard comes to the text.
        view.draft.askKind = "files"
        tryVerify(() => focusName() === "noticeAction")
        view.draft.askKind = ""
        tryVerify(() => view.text.bodyArea.activeFocus)
    }

    function test_a_quote_that_is_not_whole_says_so_above_it() {
        const view = make(["a@example.com"])
        const bar = part(view, "quoteMissing")
        verify(!bar.visible)
        view.draft.hasQuote = true
        verify(!bar.visible, "nothing is missing")
        view.draft.quoteMissing = "This text is too long to show in full here, so a part of it is missing."
        // Folded too: nobody would know otherwise that it goes out shortened.
        const fold = part(view, "quoteFold")
        verify(!view.text.quoteArea.visible)
        tryVerify(() => bar.visible && bar.height > 0
                        && bar.mapToItem(view, 0, 0).y >= fold.mapToItem(view, 0, fold.height).y)
        view.draft.quoteShown = true
        const quote = view.text.quoteArea
        tryVerify(() => bar.visible && bar.height > 0
                        && bar.mapToItem(view, 0, bar.height).y <= quote.mapToItem(view, 0, 0).y)
        compare(bar.Accessible.name, view.draft.quoteMissing)
        verify(!quote.readOnly)
        verify(!part(view, "textMissing").visible, "the text is whole")
    }

    function test_words_that_stand_for_more_are_told() {
        const view = make(["a@example.com"])
        Editor.held = "part"
        view.text.bodyArea.pasteFrom(false, false)
        verify(view.draft.calls.includes("pastedInPart body"))
        Editor.held = ""
    }

    function test_the_quote_is_folded() {
        const view = make(["a@example.com"])
        view.draft.hasQuote = true
        view.draft.quoteIntro = "On Tuesday, Tom Becker wrote:"
        const fold = part(view, "quoteFold")
        verify(waitForPolish(testCase.Window.window))
        compare(fold.text, "Show quoted text")
        verify(!view.text.quoteArea.visible)
        mouseClick(fold)
        verify(view.text.quoteArea.visible)
        verify(part(view, "quoteIntro").visible)
        compare(fold.text, "Hide quoted text")
    }

    function test_the_arrows_go_between_the_parts() {
        const view = make(["a@example.com"])
        keyClick(Qt.Key_Down)
        compare(focusName(), "signatureArea")
        keyClick(Qt.Key_Up)
        compare(focusName(), "bodyArea")
    }

    function test_a_mentioned_file_is_marked() {
        const view = make(["a@example.com"])
        view.draft.mentionFound("attached")
        verify(Editor.calls.includes("mark attached"))
    }

    // --- Sending -----------------------------------------------------------------------------------

    function test_send_data() {
        return [{ tag: "Ctrl+Enter", key: Qt.Key_Return, modifiers: Qt.ControlModifier },
                { tag: "Alt+S", key: Qt.Key_S, modifiers: Qt.AltModifier }]
    }

    function test_send(data) {
        const view = make([])
        type("a@example.com")
        keyClick(data.key, data.modifiers)
        // The address still in the field and the text go first.
        compare(view.parts.to.count, 1)
        const calls = view.draft.calls
        compare(calls[calls.length - 1], "send")
        verify(calls[calls.length - 2].startsWith("setContent"))
    }

    function test_the_other_keys() {
        const view = make(["a@example.com"])
        const both = Qt.ControlModifier | Qt.ShiftModifier
        keyClick(Qt.Key_S, Qt.ControlModifier)
        keyClick(Qt.Key_A, both)
        keyClick(Qt.Key_D, both)
        compare(view.draft.calls.filter(call => !call.startsWith("setContent")), ["save", "attachFiles", "discard"])
    }

    function test_what_is_missing_gets_the_focus() {
        const view = make([])
        view.focusSubject()
        view.draft.problemField = "to"
        view.draft.problemText = "Add at least one recipient."
        compare(focusName(), "toInput")
        const problem = part(view, "toProblem")
        verify(problem.visible)
        verify(!part(view, "ccProblem").visible)
        view.draft.problemText = ""
        verify(!problem.visible)
    }

    function test_the_questions_data() {
        return [
            { tag: "files", action: "Attach…", icon: "attachment", other: true, focus: "noticeAction" },
            { tag: "both", action: "Attach…", icon: "warning", other: true, focus: "noticeAction" },
            { tag: "subject", action: "Add a subject", icon: "warning", other: true, focus: "subjectInput" },
            { tag: "people", action: "Reply only to Priya", icon: "people", other: false, focus: "bodyArea" }]
    }

    function test_the_questions(data) {
        const view = make(["a@example.com"])
        view.draft.askText = "A question?"
        view.draft.askAction = data.action
        view.draft.askKind = data.tag
        const bar = part(view, "askBar")
        verify(bar.visible)
        compare(bar.iconName, data.icon)
        compare(focusName(), data.focus)
        verify(waitForPolish(testCase.Window.window))
        compare(part(bar, "noticeOther").visible, data.other)
        verify(view.text.y >= bar.y + bar.height)
        if (data.other) {
            mouseClick(part(bar, "noticeOther"))
            verify(view.draft.calls.includes("answerAsk true"))
        } else {
            mouseClick(part(bar, "noticeAction"))
            verify(view.draft.calls.includes("answerAsk false"))
        }
        verify(!bar.visible)
        // Whoever is in the subject stays there.
        compare(focusName(), data.tag === "subject" ? "subjectInput" : "bodyArea")
    }

    // --- An address the server doesn't take --------------------------------------------------------

    function test_an_address_the_server_cant_take_interrupts_nobody_until_send_stops() {
        const view = make(["a@example.com"])
        const bar = part(view, "askBar")
        view.draft.askAboutAddress("jörg@example.net", "ö")
        verify(bar.visible)
        compare(bar.iconName, "warning")
        compare(part(bar, "noticeAction").text, "Remove the address")
        compare(focusName(), "bodyArea", "nobody is interrupted while writing")
        verify(waitForPolish(testCase.Window.window))
        verify(!part(bar, "noticeOther").visible, "there is no way round it")
        view.draft.askWanted()
        tryVerify(() => focusName() === "noticeAction")
        // A press that was meant for Send doesn't answer.
        wait(part(bar, "noticeAction").hold.gap + 20)
        keyClick(Qt.Key_Space)
        verify(view.draft.calls.includes("answerAsk false"))
        verify(!bar.visible)
        compare(focusName(), "bodyArea")
        // A Send that was stopped by something that is gone meanwhile moves nothing.
        view.draft.askWanted()
        wait(0)
        compare(focusName(), "bodyArea")
    }

    // --- People in the Bcc of an attached message ----------------------------------------------------

    function test_people_in_the_bcc_of_a_file_are_asked_about() {
        const view = make(["a@example.com"])
        const bar = part(view, "hiddenBar")
        verify(!bar.visible)
        compare(view.text.y, part(view, "formatBar").y + part(view, "formatBar").height)
        view.draft.askAboutHidden(false, false)
        verify(bar.visible)
        compare(bar.Accessible.name, "offer.eml names 2 people in Bcc. Whoever gets this mail could read their addresses.")
        compare(focusName(), "bodyArea", "nobody is interrupted while writing")
        tryVerify(() => view.text.y >= bar.y + bar.height)
        compare(part(bar, "hiddenTake").text, "Take them out")
        verify(part(bar, "hiddenTake").primary)
        compare(part(bar, "hiddenLeave").text, "Leave them in")
        verify(!part(bar, "hiddenRemove").visible)
        verify(waitForPolish(testCase.Window.window))
        mouseClick(part(bar, "hiddenTake"))
        const calls = view.draft.calls
        compare(calls[calls.length - 1], "actOnHidden take")
        verify(calls[calls.length - 2].startsWith("setContent"), "the text goes first")
        verify(!bar.visible)
        compare(focusName(), "bodyArea")
    }

    function test_send_stops_at_the_bar_and_the_keyboard_answers_it() {
        const view = make(["a@example.com"])
        const bar = part(view, "hiddenBar")
        const said = []
        bar.announced.connect(text => said.push(text))
        view.draft.askAboutHidden(true, false)
        tryVerify(() => focusName() === "hiddenTake")
        compare(part(bar, "hiddenLead").text, "Not sent yet.")
        compare(part(bar, "hiddenTake").text, "Take them out and send")
        tryVerify(() => said.includes("Not sent yet. offer.eml still names 2 people in Bcc."))
        // Pressed again it says so again.
        said.length = 0
        view.draft.hiddenWanted()
        tryVerify(() => said.length > 0)
        keyClick(Qt.Key_Tab)
        compare(focusName(), "hiddenLeave")
        keyClick(Qt.Key_Space)
        verify(view.draft.calls.includes("actOnHidden leave"))
        tryVerify(() => focusName() === "bodyArea")
    }

    // Send was pressed twice: the second press is no answer to a question nobody has read.
    function test_a_quick_second_press_leaves_the_question_about_bcc_open_data() {
        return [{ tag: "take them out", signed: false, button: "hiddenTake", act: "actOnHidden take" },
                { tag: "signed", signed: true, button: "hiddenLeave", act: "actOnHidden leave" }]
    }
    function test_a_quick_second_press_leaves_the_question_about_bcc_open(data) {
        const view = make(["a@example.com"])
        const bar = part(view, "hiddenBar")
        view.draft.askAboutHidden(true, data.signed)
        tryVerify(() => focusName() === data.button)
        pressTooSoon(part(bar, data.button))
        verify(!view.draft.calls.some(call => call.startsWith("actOnHidden")))
        verify(bar.visible)
        keyClick(Qt.Key_Return)
        tryVerify(() => view.draft.calls.includes(data.act))
    }

    function test_a_quick_second_press_answers_no_question_about_files() {
        const view = make(["a@example.com"])
        view.draft.askText = "A question?"
        view.draft.askAction = "Attach…"
        view.draft.askKind = "files"
        const bar = part(view, "askBar")
        pressTooSoon(part(bar, "noticeAction"))
        verify(!view.draft.calls.some(call => call.startsWith("answerAsk")))
        keyClick(Qt.Key_Return)
        tryVerify(() => view.draft.calls.includes("answerAsk false"))
    }

    function test_a_signed_file_can_be_left_or_removed() {
        const view = make(["a@example.com"])
        const bar = part(view, "hiddenBar")
        view.draft.askAboutHidden(true, true)
        tryVerify(() => focusName() === "hiddenLeave")
        verify(!part(bar, "hiddenTake").visible)
        compare(part(bar, "hiddenLeave").text, "Send as it is")
        verify(waitForPolish(testCase.Window.window))
        mouseClick(part(bar, "hiddenRemove"))
        verify(view.draft.calls.includes("actOnHidden remove"))
    }

    function test_who_they_are_can_be_seen_data() {
        return [{ tag: "with the mouse", keyboard: false }, { tag: "with the keyboard", keyboard: true }]
    }

    function test_who_they_are_can_be_seen(data) {
        const view = make(["a@example.com"])
        view.draft.askAboutHidden(false, false)
        const link = part(view, "hiddenWho")
        compare(link.text, "2 people")
        verify(waitForPolish(testCase.Window.window))
        if (data.keyboard) {
            link.forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Return)
        } else {
            mouseClick(link)
        }
        const panel = part(view, "hiddenPeople")
        tryCompare(panel, "opened", true)
        compare(panel.name, "In the Bcc of offer.eml")
        compare(panel.said, "In the Bcc of offer.eml: Ben Ito, ben@example.org; di@example.org")
        compare(part(panel.contentItem, "hiddenName").text, "Ben Ito")
        compare(part(panel.contentItem, "hiddenAddress").text, "ben@example.org")
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        compare(focusName(), data.keyboard ? "hiddenWho" : "bodyArea")
        verify(view.visible, "only the panel closed")
    }

    function test_a_long_name_wraps_in_a_narrow_window() {
        const view = make(["a@example.com"], { width: 440 })
        view.draft.askAboutHidden(false, false)
        const bar = part(view, "hiddenBar")
        view.draft.hiddenBar = Object.assign({}, view.draft.hiddenBar, { before: "offer".repeat(40) + ".eml names" })
        verify(waitForPolish(testCase.Window.window))
        for (const name of ["hiddenBefore", "hiddenWho", "hiddenAfter", "hiddenText", "hiddenTake", "hiddenLeave"]) {
            const item = part(bar, name)
            const end = item.mapToItem(bar, item.width, item.height)
            verify(end.x <= bar.width && end.y <= bar.height, name)
        }
    }

    function test_the_save_state_data() {
        return [
            { tag: "none", icon: "", text: "" },
            { tag: "saved", icon: "", text: "Draft saved 09:51 · also in Outlook on your phone" },
            { tag: "local", icon: "offline", text: "Saved on this computer · syncs when you're back online" },
            { tag: "warning", icon: "warning", text: "Couldn't save the draft online · kept on this computer" },
            { tag: "waiting", icon: "clock", text: "Will send when photos.zip is attached" },
            { tag: "error", icon: "error", text: "Couldn't save" }]
    }

    function test_the_save_state(data) {
        const view = make([])
        view.draft.saveState = data.tag
        view.draft.saveText = data.text
        view.draft.saveShort = "Saved 09:51"
        compare(part(view, "saveIcon").glyph, data.icon)
        compare(part(view, "saveState").text, data.text)
        view.width = 480
        compare(part(view, "saveState").Accessible.name, data.text)
        compare(part(view, "saveState").visible, data.text.length > 0, "nothing without a name")
        if (data.text.length > 20)
            compare(part(view, "saveState").text, "Saved 09:51")
    }

    function test_the_files() {
        const view = make(["a@example.com"])
        const tray = part(view, "attachmentTray")
        verify(!tray.visible)
        view.parts.files.fill()
        verify(tray.visible)
        const uploading = part(view, "file1")
        verify(part(uploading, "fileProgress").visible)
        compare(part(uploading, "fileRemove").text, "Cancel the upload of photos.zip")
        verify(!part(uploading, "fileRetry").visible)
        verify(part(view, "file2").wrong)
        verify(waitForPolish(testCase.Window.window))
        mouseClick(part(part(view, "file3"), "fileRetry"))
        compare(view.parts.files.get(3).status, "uploading")
        mouseClick(part(part(view, "file0"), "fileRemove"))
        compare(view.parts.files.count, 3)
        tryVerify(() => part(view, "file0").name === "photos.zip")
        view.width = 480
        compare(part(part(view, "file0"), "fileNote").text, "uploading, 62%")
    }

    // The keyboard never stands on a button that went.
    function test_files_leave_the_keyboard_a_place() {
        const view = make(["a@example.com"])
        view.parts.files.fill()
        part(part(view, "file3"), "fileRetry").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(view.parts.files.get(3).status, "uploading")
        verify(part(part(view, "file3"), "fileRemove").activeFocus, "\"Try again\" went")
        for (let left = 3; left > 0; --left) {
            // A quick second press takes out neither the file that is tried again nor the next one.
            pressTooSoon(part(part(view, "file" + left), "fileRemove"))
            compare(view.parts.files.count, left + 1)
            keyClick(Qt.Key_Space)
            compare(view.parts.files.count, left)
            tryVerify(() => part(part(view, "file" + (left - 1)), "fileRemove").visualFocus)
        }
        rest(part(part(view, "file0"), "fileRemove"))
        keyClick(Qt.Key_Space)
        compare(view.parts.files.count, 0)
        tryVerify(() => part(view, "bodyArea").activeFocus)
    }

    // --- Small, and in the reading pane ---------------------------------------------------------------

    function test_the_smallest_window_holds_everything() {
        const view = make(["a@example.com"], { width: 640, height: 436 })
        verify(!part(view, "attachButton").visible)
        verify(part(view, "attachIcon").visible)
        verify(!part(view, "sendKeys").visible)
        verify(view.text.height >= 100, view.text.height)
        verify(!part(view, "formatMore").visible)
        view.width = 390
        verify(part(view, "formatMore").visible)
        verify(!part(view, "formatClear").visible)
        const bar = part(view, "formatBar")
        for (const button of bar.usable)
            verify(button.mapToItem(bar, button.width, 0).x <= bar.width)
        verify(waitForPolish(testCase.Window.window))
        mouseClick(part(view, "formatMore"))
        const menu = part(view, "formatMoreMenu")
        tryCompare(menu, "opened", true)
        menu.itemAt(3).triggered()
        menu.close()
        tryCompare(part(view, "colourPicker"), "opened", true)
    }

    // The card is as tall as what is in it, and the tray takes a part of the card: neither waits for the other.
    function test_files_in_the_reading_pane() {
        const parts = makeParts(["Tom Becker <tom.becker@example.com>"])
        const card = createTemporaryObject(inlineComponent, testCase, { parts: parts })
        card.height = Qt.binding(() => card.implicitHeight)
        failOnWarning(/Binding loop/)
        const before = card.height
        parts.files.fill()
        const tray = part(card, "attachmentTray")
        tryVerify(() => card.height > before + 50)
        compare(card.implicitHeight, Math.ceil(card.view.naturalHeight) + 2)
        verify(tray.height > 0 && tray.height <= tray.naturalHeight)
        card.maximumHeight = 250
        compare(card.height, 250)
        verify(tray.height < tray.naturalHeight, "the files scroll")
    }

    function test_in_the_reading_pane() {
        const parts = makeParts(["Tom Becker <tom.becker@example.com>"])
        const card = createTemporaryObject(inlineComponent, testCase, { parts: parts })
        card.height = Qt.binding(() => card.implicitHeight)
        verify(!part(card, "fromRow").visible)
        verify(!part(card, "subjectInput").visible)
        verify(!part(card.view, "actionBar").roomy)
        // Its keys are its own only while it has the focus.
        testCase.forceActiveFocus()
        verify(!card.view.listening)
        card.view.focusStart()
        compare(focusName(), "bodyArea")
        verify(card.view.listening)
        const before = card.height
        verify(before > 150 && before < 400, before)
        for (let line = 0; line < 4; ++line)
            keyClick(Qt.Key_Return)
        tryVerify(() => card.height > before + 80)
        card.maximumHeight = 250
        compare(card.height, 250)
        // The bar is as tall as its buttons need.
        for (const scale of [1, 1.5]) {
            Session.textScale = scale
            card.width = 300
            waitForRendering(card)
            const bar = part(card, "actionBar")
            const send = part(card, "sendButton")
            const top = send.mapToItem(bar, 0, 0).y
            verify(top >= 8 && top + send.height <= bar.height - 8, scale)
            const last = part(card, "attachIcon").mapToItem(bar, part(card, "attachIcon").width, 0).x
            verify(last <= part(card, "popOutButton").mapToItem(bar, 0, 0).x, scale)
        }
        Session.textScale = 1
        waitForRendering(card)
        mouseClick(part(card, "popOutButton"))
        compare(parts.draft.calls[parts.draft.calls.length - 1], "popOut")
    }

    function test_dropping_data() {
        return [{ tag: "pictures", urls: ["file:///tmp/a.PNG", "file:///tmp/b.jpeg"], pictures: true },
                { tag: "files", urls: ["file:///tmp/a.png", "file:///tmp/b.pdf"], pictures: false }]
    }

    function test_dropping(data) {
        const view = make(["a@example.com"])
        const area = part(view, "dropArea")
        area.begin(data.urls)
        compare(area.pictures, data.pictures)
        compare(part(view, "dropFiles").visible, !data.pictures)
        area.filesDropped(data.urls, false)
        verify(view.draft.calls.includes("attachUrls 2 false"))
        area.begin([])
        verify(!part(view, "dropVeil").visible)
    }

    // --- What is said over the text ---

    function test_what_is_said_over_the_text() {
        const parts = makeParts(["a@example.com"])
        const notes = notesComponent.createObject(parts)
        parts.notes = notes
        const view = createTemporaryObject(viewComponent, testCase, { parts: parts, width: 1000, height: 716 })
        const text = part(view, "composeText")
        waitForRendering(view)
        const alone = text.height
        notes.recoveredText = "my-mail stopped unexpectedly. This is your text as of 09:51."
        const bar = part(view, "recoveredBar")
        tryVerify(() => text.height < alone && text.mapToItem(view, 0, 0).y >= bar.mapToItem(view, 0, bar.height).y,
                  1000, "over the text, not on it")
        // A question stands under it, not on it.
        parts.draft.askText = "There's no subject."
        parts.draft.askKind = "subject"
        const ask = part(view, "askBar")
        tryVerify(() => ask.mapToItem(view, 0, 0).y >= bar.mapToItem(view, 0, bar.height).y)
        parts.draft.askKind = ""
        bar.dismissed()
        compare(notes.calls, ["dismissRecovered"])
        tryCompare(text, "height", alone)
    }

    // --- The window ---------------------------------------------------------------------------------

    function test_closing_keeps_the_draft_or_asks() {
        const parts = makeParts(["a@example.com"])
        const window = createTemporaryObject(windowComponent, testCase, { parts: parts })
        compare(window.title, "New message")
        parts.draft.subject = "Plan"
        compare(part(window, "windowTitle").text, "Plan")
        compare(part(window, "closeButton").text, "Close and keep the draft")
        window.close()
        verify(window.visible, "the core closes it")
        verify(parts.draft.calls.includes("close"))
        // It cannot be kept anywhere.
        parts.draft.closable = false
        window.close()
        tryCompare(window.question, "opened", true)
        tryCompare(part(window.question, "confirmCancel"), "activeFocus", true)
        mouseClick(part(window.question, "confirmCancel"))
        tryVerify(() => parts.draft.calls.includes("answerClose false"))
        window.close()
        tryCompare(window.question, "opened", true)
        mouseClick(part(window.question, "confirmAct"))
        tryVerify(() => parts.draft.calls.includes("answerClose true"))
        window.released = true
        window.close()
        verify(!window.visible)
    }

    function test_every_draft_has_a_window() {
        const compose = createTemporaryObject(composeComponent, testCase)
        const made = []
        const windows = createTemporaryObject(windowsComponent, testCase, {
            compose: compose,
            partsOf: (id) => { made.push(id); return makeParts([]) }
        })
        compose.append({ draftId: "1" })
        compose.append({ draftId: "2" })
        compare(windows.count, 2)
        const second = windows.objectAt(1)
        verify(second.visible)
        if (Qt.platform.pluginName === "offscreen")
            ignoreWarning("This plugin does not support raise()")
        compose.raiseRequested("2")
        // A window that goes before the desktop has shown it leaves the keyboard nowhere.
        tryCompare(second, "active", true)
        // The first goes, the second is not touched.
        compose.remove(0)
        compare(windows.count, 1)
        compare(windows.objectAt(0), second)
        compare(made, ["1", "2"])
        compose.clear()
        compare(windows.count, 0)
    }
}
