import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The actions of M4 (DESIGN §3.12): menus, quick actions, the selection, renaming, dragging, the
// questions, and the lines over a message.
TestCase {
    id: tests

    name: "Actions"
    width: 1000
    height: 760
    visible: true
    when: windowShown

    Component {
        id: scene

        Item {
            property alias host: host
            property alias commands: commands
            property alias actions: actions
            property alias folders: folders
            property alias categories: categories
            property alias times: times
            property alias reading: reading
            property alias before: before
            property alias anchor: anchor
            property int rowUnder: 11

            width: tests.width
            height: tests.height

            Core.Commands { id: commands }
            Core.Actions { id: actions }
            Core.FolderPicker { id: folders }
            Core.CategoryPicker { id: categories }
            Core.TimeChoices { id: times }
            Core.MeetingProposal { id: meetingProposal }
            Core.Reading { id: reading }
            Core.CommandPalette { id: palette }
            Core.Shortcuts { id: shortcuts }
            Core.MessageSource { id: messageSource }

            Button { id: before; x: 20; y: 20; text: "Before" }
            Button { id: anchor; x: 480; y: 20; text: "Anchor" }

            ActionsHost {
                id: host

                anchors.fill: parent
                commands: commands
                actions: actions
                folderPicker: folders
                categoryPicker: categories
                timeChoices: times
                meetingProposal: meetingProposal
                commandPalette: palette
                shortcuts: shortcuts
                messageSource: messageSource
                anchorFor: (command) => anchor
                folderAt: (point) => parent.rowUnder
            }
        }
    }

    function init() {
        Session.reset()
    }

    // The button asks the core for the meeting; the panel opens at that button when it has it, and at the
    // top for the palette.
    function test_another_time_is_proposed_from_its_button_and_the_palette() {
        const w = open()
        const panel = findChild(w.host, "proposalPanel") ?? w.host.proposalPanel
        verify(panel)
        w.host.openProposal(w.reading, 0, w.anchor, true)
        compare(w.reading.calls, ["proposeTime 0"])
        verify(!panel.visible)
        w.commands.requested("propose-time")
        tryCompare(panel, "opened", true)
        verify(w.host.capturing)
        compare(panel.parent, w.anchor)
        verify(panel.openedFromKeyboard)
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        verify(w.before.activeFocus)
        w.commands.requested("propose-time")
        tryCompare(panel, "opened", true)
        compare(panel.y, Theme.paletteTop)
        panel.close()
        tryCompare(panel, "visible", false)
    }

    function open(): var {
        const w = createTemporaryObject(scene, tests)
        w.before.forceActiveFocus(Qt.TabFocusReason)
        return w
    }

    function menuTexts(menu: var): var {
        const found = []
        for (let at = 0; at < menu.count; ++at)
            found.push(menu.itemAt(at).text ?? "-")
        return found
    }

    // --- Menus --------------------------------------------------------------------------------------

    function test_message_menu_draws_what_the_core_offers() {
        const w = open()
        const menu = findChild(w.host, "messageMenu")
        w.host.openMessageMenu(w.anchor, null, true)
        tryCompare(menu, "opened", true)
        compare(menuTexts(menu), ["Reply", "Reply all", "Forward", "-", "Archive", "Delete", "Move to…", "Snooze…", "-",
            "Mark as unread", "Flag", "Flag with a date…", "Categories…", "-", "Move to Other", "Mark as junk"])
        menu.close()
        tryCompare(menu, "visible", false)
        w.actions.withReply = false
        w.host.openMessageMenu(w.anchor, null, true)
        tryCompare(menu, "opened", true)
        compare(menu.itemAt(0).text, "Archive")
    }

    function test_menu_opens_at_the_pointer_and_shows_no_focus() {
        const w = open()
        const menu = findChild(w.host, "messageMenu")
        w.host.openMessageMenu(w.anchor, Qt.point(5, 9), false)
        tryCompare(menu, "opened", true)
        compare(menu.x, 5)
        compare(menu.y, 9)
        compare(menu.itemAt(0).visualFocus, false)
    }

    function test_menu_stays_in_the_window() {
        const w = open()
        const menu = findChild(w.host, "messageMenu")
        w.host.openMessageMenu(w, Qt.point(990, 750), false)
        tryCompare(menu, "opened", true)
        const at = menu.contentItem.mapToItem(w, 0, 0)
        verify(at.x + menu.contentItem.width <= w.width)
        verify(at.y + menu.contentItem.height <= w.height)
    }

    function test_nothing_opens_without_entries() {
        const w = open()
        const menu = findChild(w.host, "messageMenu")
        menu.show([], w.anchor, null, true, false)
        compare(menu.visible, false)
    }

    function test_menu_choice_runs_and_gives_the_focus_back() {
        const w = open()
        const menu = findChild(w.host, "messageMenu")
        w.host.openMessageMenu(w.anchor, null, true)
        tryCompare(menu, "opened", true)
        keyClick(Qt.Key_A)
        keyClick(Qt.Key_Return)
        tryCompare(menu, "visible", false)
        compare(w.commands.calls, ["archive"])
        verify(w.before.activeFocus)
        verify(w.before.visualFocus)
    }

    // The panel a menu opens gives the focus back to where it was before the menu.
    function test_panel_from_a_menu_returns_the_focus() {
        const w = open()
        const menu = findChild(w.host, "messageMenu")
        const panel = findChild(w.host, "folderPicker")
        w.host.openMessageMenu(w.anchor, null, true)
        tryCompare(menu, "opened", true)
        for (let at = 0; at < 5; ++at)
            keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        compare(w.commands.calls, ["move"])
        w.commands.requested("move")
        tryCompare(panel, "opened", true)
        tryCompare(menu, "visible", false)
        const field = findChild(panel.contentItem, "folderField")
        tryVerify(() => field.activeFocus)
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        tryVerify(() => w.before.activeFocus)
    }

    function test_folder_menu_acts_on_its_row() {
        const w = open()
        const menu = findChild(w.host, "folderMenu")
        w.host.openFolderMenu(11, w.anchor, null, true)
        tryCompare(menu, "opened", true)
        keyClick(Qt.Key_R)
        keyClick(Qt.Key_Return)
        compare(w.actions.calls, ["runOnFolder rename-folder 11"])
        tryCompare(menu, "visible", false)
        w.host.openFolderMenu(8, w.anchor, null, false)
        tryCompare(menu, "opened", true)
        compare(menuTexts(menu), ["Open", "Mark all as read", "Empty Junk Email…", "-", "Add to Favourites"])
        verify(menu.itemAt(2).destructive)
    }

    function test_more_menu_ends_at_its_button() {
        const w = open()
        const menu = findChild(w.host, "moreMenu")
        w.host.openMoreMenu(w.anchor, false)
        tryCompare(menu, "opened", true)
        compare(menu.x + menu.width, w.anchor.width)
    }

    function test_open_panels_hold_the_window_s_keys() {
        const w = open()
        compare(w.host.capturing, false)
        w.host.openMoreMenu(w.anchor, false)
        compare(w.host.capturing, true)
        findChild(w.host, "moreMenu").close()
        tryCompare(w.host, "capturing", false)
    }

    // --- The source of a message --------------------------------------------------------------------

    function openSource(w: var): var {
        const dialog = findChild(w.host, "messageSource")
        messageSourceOf(w).state = "loading"
        w.commands.requested("view-source")
        tryCompare(dialog, "opened", true)
        return dialog
    }

    function messageSourceOf(w: var): var {
        return w.host.messageSource
    }

    function test_source_is_plain_text_that_the_keys_scroll() {
        const w = open()
        const source = messageSourceOf(w)
        const dialog = openSource(w)
        const text = findChild(dialog.contentItem, "sourceText")
        verify(findChild(dialog.contentItem, "sourceLoading").visible)
        verify(dialog.closeButton.activeFocus)
        verify(w.host.capturing)
        source.text = "Subject: <b>Plans</b>\n" + "https://example.com\n".repeat(200)
        source.note = "This is the beginning of a long message."
        source.state = "shown"
        verify(text.activeFocus && text.readOnly)
        compare(text.textFormat, Text.PlainText)
        compare(text.text, source.text)
        compare(findChild(dialog.contentItem, "sourceNote").text, source.note)
        const flick = text.parent.parent
        keyClick(Qt.Key_End)
        compare(flick.contentY, flick.contentHeight - flick.height)
        keyClick(Qt.Key_Home)
        compare(flick.contentY, 0)
        keyClick(Qt.Key_Escape)
        tryCompare(dialog, "visible", false)
        compare(source.calls, ["close"])
        compare(text.text, "")
        verify(w.before.activeFocus)
    }

    function test_source_that_could_not_be_loaded_is_tried_again() {
        const w = open()
        const source = messageSourceOf(w)
        const dialog = openSource(w)
        source.problem = "You're offline. Try again when you're back online."
        source.state = "failed"
        const failed = findChild(dialog.contentItem, "sourceFailed")
        verify(failed.visible && failed.button.activeFocus)
        compare(failed.note, source.problem)
        keyClick(Qt.Key_Space)
        compare(source.calls, ["tryAgain"])
        verify(!failed.visible && dialog.closeButton.activeFocus)
    }

    // --- Quick actions ------------------------------------------------------------------------------

    Component {
        id: quick

        ActionsRow {
            property var taken: []

            onChosen: (command) => taken = taken.concat([command])
        }
    }

    function test_quick_actions() {
        const w = open()
        const bar = createTemporaryObject(quick, w, { actions: w.actions.quickActions(3) })
        const flag = findChild(bar, "quick-toggle-flag")
        compare(flag.text, "Clear flag")
        verify(Qt.colorEqual(flag.idleColor, Theme.warning))
        compare(flag.width, Theme.rowAction)
        mouseClick(findChild(bar, "quick-archive"))
        mouseClick(flag)
        compare(bar.taken, ["archive", "toggle-flag"])
        verify(w.before.activeFocus, "a click leaves the focus where it was")
        for (const name of ["quick-archive", "quick-delete", "quick-toggle-flag"])
            compare(findChild(bar, name).focusPolicy, Qt.NoFocus)
    }

    // --- The selection ------------------------------------------------------------------------------

    Component {
        id: selectionBar

        ActionsSelectionBar { width: 360 }
    }

    Component {
        id: several

        ActionsSeveral { width: 600; height: 700 }
    }

    function test_selection_bar() {
        const w = open()
        w.actions.select(12)
        const bar = createTemporaryObject(selectionBar, w, { y: 100, actions: w.actions })
        const box = findChild(bar, "selectionBox")
        compare(box.value, CheckMark.Some)
        compare(findChild(bar, "selectionCount").text, "12 selected")
        compare(findChild(bar, "selectionAll").text, "Select all 214")
        box.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(w.actions.calls, ["selectAll"])
        compare(box.value, CheckMark.On)
        compare(findChild(bar, "selectionAll").visible, false)
        keyClick(Qt.Key_Space)
        compare(w.actions.calls, ["selectAll", "clearSelection"])
        compare(box.value, CheckMark.Off)
        mouseClick(findChild(bar, "selectionClear"))
        compare(w.actions.calls.length, 3)
    }

    // "Select all" goes when it was pressed: the box, which says that all are, has the keyboard.
    function test_select_all_by_keyboard() {
        const w = open()
        w.actions.select(12)
        const bar = createTemporaryObject(selectionBar, w, { y: 100, actions: w.actions })
        const all = findChild(bar, "selectionAll")
        all.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        tryVerify(() => findChild(bar, "selectionBox").activeFocus)
        verify(!all.visible)
        compare(w.actions.calls, ["selectAll"], "and only that")
    }

    function test_selection_bar_in_a_narrow_list_data() {
        return [{ tag: "at the usual size", scale: 1, all: true }, { tag: "at the largest", scale: 1.5, all: false }]
    }

    function test_selection_bar_in_a_narrow_list(data) {
        Session.textScale = data.scale
        const w = open()
        w.actions.select(12)
        const bar = createTemporaryObject(selectionBar, w, { width: Theme.listPaneMin, actions: w.actions })
        const count = findChild(bar, "selectionCount")
        const all = findChild(bar, "selectionAll")
        const clear = findChild(bar, "selectionClear")
        verify(!count.truncated, "how many there are is said whole")
        compare(all.visible, data.all, "the box takes all of them too")
        const from = item => item.mapToItem(bar, 0, 0).x
        verify(from(all.visible ? all : clear) >= from(count) + count.implicitWidth)
        verify(from(clear) + clear.width <= bar.width - Theme.space10)
    }

    function test_several_pane() {
        const w = open()
        w.actions.select(12)
        const pane = createTemporaryObject(several, w, { actions: w.actions, commands: w.commands })
        compare(findChild(pane, "severalTitle").text, "12 messages selected")
        compare(findChild(pane, "severalNote").text, "5 unread · all in Inbox")
        mouseClick(findChild(pane, "several-junk"))
        compare(w.commands.calls, ["junk"])
        mouseClick(findChild(pane, "severalClear"))
        compare(w.actions.calls, ["clearSelection"])
    }

    function test_several_pane_scrolls_to_the_focus() {
        Session.textScale = 1.5
        const w = open()
        w.actions.select(12)
        const pane = createTemporaryObject(several, w, { width: 300, height: 260, actions: w.actions, commands: w.commands })
        verify(pane.interactive)
        const clear = findChild(pane, "severalClear")
        clear.forceActiveFocus(Qt.TabFocusReason)
        const at = clear.mapToItem(pane, 0, 0).y
        verify(at >= 0 && at + clear.height <= pane.height)
        for (const line of pane.lines)
            verify(line.length > 0)
    }

    // --- Renaming -----------------------------------------------------------------------------------

    Component {
        id: renaming

        ActionsRename {
            property var said: []

            width: 224
            initialText: "Projects"
            onAccepted: (name) => said = said.concat(["accepted " + name])
            onCancelled: said = said.concat(["cancelled"])
        }
    }

    function test_rename_keeps_with_enter() {
        const w = open()
        const field = createTemporaryObject(renaming, w, { y: 100 })
        field.start()
        verify(field.input.activeFocus)
        compare(field.input.selectedText, "Projects")
        keyClick(Qt.Key_X)
        keyClick(Qt.Key_Return)
        w.before.forceActiveFocus()
        compare(field.said, ["accepted x"], "said once")
    }

    function test_rename_gives_up_with_esc() {
        const w = open()
        const field = createTemporaryObject(renaming, w, { y: 100 })
        field.start()
        keyClick(Qt.Key_X)
        keyClick(Qt.Key_Escape)
        w.before.forceActiveFocus()
        compare(field.said, ["cancelled"])
    }

    function test_the_menu_of_the_name_is_part_of_renaming() {
        const w = open()
        const field = createTemporaryObject(renaming, w, { y: 100 })
        field.start()
        keyClick(Qt.Key_X)
        keyClick(Qt.Key_Menu)
        const menu = findChild(field.input, "fieldPointer").parent.menu
        tryCompare(menu, "opened", true)
        wait(100)
        compare(field.said, [])
        keyClick(Qt.Key_Escape)
        tryCompare(field.input, "activeFocus", true)
        compare(field.said, [])
        keyClick(Qt.Key_Y)
        keyClick(Qt.Key_Return)
        compare(field.said, ["accepted xy"])
    }

    function test_rename_elsewhere_keeps_it() {
        const w = open()
        const field = createTemporaryObject(renaming, w, { y: 100 })
        field.start()
        keyClick(Qt.Key_X)
        // Only when it stays away: a list takes it for a moment while its rows change.
        w.before.forceActiveFocus(Qt.OtherFocusReason)
        field.input.forceActiveFocus(Qt.OtherFocusReason)
        wait(0)
        compare(field.said, [])
        w.before.forceActiveFocus(Qt.MouseFocusReason)
        tryCompare(field, "said", ["accepted x"])
    }

    function test_rename_problem_stays_open() {
        const w = open()
        const field = createTemporaryObject(renaming, w, { y: 100 })
        const plain = field.implicitHeight
        field.start()
        keyClick(Qt.Key_Return)
        field.problem = "There is already a folder called Projects here."
        verify(field.input.activeFocus)
        verify(findChild(field, "renameProblem").visible)
        verify(field.implicitHeight > plain)
        compare(field.input.Accessible.description, field.problem)
        w.before.forceActiveFocus(Qt.MouseFocusReason)
        // A refused name is given up.
        tryCompare(field, "said", ["accepted Projects", "cancelled"])
    }

    // --- Dragging -----------------------------------------------------------------------------------

    function test_drag_to_a_folder() {
        const w = open()
        const drag = w.host.drag
        const label = findChild(drag, "dragLabel")
        w.actions.select(3)
        compare(label.visible, false)
        w.rowUnder = -1
        drag.begin(Qt.point(100, 100))
        verify(label.visible)
        compare(drag.text, "3 messages")
        w.rowUnder = 11
        drag.follow(Qt.point(120, 130))
        compare(drag.targetRow, 11)
        compare(drag.text, "Move to Projects")
        compare(findChild(drag, "dragText").implicitWidth > 0, true)
        w.rowUnder = 5
        drag.follow(Qt.point(120, 140))
        compare(drag.targetRow, -1, "this folder does not take them")
        w.rowUnder = 11
        drag.follow(Qt.point(120, 130))
        drag.drop()
        compare(label.visible, false)
        compare(w.actions.calls, ["beginDrag", "endDrag", "dropOn 11"])
    }

    function test_drag_that_is_given_up() {
        const w = open()
        const drag = w.host.drag
        drag.begin(Qt.point(100, 100))
        drag.cancel()
        drag.drop()
        drag.follow(Qt.point(1, 1))
        compare(w.actions.calls, ["beginDrag", "endDrag"])
        compare(drag.targetRow, -1)
    }

    // Outside of the window the messages are files (DESIGN §3.43), once all of them are there.
    function test_messages_dragged_out() {
        const w = open()
        const drag = w.host.drag
        const [given, inside] = [[], []]
        let taken = true
        drag.hand = (files) => {
            given.push(files.slice())
            inside.push(drag.gone && !drag.outside)
            return taken
        }
        const files = ["file:///tmp/a.eml", "file:///tmp/b%20c.eml"]
        // Inside of the window too: another one may lie over it.
        drag.begin(Qt.point(100, 100))
        w.actions.dragFiles = files
        compare(given.length, 0, "not in the middle of a move")
        tryVerify(() => given.length === 1)
        compare(given[0], files)
        verify(inside[0])
        verify(!drag.active && !drag.gone)
        drag.drop()
        compare(w.actions.calls, ["beginDrag", "endDrag out"])
        // Held outside until they come; nobody takes them.
        taken = false
        drag.begin(Qt.point(100, 100))
        drag.follow(Qt.point(100, drag.height + 5))
        wait(0)
        compare(given.length, 1)
        w.actions.dragFiles = files
        tryVerify(() => given.length === 2)
        compare(w.actions.calls.slice(2), ["beginDrag", "endDrag"])
        // Let go before they came.
        drag.begin(Qt.point(100, 100))
        drag.follow(Qt.point(drag.width, 100))
        drag.drop()
        w.actions.dragFiles = files
        wait(0)
        compare(given.length, 2)
        compare(w.actions.calls.slice(4), ["beginDrag", "endDrag outside"])
    }

    // The system's drag comes back over the folders: they are messages again.
    function test_messages_that_come_back() {
        const w = open()
        const drag = w.host.drag
        const label = findChild(drag, "dragLabel")
        const [labels, takes] = [[], []]
        const area = w.contentItem ?? w
        w.actions.select(3)
        drag.hand = () => {
            labels.push(label.visible)
            w.rowUnder = 5
            takes.push(drag.comeBack(area, Qt.point(20, 20)))
            w.rowUnder = 11
            takes.push(drag.comeBack(area, Qt.point(20, 40)))
            labels.push(label.visible)
            compare(drag.text, "Move to Projects")
            // The other area says late that it has left.
            drag.leaveAgain(null)
            labels.push(label.visible)
            drag.leaveAgain(area)
            labels.push(label.visible)
            drag.passBy(area, Qt.point(300, 300))
            compare(drag.text, "3 messages")
            drag.comeBack(area, Qt.point(20, 40))
            drag.dropBack()
            return true
        }
        drag.begin(Qt.point(100, 100))
        drag.follow(Qt.point(-1, 100))
        w.actions.dragFiles = ["file:///tmp/a.eml"]
        tryVerify(() => !drag.active)
        compare(labels, [false, true, true, false])
        compare(takes, [false, true])
        compare(w.actions.calls, ["beginDrag", "endDrag", "dropOn 11"])
        verify(!drag.comeBack(area, Qt.point(20, 40)), "nothing is dragged any more")
    }

    function test_drag_label_stays_in_the_window() {
        const w = open()
        const drag = w.host.drag
        w.actions.takers = { 11: "A folder with a name that goes on and on and on and on and on and on and on and on and on" }
        drag.begin(Qt.point(995, 755))
        const label = findChild(drag, "dragLabel")
        verify(label.x + label.width <= w.width && label.y + label.height <= w.height)
        verify(label.width <= w.width / 2)
    }

    // --- The questions ------------------------------------------------------------------------------

    function ask(w: var): var {
        w.actions.ask("Delete 23 messages permanently?", "They are deleted on the server too. This cannot be undone.",
                      "Delete 23 messages")
        const dialog = findChild(w.host, "question")
        tryCompare(dialog, "opened", true)
        return dialog
    }

    function test_question_answers_no_by_itself() {
        for (const key of [Qt.Key_Return, Qt.Key_Escape]) {
            const w = open()
            const dialog = ask(w)
            keyClick(key)
            tryCompare(dialog, "visible", false)
            compare(w.actions.calls, ["answer false"])
            tryVerify(() => w.before.activeFocus)
        }
    }

    function test_question_answered_yes() {
        const w = open()
        const dialog = ask(w)
        keyClick(Qt.Key_Backtab)
        keyClick(Qt.Key_Return)
        tryCompare(dialog, "visible", false)
        compare(w.actions.calls, ["answer true"])
    }

    // --- Over a message -----------------------------------------------------------------------------

    Component {
        id: note

        ActionsNote {
            property var said: []

            iconName: "snooze"
            text: "Back in Inbox tomorrow at 08:00"
            endText: "Unsnooze"
            onChangeRequested: (button, fromKeyboard) => said = said.concat(["change " + fromKeyboard])
            onEndRequested: said = said.concat(["end"])
        }
    }

    function test_note() {
        const w = open()
        const line = createTemporaryObject(note, w, { y: 100, width: 500 })
        compare(line.stacked, false)
        const plain = line.implicitHeight
        mouseClick(findChild(line, "noteChange"))
        mouseClick(findChild(line, "noteEnd"))
        compare(line.said, ["change false", "end"])
        line.width = 240
        verify(line.stacked)
        verify(line.implicitHeight > plain)
    }

    Component {
        id: junkBar

        ActionsJunkBar {
            property int asked: 0

            onNotJunkRequested: ++asked
        }
    }

    function test_junk_bar() {
        const w = open()
        const bar = createTemporaryObject(junkBar, w, { y: 100, width: 560 })
        compare(bar.stacked, false)
        mouseClick(findChild(bar, "junkNot"))
        compare(bar.asked, 1)
        bar.width = 260
        verify(bar.stacked)
        mouseClick(findChild(bar, "junkNot"))
        compare(bar.asked, 2)
    }

    Component {
        id: chips

        ActionsCategories {
            property var removed: []

            onRemoveRequested: (name) => removed = removed.concat([name])
        }
    }

    function test_category_chips() {
        const w = open()
        const flow = createTemporaryObject(chips, w, { y: 100, width: 200, categories: [
            { name: "Travel", colour: "orange" },
            { name: "A category whose name is much longer than the pane", colour: "" },
            { name: "عملاء", colour: "dark-blue" }] })
        compare(flow.children.filter(child => child.objectName === "categoryChip").length, 3)
        for (const child of flow.children)
            verify(child.width <= flow.width)
        compare(findChild(flow, "chipRemove").background.width, Theme.controlXs)
        mouseClick(findChild(flow, "chipRemove"), 12, 1)
        compare(flow.removed, ["Travel"])
    }

    // One that is taken off leaves the keyboard to the one in its place, the last one to the one before.
    function test_category_chips_by_keyboard() {
        const w = open()
        const flow = createTemporaryObject(chips, w, { y: 100, width: 600, categories: [
            { name: "Travel", colour: "orange" }, { name: "Family", colour: "" }, { name: "Work", colour: "" }] })
        waitForPolish(flow)
        const crosses = () => flow.children.filter(child => child.objectName === "categoryChip").map(child => findChild(child, "chipRemove"))
        crosses()[1].forceActiveFocus(Qt.TabFocusReason)
        flow.categories = [flow.categories[0], flow.categories[2]]
        tryVerify(() => crosses().length === 2 && crosses()[1].activeFocus)
        compare(crosses()[1].text, "Remove Work")
        flow.categories = [flow.categories[0]]
        tryVerify(() => crosses().length === 1 && crosses()[0].activeFocus)
    }

    // Gmail's are labels: their own word, and a chip that adds one.
    function test_label_chips() {
        const w = open()
        const flow = createTemporaryObject(chips, w, { y: 100, width: 300, labels: true,
                                                       categories: [{ name: "Family", colour: "orange" }] })
        waitForPolish(flow)
        const remove = findChild(flow, "chipRemove")
        compare(remove.text, "Remove the label Family")
        const add = findChild(flow, "chipAdd")
        verify(add.visible)
        verify(add.x > remove.x)
        compare(add.height, Theme.controlSm)
        const asked = createTemporaryQmlObject("import QtTest; SignalSpy { signalName: 'addRequested' }", w)
        asked.target = flow
        mouseClick(add)
        compare(asked.count, 1)
        flow.labels = false
        verify(!add.visible)
    }

    Component {
        id: rowCategory

        ActionsRowCategory {}
    }

    function test_row_category() {
        const mark = createTemporaryObject(rowCategory, tests, {})
        compare(mark.visible, false)
        mark.name = "Travel"
        mark.colour = "orange"
        compare(mark.visible, true)
        compare(findChild(mark, "rowCategoryOthers").visible, false)
        mark.others = 2
        compare(findChild(mark, "rowCategoryOthers").text, "+2")
    }

    // --- A toast with two actions -------------------------------------------------------------------

    Component {
        id: toastWithTwo

        Toast {
            property var said: []

            message: "Moved to Other."
            actionText: "Undo"
            secondActionText: "Always for this sender"
            onActionTriggered: said = said.concat(["undo"])
            onSecondActionTriggered: said = said.concat(["always"])
        }
    }

    function test_toast_with_two_actions() {
        const w = open()
        const toast = createTemporaryObject(toastWithTwo, w)
        toast.open()
        tryCompare(toast, "opened", true)
        mouseClick(toast.secondActionButton)
        mouseClick(toast.actionButton)
        compare(toast.said, ["always", "undo"])
        toast.secondActionButton.forceActiveFocus(Qt.TabFocusReason)
        verify(toast.holdsFocus)
        keyClick(Qt.Key_Tab)
        verify(toast.actionButton.activeFocus)
        toast.actionText = ""
        compare(toast.secondActionButton.visible, false)
    }
}
