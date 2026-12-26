import QtQuick
import QtTest
import MyMail
import "mock" as Core

TestCase {
    id: testCase

    name: "FolderPane"
    width: 600
    height: 800
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        Item {
            property alias folders: folders
            property alias commands: commands
            property alias signIn: signIn
            property alias nextMeeting: nextMeeting
            property alias actions: actions
            property alias pane: pane

            width: 240
            height: 760

            Core.Folders { id: folders }
            Core.Commands { id: commands }
            Core.SignIn { id: signIn }
            Core.NextMeeting { id: nextMeeting }
            Core.Actions { id: actions }
            FolderPane {
                id: pane

                anchors.fill: parent
                folders: folders
                commands: commands
                signIn: signIn
                nextMeeting: nextMeeting
                actions: actions
            }
        }
    }
    Component { id: spyComponent; SignalSpy {} }

    function cleanup() {
        Session.reset()
    }

    function make(state, properties) {
        const host = createTemporaryObject(hostComponent, testCase, properties ?? {})
        host.folders.fill(state ?? "")
        waitForRendering(host)
        return host
    }

    function spy(target, name) {
        return createTemporaryObject(spyComponent, testCase, { target: target, signalName: name })
    }

    function tree(host) {
        return findChild(host, "folderTree")
    }

    function row(host, name) {
        const view = tree(host).contentItem
        view.forceLayout()
        for (let at = 0; at < view.count; ++at) {
            if (host.folders.get(at).name === name && host.folders.get(at).kind !== "favourite")
                return view.itemAtIndex(at)
        }
        return null
    }

    function part(item, name) {
        const found = findChild(item, name)
        verify(found, name)
        return found
    }

    // The name of the row the keys are on.
    function at(host) {
        return host.folders.get(tree(host).contentItem.currentIndex).name
    }

    function walk(host, name, key) {
        for (let steps = 0; at(host) !== name; ++steps) {
            if (steps === 30)
                fail("the keys never reach " + name)
            keyClick(key)
        }
    }

    // --- What it draws ----------------------------------------------------------------------------------

    function test_rows_data() {
        return [{ tag: "comfortable, light", dark: false, compact: false }, { tag: "comfortable, dark", dark: true, compact: false },
                { tag: "compact, light", dark: false, compact: true }, { tag: "compact, dark", dark: true, compact: true }]
    }

    function test_rows(data) {
        Session.dark = data.dark
        Session.compactDensity = data.compact
        const host = make()
        compare(host.pane.Accessible.name, "Folder list")
        const inbox = row(host, "Inbox")
        compare(inbox.height, data.compact ? 26 : 30)
        compare(part(inbox, "folderName").x, Theme.folderIndent)
        verify(part(inbox, "folderSelection").visible)
        verify(Qt.colorEqual(part(inbox, "folderName").color, Theme.text))
        const count = part(inbox, "folderCount")
        compare(count.text, "7")
        compare(count.font.weight, Theme.weightSemiBold)
        // Totals are quiet, unread counts are not.
        const drafts = part(row(host, "Drafts"), "folderCount")
        verify(Qt.colorEqual(drafts.color, Theme.muted))
        compare(drafts.font.weight, Theme.weightRegular)
        verify(Qt.colorEqual(part(row(host, "Junk Email"), "folderCount").color, Theme.accent))
        verify(!part(row(host, "Archive"), "folderCount").visible)
        // Subfolders: the chevron before the parent, its children further in.
        const projects = row(host, "Projects")
        compare(part(projects, "folderChevron").x, Theme.folderChevronIndent)
        compare(part(projects, "folderName").x, Theme.folderIndent, "in line with the folders without a chevron")
        compare(part(row(host, "Atlas"), "folderName").x, Theme.folderIndent + Theme.folderIndentStep)
        // Accounts: the provider while open, the unread total while closed.
        const work = row(host, "Work")
        compare(work.height, Theme.accountGap + Theme.folderRowHeight)
        verify(part(work, "folderProvider").visible)
        const personal = row(host, "Personal")
        verify(!part(personal, "folderProvider").visible)
        compare(part(personal, "folderCount").text, "3")
        compare(part(personal, "folderChevron").glyph, "chevron-right")
    }

    function test_an_inactive_window_greys_the_selection() {
        const host = make()
        const inbox = row(host, "Inbox")
        verify(inbox.windowActive)
        inbox.windowActive = false
        verify(Qt.colorEqual(part(inbox, "folderSelection").color, Theme.selectionInactive))
    }

    function test_an_account_loading() {
        const host = make("loading")
        const view = tree(host).contentItem
        const loading = view.itemAtIndex(host.folders.count - 1)
        compare(loading.kind, "loading")
        verify(part(loading, "folderPlaceholders").visible)
        verify(!part(loading, "folderBody").visible)
        compare(loading.height, 3 * Theme.folderRowHeight + 2 * Theme.space2)
        // The keys pass over it, in both directions.
        tree(host).forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_End)
        compare(at(host), "Personal")
        keyClick(Qt.Key_Down)
        compare(at(host), "Personal")
        host.folders.fill("first-load")
        waitForRendering(host)
        verify(!host.folders.hasFavourites)
    }

    // A screen reader puts a tree's row together from everything in it, seen or not.
    function test_a_row_lends_no_hidden_words() {
        const host = make()
        const view = tree(host).contentItem
        verify(view.count > 5)
        for (let at = 0; at < view.count; ++at) {
            const item = view.itemAtIndex(at)
            compare(item.Accessible.name, host.folders.get(at).spokenName)
            compare(part(item, "folderSignIn").Accessible.ignored, true)
            compare(part(item, "folderName").Accessible.ignored, true)
            compare(item.Accessible.expandable, item.expandable)
            compare(item.Accessible.expanded, item.expandable && item.expanded)
        }
    }

    function test_an_account_that_needs_sign_in() {
        const host = make("needs-sign-in")
        const work = row(host, "Work")
        const link = part(work, "folderSignIn")
        verify(!link.Accessible.ignored)
        verify(part(work, "folderWarning").visible)
        verify(!part(work, "folderProvider").visible)
        const asked = spy(host.pane, "signInRequested")
        mouseClick(link)
        compare(host.signIn.calls, ["signInAgain a1"])
        compare(asked.count, 1)
        verify(row(host, "Work").expanded, "the link does not close the account")
        // From the keyboard it is reached with Tab from its row, and is no stop from others.
        compare(link.focusPolicy, Qt.NoFocus)
        tree(host).forceActiveFocus(Qt.TabFocusReason)
        walk(host, "Work", Qt.Key_Up)
        compare(link.focusPolicy, Qt.TabFocus)
        keyClick(Qt.Key_Tab)
        verify(link.activeFocus)
        keyClick(Qt.Key_Return)
        tryCompare(asked, "count", 2)
    }

    // --- Pointer --------------------------------------------------------------------------------------------

    function test_clicks() {
        const host = make()
        const opened = spy(host.pane, "folderOpened")
        const archive = row(host, "Archive")
        mouseMove(archive, 60, 15)
        tryVerify(() => part(archive, "folderOverlay").visible)
        mouseClick(archive, 60, 15)
        compare(host.folders.calls.length, 1)
        verify(host.folders.calls[0].startsWith("openRow "))
        compare(opened.signalArguments[0][0], false)
        verify(archive.current)
        verify(!archive.focusShown, "a click shows no ring")
        // The chevron closes the folder without opening it.
        const projects = row(host, "Projects")
        mouseClick(projects, Theme.folderChevronIndent + 4, 15)
        verify(host.folders.calls[1].endsWith("false"))
        verify(!row(host, "Atlas"))
        // An account's whole row opens and closes it.
        mouseClick(row(host, "Personal"), 100, 25)
        verify(host.folders.calls[2].endsWith("true"))
        verify(row(host, "Personal").expanded)
        compare(opened.count, 1)
    }

    // --- Keys --------------------------------------------------------------------------------------------------

    function test_keys_move_and_open() {
        const host = make()
        const opened = spy(host.pane, "folderOpened")
        tree(host).forceActiveFocus(Qt.TabFocusReason)
        compare(at(host), "Inbox", "the keys start on the open folder")
        verify(row(host, "Inbox").focusShown)
        keyClick(Qt.Key_Down)
        compare(at(host), "Drafts")
        compare(host.folders.calls.length, 0, "moving opens nothing")
        keyClick(Qt.Key_Space)
        compare(opened.signalArguments[0][0], false, "Space stays in the folder list")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        compare(opened.signalArguments[1][0], true, "Enter goes on to the messages")
        keyClick(Qt.Key_Enter)
        compare(opened.count, 3)
        verify(row(host, "Sent Items").current)
        keyClick(Qt.Key_Home)
        compare(tree(host).contentItem.currentIndex, 0)
        keyClick(Qt.Key_Up)
        compare(tree(host).contentItem.currentIndex, 0)
        keyClick(Qt.Key_End)
        compare(at(host), "Personal")
        keyClick(Qt.Key_Down, Qt.ControlModifier)
        compare(at(host), "Personal")
    }

    function test_keys_open_and_close_the_tree() {
        const host = make()
        tree(host).forceActiveFocus(Qt.TabFocusReason)
        walk(host, "Atlas", Qt.Key_Down)
        keyClick(Qt.Key_Right)
        compare(at(host), "Atlas", "a folder without subfolders has nothing to open")
        keyClick(Qt.Key_Left)
        compare(at(host), "Projects")
        keyClick(Qt.Key_Left)
        verify(!row(host, "Projects").expanded)
        verify(!row(host, "Atlas"))
        keyClick(Qt.Key_Right)
        verify(row(host, "Projects").expanded)
        keyClick(Qt.Key_Right)
        compare(at(host), "Atlas")
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Left)
        compare(at(host), "Work", "to the account from its folder")
        for (const [key, open] of [[Qt.Key_Return, false], [Qt.Key_Enter, true], [Qt.Key_Space, false]]) {
            keyClick(key)
            compare(row(host, "Work").expanded, open)
        }
        compare(at(host), "Work", "the focus stays although its rows went")
        compare(part(row(host, "Work"), "folderCount").text, "7")
        keyClick(Qt.Key_Left)
        compare(at(host), "Work")
    }

    function test_the_keys_follow_a_folder_opened_elsewhere() {
        const host = make()
        host.folders.goTo(host.folders.count - 2)
        compare(at(host), "Receipts")
    }

    // The keys are on the row of that name; its row.
    function walkTo(host, name) {
        tree(host).forceActiveFocus(Qt.TabFocusReason)
        walk(host, name, Qt.Key_Down)
        return row(host, name).index
    }

    // --- Menu ---------------------------------------------------------------------------------------------------

    function test_a_menu_is_asked_for() {
        const host = make()
        const asked = spy(host.pane, "menuRequested")
        const archive = row(host, "Archive")
        mouseClick(archive, 60, 15, Qt.RightButton)
        tryCompare(asked, "count", 1)
        compare(host.folders.calls.length, 0, "a right click opens no folder")
        compare(asked.signalArguments[0][0], archive.index)
        compare(asked.signalArguments[0][3], false)
        verify(asked.signalArguments[0][2] !== null, "at the pointer")
        // With the keyboard, under the row the keys are on.
        tree(host).forceActiveFocus(Qt.TabFocusReason)
        for (const [key, modifier] of [[Qt.Key_Menu, Qt.NoModifier], [Qt.Key_F10, Qt.ShiftModifier]]) {
            asked.clear()
            keyClick(key, modifier)
            compare(asked.count, 1)
            compare(asked.signalArguments[0][0], archive.index)
            compare(asked.signalArguments[0][3], true)
        }
        // The space under the folders has one too.
        asked.clear()
        const view = tree(host).contentItem
        mouseClick(view, 60, view.contentHeight + 20, Qt.RightButton)
        tryCompare(asked, "count", 1)
        compare(asked.signalArguments[0][0], -1)
    }

    function test_keys_of_the_folder_itself() {
        const host = make()
        const at = walkTo(host, "Projects")
        for (const [key, modifier, command] of [[Qt.Key_F2, Qt.NoModifier, "rename-folder"],
                                                [Qt.Key_Delete, Qt.NoModifier, "delete-folder"],
                                                [Qt.Key_Up, Qt.AltModifier, "move-up"],
                                                [Qt.Key_Down, Qt.AltModifier, "move-down"]]) {
            host.actions.calls = []
            keyClick(key, modifier)
            compare(host.actions.calls, ["runOnFolder " + command + " " + at])
        }
    }

    function test_a_name_is_typed_in_its_row() {
        const host = make()
        const at = walkTo(host, "Projects")
        host.actions.editText = "Projects"
        host.actions.editRow = at
        const field = findChild(row(host, "Projects"), "renameInput")
        verify(field.activeFocus)
        compare(field.selectedText, "Projects")
        verify(!findChild(row(host, "Projects"), "folderName").visible)
        // A name that is taken: the row grows by what is said, and the field stays.
        const height = row(host, "Projects").height
        field.text = "Clients"
        keyClick(Qt.Key_Return)
        compare(host.actions.calls, ["acceptEdit Clients"])
        verify(field.activeFocus)
        verify(row(host, "Projects").height > height)
        keyClick(Qt.Key_Escape)
        compare(host.actions.calls[1], "cancelEdit")
        tryCompare(row(host, "Projects"), "height", height)
        verify(findChild(row(host, "Projects"), "folderName").visible)
    }

    // Enter that ends the typing is not Enter on the folder too, and a folder that comes in above
    // does not end it.
    function test_enter_names_and_opens_nothing() {
        const host = make()
        const tree = findChild(host, "folderTree")
        const at = walkTo(host, "Projects")
        host.actions.calls = []
        host.actions.editText = "Projects"
        host.actions.editRow = at
        const field = findChild(row(host, "Projects"), "renameInput")
        verify(field.activeFocus)
        const before = host.folders.calls.length
        host.folders.insert(1, Object.assign({}, host.folders.get(1)))
        host.actions.editRow = at + 1
        verify(field.activeFocus)
        compare(host.actions.calls, [])
        field.text = "Plans"
        keyClick(Qt.Key_Return)
        compare(host.actions.calls, ["acceptEdit Plans"])
        compare(host.folders.calls.length, before)
        verify(tree.activeFocus)
    }

    // A row on its way out has the index -1, which is also what "no row is being named" is.
    function test_rows_that_come_and_go_leave_the_focus_alone() {
        const host = make()
        const elsewhere = createTemporaryQmlObject("import QtQuick; TextInput {}", host)
        elsewhere.forceActiveFocus()
        const moves = createTemporaryObject(spyComponent, testCase,
                                            { target: elsewhere, signalName: "activeFocusChanged" })
        while (host.folders.count > 1)
            host.folders.remove(host.folders.count - 1)
        host.folders.fill("")
        waitForRendering(host)
        compare(moves.count, 0)
        verify(elsewhere.activeFocus)
    }

    function test_a_drop_is_shown_on_its_folder() {
        const host = make()
        const target = row(host, "Archive")
        const middle = target.mapToItem(host.pane, 40, 15)
        compare(host.pane.rowAt(middle), target.index)
        compare(host.pane.rowAt(Qt.point(40, 5)), -1, "New mail is no folder")
        verify(!findChild(target, "dropMark").visible)
        host.pane.dropRow = target.index
        verify(findChild(target, "dropMark").visible)
    }

    // --- Buttons, words, sizes ------------------------------------------------------------------------------------

    // What later milestones bring is drawn, disabled, until the core has the command.
    function test_buttons() {
        const host = make()
        const newMail = findChild(host, "newMail")
        const calendar = findChild(host, "showCalendar")
        verify(!newMail.enabled && calendar.enabled)
        verify(findChild(host, "showMail").current && !calendar.current)
        mouseClick(findChild(host, "showMail"))
        host.commands.available = host.commands.available.concat(["new-mail"])
        verify(newMail.enabled)
        mouseClick(newMail)
        mouseClick(calendar)
        compare(host.commands.calls, ["show-mail", "new-mail", "show-calendar"])
    }

    // The next meeting stands between the tree and the buttons, which keep their place.
    function test_the_next_meeting() {
        const host = make()
        const card = findChild(host, "nextMeetingCard")
        const buttons = findChild(host, "showMail")
        verify(!card.visible)
        const room = tree(host).height
        const at = buttons.mapToItem(host, 0, 0).y
        host.nextMeeting.show("soon")
        waitForRendering(host)
        verify(card.visible)
        compare(card.mapToItem(host, 0, 0).x, Theme.space10)
        compare(card.width, 240 - 2 * Theme.space10)
        verify(tree(host).height < room)
        verify(card.mapToItem(host, 0, card.height).y < at)
        compare(buttons.mapToItem(host, 0, 0).y, at)
        mouseClick(findChild(card, "nextMeetingTitle"))
        compare(host.nextMeeting.calls, ["open"])
        // It is on the way from the tree to the buttons.
        tree(host).forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        verify(findChild(card, "nextMeetingButton").activeFocus)
        host.nextMeeting.show("hidden")
        waitForRendering(host)
        compare(tree(host).height, room)
    }

    function test_tab_order() {
        const host = make()
        tree(host).forceActiveFocus(Qt.TabFocusReason)
        for (const name of ["showMail", "showCalendar", "showContacts", "folderTree"]) {
            keyClick(Qt.Key_Tab)
            verify(findChild(host, name).activeFocus, name)
        }
    }

    function test_names_that_do_not_fit_data() {
        return [{ tag: "long", name: "A folder with a very long name that no pane is wide enough for", right: false },
                { tag: "right-to-left", name: "مجلد باسم طويل جدا لا يتسع له أي جزء من النافذة على الإطلاق", right: true },
                { tag: "markup", name: "<b>Not bold</b> <img src='x'> and a good deal more text", right: false }]
    }

    function test_names_that_do_not_fit(data) {
        const host = make("", { width: Theme.folderPaneMin })
        host.folders.setProperty(4, "name", data.name)
        const inbox = tree(host).contentItem.itemAtIndex(4)
        const name = part(inbox, "folderName")
        compare(name.text, data.name)
        verify(name.truncated)
        compare(name.effectiveHorizontalAlignment, Text.AlignLeft)
        const count = part(inbox, "folderCount")
        verify(name.mapToItem(inbox, name.width, 0).x <= count.mapToItem(inbox, 0, 0).x)
    }

    function test_a_tree_taller_than_the_pane_scrolls_with_the_keys() {
        const host = make("", { height: 300 })
        tree(host).forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_End)
        const view = tree(host).contentItem
        const last = view.itemAtIndex(view.count - 1)
        verify(last.y + last.height <= view.contentY + view.height + 0.5)
        keyClick(Qt.Key_Home)
        verify(view.itemAtIndex(0).y >= view.contentY)
    }

    function test_accessibility() {
        const host = make()
        compare(tree(host).Accessible.role, Accessible.Tree)
        compare(tree(host).Accessible.name, "Folders")
        const inbox = row(host, "Inbox")
        compare(inbox.Accessible.role, Accessible.TreeItem)
        compare(inbox.Accessible.name, "Inbox, 7 unread")
        verify(inbox.Accessible.selected)
        verify(!row(host, "Work").Accessible.selectable)
        row(host, "Archive").Accessible.pressAction()
        verify(row(host, "Archive").current)
        row(host, "Projects").Accessible.toggleAction()
        verify(!row(host, "Projects").expanded)
        row(host, "Personal").Accessible.pressAction()
        verify(row(host, "Personal").expanded)
    }

    // --- An account with labels (DESIGN §3.36) --------------------------------------------------------

    function test_labels() {
        const host = make("labels")
        const heading = row(host, "Labels")
        compare(heading.Accessible.role, Accessible.Heading)
        compare(heading.Accessible.name, "Labels")
        compare(heading.Accessible.focusable, false)
        verify(part(heading, "folderHeading").visible)
        verify(heading.height > 0 && heading.height < 2 * Theme.folderRowHeight)
        const travel = row(host, "Travel")
        const norway = row(host, "Norway")
        compare(travel.Accessible.role, Accessible.TreeItem)
        verify(part(travel, "labelDot").visible)
        compare(part(travel, "labelDot").colour, "blue")
        compare(part(norway, "labelDot").x - part(travel, "labelDot").x, Theme.folderIndentStep)
        verify(!part(row(host, "Inbox"), "labelDot").visible)
        // The name starts behind its dot.
        const name = part(travel, "folderName")
        const dot = part(travel, "labelDot")
        verify(name.x >= dot.x + dot.width)
        compare(row(host, "Family").Accessible.name, "Family, 2 unread")
    }

    function test_the_keys_pass_over_the_heading_of_the_labels() {
        const host = make("labels")
        tree(host).forceActiveFocus(Qt.TabFocusReason)
        walk(host, "Family", Qt.Key_Down)
        keyClick(Qt.Key_Up)
        compare(at(host), "Sent Items")
        keyClick(Qt.Key_Down)
        compare(at(host), "Family")
        keyClick(Qt.Key_Return)
        verify(host.folders.get(host.folders.currentRow).name === "Family")
        verify(row(host, "Family").Accessible.selected)
        // A click on the heading opens nothing, and there is no menu for it.
        const menu = spy(host.pane, "menuRequested")
        host.folders.calls = []
        mouseClick(row(host, "Labels"))
        mouseClick(row(host, "Labels"), 20, 4, Qt.RightButton)
        compare(host.folders.calls.filter(call => call.startsWith("openRow")), [])
        compare(menu.count, 0)
    }

    function test_a_deep_label_keeps_room_for_its_name() {
        const host = make("labels")
        const at = host.folders.count - 1
        host.folders.setProperty(at, "depth", 30)
        const deep = row(host, "Norway")
        tryVerify(() => part(deep, "folderName").width > deep.width / 4)
    }
}
