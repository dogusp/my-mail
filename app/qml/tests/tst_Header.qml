import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The main window's header (DESIGN §3.1): what stands where at each width and text size, the search that gives
// way to a button, and the main menu.
TestCase {
    id: testCase

    name: "Header"
    width: 1400
    height: 500
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        FocusScope {
            id: host

            property int visibility: Window.Windowed
            property alias header: header
            property alias search: search
            property alias commands: commands
            property alias actions: actions
            property alias host: actionsHost
            property alias other: other

            function showMinimized() {}
            function showMaximized() {}
            function showNormal() {}
            function close() {}

            width: 1280
            height: 500

            Core.Commands { id: commands }
            Core.Search { id: search }
            Core.Actions { id: actions }
            Core.FolderPicker { id: folderPicker }
            Core.CategoryPicker { id: categoryPicker }
            Core.TimeChoices { id: timeChoices }
            Core.MeetingProposal { id: meetingProposal }
            Core.CommandPalette { id: commandPalette }
            Core.Shortcuts { id: shortcuts }
            Core.MessageSource { id: messageSource }

            MainHeader {
                id: header

                // Inside the frame's line, as in the window.
                x: 1
                width: parent.width - 2
                hostWindow: host
                commands: commands
                foldersShown: true
                search: search
                menuOpen: actionsHost.mainMenuOpen
                onMenuRequested: (byKeyboard) => actionsHost.toggleMainMenu(menuButton, byKeyboard)
                onBackRequested: other.forceActiveFocus(Qt.TabFocusReason)
            }

            TextButton {
                id: other

                y: 400
                text: "Elsewhere"
            }

            ActionsHost {
                id: actionsHost

                anchors.fill: parent
                commands: commands
                actions: actions
                folderPicker: folderPicker
                categoryPicker: categoryPicker
                timeChoices: timeChoices
                meetingProposal: meetingProposal
                commandPalette: commandPalette
                shortcuts: shortcuts
                messageSource: messageSource
                anchorFor: () => null
                folderAt: () => -1
            }
        }
    }
    Component { id: spyComponent; SignalSpy {} }

    function init() {
        Session.reset()
    }

    function cleanup() {
        Session.reset()
    }

    function make(properties) {
        const host = createTemporaryObject(hostComponent, testCase, properties ?? {})
        waitForRendering(host)
        return host
    }

    function box(host, name) {
        const item = findChild(host, name)
        verify(item, name)
        return item.mapToItem(host, 0, 0, item.width, item.height)
    }

    // --- Widths ---------------------------------------------------------------------------------------------

    function test_what_stands_at_each_width_data() {
        return [{ tag: "1280", width: 1280, scale: 1, field: 460, title: true, panes: true },
                { tag: "1280 ×1.5", width: 1280, scale: 1.5, field: 460, title: true, panes: true },
                { tag: "1044", width: 1044, scale: 1, field: 460, title: true, panes: true },
                { tag: "1044 ×1.5", width: 1044, scale: 1.5, field: 460, title: true, panes: true },
                { tag: "740", width: 740, scale: 1, field: 250, title: true, panes: true },
                { tag: "740 ×1.5", width: 740, scale: 1.5, field: 250, title: true, panes: true },
                { tag: "739", width: 739, scale: 1, field: 300, title: false, panes: false },
                { tag: "500", width: 500, scale: 1, field: 292, title: false, panes: false },
                { tag: "500 ×1.5", width: 500, scale: 1.5, field: 0, title: false, panes: false }]
    }

    function test_what_stands_at_each_width(data) {
        Session.textScale = data.scale
        const host = make({ width: data.width })
        compare(findChild(host, "headerTitle").visible, data.title)
        compare(findChild(host, "readingToggle").visible, data.panes)
        const field = findChild(host, "searchField")
        compare(field.visible, data.field > 0)
        compare(findChild(host, "searchButton").visible, data.field === 0)
        if (data.field > 0)
            compare(field.width, data.field)
        // Nothing covers another, and nothing is left out at the right.
        const names = ["folderToggle", "headerTitle", "searchField", "searchButton", "readingToggle", "mainMenuButton",
                       "minimiseButton", "maximiseButton", "closeButton"].filter(name => findChild(host, name).visible)
        for (let at = 1; at < names.length; ++at)
            verify(box(host, names[at - 1]).right <= box(host, names[at]).left, names[at - 1] + " | " + names[at])
        verify(box(host, "closeButton").right <= data.width)
        compare(box(host, "folderToggle").x, 1 + 8)
        if (data.width >= 740)
            compare(box(host, "searchField").x + field.width / 2, data.width / 2, "in the middle")
    }

    function test_the_distances_at_the_right_end() {
        const host = make()
        const circle = findChild(findChild(host, "minimiseButton"), "circle").mapToItem(host, 0, 0)
        const menu = box(host, "mainMenuButton")
        compare(circle.x - menu.right, 10)
        compare(menu.x - box(host, "readingToggle").right, 2)
    }

    // The desktop draws the title bar: no name and no window buttons, and the menu at the edge.
    function test_with_the_desktop_s_title_bar() {
        Session.ownTitleBar = false
        const host = make()
        for (const name of ["headerTitle", "windowButtons"])
            verify(!findChild(host, name).visible, name)
        for (const name of ["folderToggle", "searchField", "readingToggle", "mainMenuButton"])
            verify(findChild(host, name).visible, name)
        compare(box(host, "mainMenuButton").right, host.width - 1 - 10)
        compare(host.header.height, 44)
    }

    function test_names_and_keys() {
        const host = make()
        const toggle = findChild(host, "readingToggle")
        compare(toggle.Accessible.name, "Hide the reading pane")
        compare(toggle.toolTipText, "Hide the reading pane (Ctrl+Shift+B)")
        host.header.readingShown = false
        compare(toggle.Accessible.name, "Show the reading pane")
        const asked = createTemporaryObject(spyComponent, testCase, { target: host.header, signalName: "readingToggled" })
        mouseClick(toggle)
        compare(asked.count, 1)
        host.header.hasReadingPane = false
        verify(!toggle.visible, "the calendar has none")
        const menu = findChild(host, "mainMenuButton")
        compare(menu.toolTipText, "Main menu (F10)")
        compare(menu.Accessible.role, Accessible.ButtonMenu)
    }

    // --- The search without room for its field ---------------------------------------------------------

    function test_the_search_covers_a_header_without_room() {
        Session.textScale = 1.5
        const host = make({ width: 500 })
        host.other.forceActiveFocus(Qt.TabFocusReason)
        const field = findChild(host, "searchField")
        const button = findChild(host, "searchButton")
        compare(button.toolTipText, "Search (Ctrl+E)")
        mouseClick(button)
        verify(field.visible && field.activeFocus)
        verify(box(host, "closeSearch").right <= box(host, "searchField").left)
        verify(field.width > 400)
        verify(box(host, "searchField").top >= 0 && field.height < host.header.height, "it stays inside the header")
        for (const name of ["folderToggle", "mainMenuButton", "windowButtons", "searchButton"])
            verify(!findChild(host, name).visible, name)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !field.visible && button.visible)
        verify(host.other.activeFocus)
        // While something is searched for it stays, wherever the keyboard goes.
        host.header.focusSearch(Qt.ShortcutFocusReason)
        host.search.setText("budget")
        host.other.forceActiveFocus(Qt.TabFocusReason)
        wait(20)
        verify(field.visible)
        const close = findChild(host, "closeSearch")
        compare(close.Accessible.name, "Close the search")
        mouseClick(close)
        verify(!host.search.active)
        tryVerify(() => !field.visible)
        // Ended from the results, where the keyboard is.
        host.header.focusSearch(Qt.ShortcutFocusReason)
        host.search.setText("budget")
        host.other.forceActiveFocus(Qt.TabFocusReason)
        host.search.close()
        verify(!host.search.active)
        tryVerify(() => !field.visible && button.visible)
        // Left empty, it goes too.
        mouseClick(button)
        verify(field.visible)
        host.other.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => !field.visible)
        // More room again: the field is there as always.
        host.width = 1000
        verify(field.visible && !button.visible)
        verify(!close.visible)
    }

    // --- The main menu -----------------------------------------------------------------------------------

    readonly property list<string> lines: ["sync-now", "command-palette", "automatic-replies", "import-export", "open-settings", "shortcuts", "new-version", "about"]

    function chosenLine(host) {
        const menu = host.host.mainMenu
        return menu.currentIndex < 0 ? "" : menu.itemAt(menu.currentIndex).entry.command
    }

    function test_the_main_menu_opened_with_a_click() {
        const host = make()
        host.other.forceActiveFocus(Qt.TabFocusReason)
        const button = findChild(host, "mainMenuButton")
        const menu = host.host.mainMenu
        mouseClick(button)
        tryVerify(() => menu.opened)
        verify(button.down, "it keeps the look of being pressed")
        compare(menu.width, 276)
        compare(chosenLine(host), "", "nothing is marked")
        const place = menu.contentItem.mapToItem(host, 0, 0)
        fuzzyCompare(place.x - menu.leftPadding + menu.width, box(host, "mainMenuButton").right, 1, "in line")
        const texts = []
        for (let at = 0; at < menu.count; ++at) {
            const item = menu.itemAt(at)
            if (!item.entry)
                continue
            texts.push(item.text)
            compare(findChild(item, "itemIcon").glyph, item.entry.icon)
        }
        compare(texts, ["Sync now", "Command palette…", "Automatic replies…", "Import and export…", "Settings", "Keyboard shortcuts",
                        "Check for a new version…", "About my-mail"])
        mouseClick(button)
        tryVerify(() => !menu.visible)
        verify(!button.down)
        verify(host.other.activeFocus, "where it was")
        mouseClick(button)
        tryVerify(() => menu.opened)
        mouseClick(findChild(menu.contentItem, "menu-sync-now"))
        compare(host.commands.calls, ["sync-now"])
        tryVerify(() => host.other.activeFocus && !menu.visible)
        // A press elsewhere closes it.
        mouseClick(button)
        tryVerify(() => menu.opened)
        mouseClick(host, 300, 300)
        tryVerify(() => !menu.visible)
    }

    function test_the_main_menu_from_the_keyboard() {
        const host = make()
        const menu = host.host.mainMenu
        host.other.forceActiveFocus(Qt.TabFocusReason)
        host.header.menuRequested(true)
        tryVerify(() => menu.opened)
        compare(chosenLine(host), "sync-now")
        for (const line of lines.slice(1)) {
            keyClick(Qt.Key_Down)
            compare(chosenLine(host), line)
        }
        keyClick(Qt.Key_Home)
        compare(chosenLine(host), "sync-now")
        keyClick(Qt.Key_End)
        compare(chosenLine(host), "about")
        keyClick(Qt.Key_Up)
        compare(chosenLine(host), "new-version")
        keyClick(Qt.Key_Up)
        compare(chosenLine(host), "shortcuts")
        keyClick(Qt.Key_S)
        verify(["sync-now", "open-settings"].includes(chosenLine(host)), "a first letter")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menu.visible)
        verify(host.other.activeFocus)
        host.header.menuRequested(true)
        tryVerify(() => menu.opened)
        keyClick(Qt.Key_F10)
        tryVerify(() => !menu.visible)
        verify(host.other.activeFocus)
        // From its own button the keyboard comes back to it.
        const button = findChild(host, "mainMenuButton")
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => menu.opened)
        compare(chosenLine(host), "sync-now")
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Return)
        tryCompare(host.commands, "calls", ["about"])
        tryVerify(() => button.activeFocus)
    }

    function test_an_entry_that_rests_is_passed_over() {
        const host = make()
        host.actions.place = "signed-out"
        const menu = host.host.mainMenu
        host.header.menuRequested(true)
        tryVerify(() => menu.opened)
        compare(chosenLine(host), "command-palette")
        const rests = findChild(menu.contentItem, "menu-sync-now")
        verify(!rests.enabled)
        verify(Qt.colorEqual(findChild(rests, "itemIcon").color, Theme.faint))
        keyClick(Qt.Key_Home)
        compare(chosenLine(host), "command-palette")
        mouseClick(rests)
        compare(host.commands.calls, [])
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menu.visible)
    }

    // The header is covered by the search: F10 opens the menu all the same.
    function test_the_main_menu_over_the_search() {
        Session.textScale = 1.5
        const host = make({ width: 500 })
        host.header.focusSearch(Qt.ShortcutFocusReason)
        const menu = host.host.mainMenu
        host.header.menuRequested(true)
        tryVerify(() => menu.opened)
        const at = menu.contentItem.mapToItem(host, 0, 0)
        verify(at.x >= 0 && at.x + menu.contentItem.width <= host.width)
        verify(at.y >= host.header.height)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menu.visible)
        verify(findChild(host, "searchField").activeFocus)
    }
}
