import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The pickers of M4 (DESIGN §3.13): folders, categories and their management, dates and times.
TestCase {
    id: tests

    name: "Pickers"
    width: 1000
    height: 760
    visible: true
    when: windowShown

    Component {
        id: scene

        Item {
            id: window

            property alias folder: folder
            property alias category: category
            property alias manage: manage
            property alias times: times
            property alias folders: folders
            property alias categories: categories
            property alias choices: choices
            property alias before: before
            property alias anchor: anchor
            property int managed: 0

            width: tests.width
            height: tests.height

            Core.FolderPicker { id: folders }
            Core.CategoryPicker { id: categories }
            Core.TimeChoices { id: choices }

            Button { id: before; x: 20; y: 20; text: "Before" }
            Button { id: anchor; x: 480; y: 20; text: "Anchor" }

            PickersFolder { id: folder; picker: folders }
            PickersCategories { id: category; picker: categories; onManageRequested: ++window.managed }
            PickersManage { id: manage; picker: categories }
            PickersTimes { id: times; picker: choices }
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

    function type(text: string) {
        for (const letter of text)
            keyClick(letter)
    }

    function part(popup: var, name: string): Item {
        tryVerify(() => findChild(popup.contentItem, name) !== null, 2000, name)
        return findChild(popup.contentItem, name)
    }

    // --- Folders ------------------------------------------------------------------------------------

    function openFolders(w: var) {
        w.folder.show("move", w.anchor, true)
        tryCompare(w.folder, "opened", true)
        verify(part(w.folder, "folderField").activeFocus)
    }

    function test_folder_by_keyboard() {
        const w = open()
        openFolders(w)
        compare(w.folder.name, "Move to a folder")
        keyClick(Qt.Key_Down)
        compare(w.folders.markedRow, 1)
        type("rep")
        compare(w.folders.query, "rep")
        compare(w.folders.count, 3)
        const row = part(w.folder, "folder-0")
        verify(row.marked)
        compare(row.keys, "Enter")
        compare(findChild(row, "matchedRun").text, "rep")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(w.folder, "visible", false)
        compare(w.folders.calls.slice(-2), ["choose 1", "close"])
        verify(w.before.activeFocus && w.before.visualFocus)
    }

    function test_folder_by_pointer() {
        const w = open()
        w.folder.show("move", w.anchor, false)
        tryCompare(w.folder, "opened", true)
        mouseClick(part(w.folder, "folder-2"))
        tryCompare(w.folder, "visible", false)
        verify(w.folders.calls.includes("choose 2"))
        verify(w.before.activeFocus)
        compare(w.before.visualFocus, false)
    }

    function test_folder_opens_under_its_button_or_on_top() {
        const w = open()
        openFolders(w)
        const at = w.folder.contentItem.mapToItem(w, 0, 0)
        verify(at.y > w.anchor.y + w.anchor.height)
        fuzzyCompare(at.x + w.folder.contentItem.width / 2, w.anchor.x + w.anchor.width / 2, 1)
        w.folder.close()
        tryCompare(w.folder, "visible", false)
        w.anchor.visible = false
        openFolders(w)
        compare(w.folder.y, Theme.paletteTop)
        w.folder.close()
        tryCompare(w.folder, "visible", false)
        w.folder.show("go-to", null, true)
        tryCompare(w.folder, "opened", true)
        compare(w.folder.name, "Go to a folder")
    }

    function test_no_folder_offers_to_create_it() {
        const w = open()
        openFolders(w)
        type("zzz")
        compare(part(w.folder, "folderNone").text, "No folder matches “zzz”.")
        // A ListView counts its rows when it is laid out, before the next picture is drawn.
        tryCompare(part(w.folder, "folderList"), "visible", false)
        verify(part(w.folder, "folderCreate").marked)
        keyClick(Qt.Key_Return)
        compare(w.folders.page, "create")
        tryVerify(() => part(w.folder, "newFolderName").input.activeFocus)
        compare(part(w.folder, "newFolderName").text, "zzz")
    }

    function test_enter_on_the_line_under_the_folders() {
        const w = open()
        openFolders(w)
        type("rep")
        for (let at = 0; at < 3; ++at)
            keyClick(Qt.Key_Down)
        verify(w.folders.createMarked)
        keyClick(Qt.Key_Enter, Qt.ControlModifier)
        compare(w.folders.page, "folders", "only Enter itself")
        keyClick(Qt.Key_Enter)
        compare(w.folders.page, "create")
    }

    // The list says its marked row itself; when it is gone, the panel does.
    function test_nothing_found_is_said_data() {
        return [{ tag: "folders", what: "folder", list: "folderList" },
                { tag: "categories", what: "category", list: "categoryList" }]
    }

    function test_nothing_found_is_said(data) {
        const w = open()
        const popup = w[data.what]
        if (data.what === "folder")
            popup.show("move", w.anchor, true)
        else
            popup.show(w.anchor, true)
        tryCompare(popup, "opened", true)
        const said = []
        popup.announced.connect(text => said.push(text))
        type("zz")
        tryCompare(part(popup, data.list), "visible", false)
        type("z")
        compare(said.slice(-1), ["No " + data.what + " matches “zzz”. Create “zzz”…"])
        for (let at = 0; at < 3; ++at)
            keyClick(Qt.Key_Backspace)
        tryCompare(part(popup, data.list), "visible", true)
        const before = said.length
        keyClick(Qt.Key_Down)
        compare(said.length, before, "a row of the list is the list's to say")
    }

    function test_create_a_folder() {
        const w = open()
        openFolders(w)
        type("rep")
        mouseClick(part(w.folder, "folderCreate"))
        const name = part(w.folder, "newFolderName")
        tryVerify(() => name.input.activeFocus)
        compare(name.text, "rep")
        compare(w.folder.name, "New folder")
        name.text = "Clients"
        keyClick(Qt.Key_Return)
        compare(name.problem, "There is already a folder called Clients here.")
        verify(w.folder.opened)
        // Choosing the place keeps the name that was typed.
        mouseClick(part(w.folder, "newFolderPlace"))
        compare(w.folders.page, "inside")
        tryVerify(() => part(w.folder, "folderField").activeFocus)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        compare(w.folders.page, "create")
        compare(name.text, "Clients")
        compare(w.folders.newPlace, "Archive")
        name.text = "Offsite"
        mouseClick(part(w.folder, "pickerAct"))
        tryCompare(w.folder, "visible", false)
        verify(w.folders.calls.includes("create Offsite"))
    }

    function test_esc_goes_back_a_step_then_closes() {
        const w = open()
        openFolders(w)
        w.folders.startCreate()
        w.folders.choosePlace()
        keyClick(Qt.Key_Escape)
        compare(w.folders.page, "create")
        keyClick(Qt.Key_Escape)
        compare(w.folders.page, "folders")
        tryVerify(() => part(w.folder, "folderField").activeFocus)
        verify(w.folder.opened)
        keyClick(Qt.Key_Escape)
        tryCompare(w.folder, "visible", false)
        verify(w.before.activeFocus)
    }

    function test_tab_stays_in_the_panel() {
        const w = open()
        openFolders(w)
        w.folders.startCreate()
        for (let step = 0; step < 8; ++step) {
            keyClick(Qt.Key_Tab)
            verify(w.folder.activeFocus, "after " + (step + 1))
        }
    }

    function test_ten_thousand_folders() {
        const w = open()
        w.folders.many(10000)
        const before = Date.now()
        openFolders(w)
        const list = part(w.folder, "folderList")
        compare(list.count, 10003)
        const made = () => list.contentItem.children.filter(child => child.index !== undefined).length
        verify(made() < 60, "only the rows on screen exist: " + made())
        for (let step = 0; step < 50; ++step)
            keyClick(Qt.Key_PageDown)
        verify(w.folders.markedRow > 400)
        const row = part(w.folder, "folder-" + w.folders.markedRow)
        const at = row.mapToItem(list, 0, 0).y
        verify(at >= 0 && at + row.height <= list.height + 1, "the marked row is on screen")
        verify(made() < 60)
        verify(Date.now() - before < 5000)
    }

    function test_long_and_right_to_left_names() {
        const w = open()
        w.folders.recent = []
        w.folders.tree = [["A folder with a name that goes on and on and on and on", "Another long one", 0],
                          ["تقارير الربع الأخير من العام", "مشاريع", 9]]
        openFolders(w)
        for (const name of ["folder-0", "folder-1"]) {
            const words = findChild(part(w.folder, name), "rowName")
            verify(words.width > 0 && words.x + words.width <= part(w.folder, name).width)
        }
        w.folders.search("تق")
        const found = part(w.folder, "folder-0")
        compare(findChild(found, "matchedRun"), null, "joined letters are not cut")
        compare(findChild(found, "plainRun").text, "تقارير الربع الأخير من العام")
    }

    function test_low_window_and_large_text() {
        Session.textScale = 1.5
        const w = open()
        w.folders.many(100)
        openFolders(w)
        const at = w.folder.background.mapToItem(null, 0, 0)
        verify(at.y >= 0 && at.y + w.folder.height <= tests.height)
    }

    // --- Categories ---------------------------------------------------------------------------------

    function openCategories(w: var) {
        w.category.show(w.anchor, true)
        tryCompare(w.category, "opened", true)
        verify(part(w.category, "categoryField").activeFocus)
    }

    function test_categories_by_keyboard() {
        const w = open()
        openCategories(w)
        keyClick(Qt.Key_Space)
        compare(w.categories.get(0).box, "on")
        compare(part(w.category, "categoryField").text, "")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        compare(w.categories.get(1).box, "on")
        verify(w.category.opened, "it stays for the next one")
        type("wait")
        keyClick(Qt.Key_Space)
        compare(part(w.category, "categoryField").text, "wait ", "a space while typing is a space")
        keyClick(Qt.Key_Escape)
        tryCompare(w.category, "visible", false)
        verify(w.before.activeFocus)
    }

    function test_categories_of_several() {
        const w = open()
        w.categories.several()
        openCategories(w)
        const row = part(w.category, "category-0")
        compare(findChild(row, "categoryBox").value, CheckMark.Some)
        compare(row.trailing, "3 of 12")
        compare(row.Accessible.checkStateMixed, true)
        mouseClick(row)
        compare(findChild(row, "categoryBox").value, CheckMark.On)
        compare(row.trailing, "all 12")
    }

    function test_new_category() {
        const w = open()
        openCategories(w)
        type("offsite")
        compare(part(w.category, "categoryNone").text, "No category matches “offsite”.")
        keyClick(Qt.Key_Return)
        const name = part(w.category, "newCategoryName")
        tryVerify(() => name.input.activeFocus)
        compare(name.text, "offsite")
        name.text = "Travel"
        keyClick(Qt.Key_Return)
        compare(name.problem, "There is already a category called Travel.")
        name.text = "Offsite"
        const colours = part(w.category, "newCategoryColours")
        colours.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Right)
        compare(w.categories.newColour, "olive")
        compare(part(w.category, "colourName").text, "Colour: olive")
        mouseClick(part(w.category, "pickerAct"))
        tryCompare(w.category, "visible", false)
        verify(w.categories.calls.includes("create Offsite"))
    }

    function test_manage_from_the_picker() {
        const w = open()
        openCategories(w)
        for (let step = 0; step < 6; ++step)
            keyClick(Qt.Key_Down)
        verify(part(w.category, "categoryManage").marked)
        keyClick(Qt.Key_Return)
        compare(w.managed, 1)
        tryCompare(w.category, "visible", false)
        verify(w.before.activeFocus)
    }

    function openManage(w: var) {
        w.manage.show(true)
        tryCompare(w.manage, "opened", true)
        verify(part(w.manage, "manageList").activeFocus)
    }

    function test_manage_recolours_by_keyboard() {
        const w = open()
        openManage(w)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        const panel = findChild(w.manage, "manageColours")
        tryCompare(panel, "opened", true)
        keyClick(Qt.Key_Right)
        compare(w.categories.calls.slice(-1), ["recolour 1 teal"])
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        verify(w.manage.opened)
        verify(part(w.manage, "manageList").activeFocus)
    }

    function test_manage_deletes_and_keeps_the_place() {
        const w = open()
        openManage(w)
        const list = part(w.manage, "manageList")
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Delete)
        compare(w.categories.calls.slice(-1), ["deleteCategory 4"])
        compare(list.count, 4)
        verify(list.activeFocus)
        verify(list.currentIndex >= 0 && list.currentIndex < 4)
        while (list.count > 0) {
            keyClick(Qt.Key_Home)
            keyClick(Qt.Key_Delete)
        }
        keyClick(Qt.Key_Delete)
        compare(list.count, 0)
    }

    function test_manage_creates() {
        const w = open()
        openManage(w)
        const button = part(w.manage, "manageCreate")
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const panel = findChild(w.manage, "manageNew")
        tryCompare(panel, "opened", true)
        compare(part(panel, "pickerAct").text, "Create")
        tryVerify(() => part(panel, "newCategoryName").input.activeFocus)
        type("new")
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        verify(w.categories.calls.includes("create new"))
        verify(w.manage.opened)
        tryVerify(() => button.activeFocus)
        keyClick(Qt.Key_Escape)
        tryCompare(w.manage, "visible", false)
        verify(w.before.activeFocus)
    }

    // --- Times --------------------------------------------------------------------------------------

    function test_snooze_menu() {
        const w = open()
        w.times.show("snooze", w.anchor, true)
        const menu = findChild(w.times, "timesMenu")
        tryCompare(menu, "opened", true)
        compare(menu.itemAt(1).text, "Tomorrow")
        compare(menu.itemAt(1).note, "Wed 08:00")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(menu, "visible", false)
        compare(w.choices.calls, ["open snooze", "choose tomorrow"])
        verify(w.before.activeFocus)
    }

    function test_flag_menu() {
        const w = open()
        const menu = findChild(w.times, "timesMenu")
        w.times.show("flag", w.anchor, true)
        tryCompare(menu, "opened", true)
        compare(findChild(menu.contentItem, "timeClear").visible, false)
        menu.close()
        tryCompare(menu, "visible", false)
        w.choices.canClear = true
        w.times.show("flag", w.anchor, true)
        tryCompare(menu, "opened", true)
        keyClick(Qt.Key_C)
        keyClick(Qt.Key_C)
        keyClick(Qt.Key_Return)
        compare(w.choices.calls.slice(-1), ["choose clear"])
    }

    function openDate(w: var, kind: string): var {
        const menu = findChild(w.times, "timesMenu")
        w.times.show(kind, w.anchor, true)
        tryCompare(menu, "opened", true)
        keyClick(Qt.Key_C)
        keyClick(Qt.Key_Return)
        const panel = findChild(w.times, "datePanel")
        tryCompare(panel, "opened", true)
        tryCompare(menu, "visible", false)
        tryVerify(() => part(panel, "dayGrid").activeFocus)
        return panel
    }

    function test_date_by_keyboard() {
        const w = open()
        const panel = openDate(w, "flag")
        compare(w.choices.date, "2026-12-18")
        for (const [key, date] of [[Qt.Key_Right, "2026-12-19"], [Qt.Key_Down, "2026-12-26"], [Qt.Key_Home, "2026-12-21"],
                                   [Qt.Key_End, "2026-12-27"], [Qt.Key_PageDown, "2027-01-27"], [Qt.Key_PageUp, "2026-12-27"],
                                   [Qt.Key_Up, "2026-12-20"], [Qt.Key_Left, "2026-12-19"]]) {
            keyClick(key)
            compare(w.choices.date, date)
        }
        compare(part(panel, "dateSummary").text, "Due Saturday 19 December")
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        compare(w.choices.calls.slice(-1), ["confirm"])
        tryVerify(() => w.before.activeFocus)
    }

    function test_date_by_pointer() {
        const w = open()
        const panel = openDate(w, "snooze")
        verify(!part(panel, "day-2026-12-10").enabled, "said to be unavailable")
        verify(part(panel, "day-2026-12-24").enabled)
        mouseClick(part(panel, "day-2026-12-10"))
        compare(w.choices.date, "2026-12-22", "a day gone by cannot be chosen")
        mouseClick(part(panel, "day-2026-12-24"))
        compare(w.choices.date, "2026-12-24")
        compare(part(panel, "previousMonth").enabled, false)
        mouseClick(part(panel, "nextMonth"))
        compare(part(panel, "monthTitle").text, "January 2027")
        verify(part(panel, "previousMonth").enabled)
    }

    function test_time() {
        const w = open()
        const panel = openDate(w, "snooze")
        const field = part(panel, "timeField")
        const confirm = part(panel, "dateConfirm")
        compare(field.text, "08:00")
        field.forceActiveFocus(Qt.TabFocusReason)
        field.selectAll()
        type("99")
        verify(field.invalid)
        compare(confirm.enabled, false)
        compare(part(panel, "dateSummary").text, "Type a time like 08:00.")
        keyClick(Qt.Key_Return)
        verify(panel.opened)
        field.selectAll()
        type("9")
        compare(w.choices.time, "09:00")
        compare(field.text, "9", "what is being typed stays")
        verify(confirm.enabled)
        part(panel, "dayGrid").forceActiveFocus()
        compare(field.text, "09:00")
        mouseClick(confirm)
        tryCompare(panel, "visible", false)
    }

    function test_date_esc_goes_back_to_the_menu() {
        const w = open()
        const panel = openDate(w, "snooze")
        keyClick(Qt.Key_Escape)
        const menu = findChild(w.times, "timesMenu")
        tryCompare(menu, "opened", true)
        tryCompare(panel, "visible", false)
        keyClick(Qt.Key_Escape)
        tryCompare(menu, "visible", false)
        tryVerify(() => w.before.activeFocus)
    }

    function test_date_alone_from_the_palette() {
        const w = open()
        w.times.showDate("snooze", null, true)
        const panel = findChild(w.times, "datePanel")
        tryCompare(panel, "opened", true)
        compare(panel.y, Theme.paletteTop)
        w.choices.confirm()
        tryCompare(panel, "visible", false)
        tryVerify(() => w.before.activeFocus)
    }

    function test_reduced_motion() {
        Session.reduceMotion = true
        const w = open()
        openFolders(w)
        keyClick(Qt.Key_Escape)
        tryCompare(w.folder, "visible", false)
        verify(w.before.activeFocus)
    }

    // --- The 25 colours -----------------------------------------------------------------------------

    function luminance(colour: color): real {
        const part = (value) => value <= 0.04045 ? value / 12.92 : Math.pow((value + 0.055) / 1.055, 2.4)
        return 0.2126 * part(colour.r) + 0.7152 * part(colour.g) + 0.0722 * part(colour.b)
    }

    Component {
        id: dot

        CategoryDot {}
    }

    function test_every_colour_has_a_dot_that_shows() {
        const w = open()
        compare(w.categories.colours.length, 25)
        const mark = createTemporaryObject(dot, tests)
        for (const dark of [true, false]) {
            Session.dark = dark
            for (const one of w.categories.colours) {
                mark.colour = one.colour
                verify(mark.known, one.colour)
                for (const ground of [Theme.window, Theme.pane, Theme.raised]) {
                    const [low, high] = [luminance(mark.color), luminance(ground)].sort((a, b) => a - b)
                    verify((high + 0.05) / (low + 0.05) >= 3, one.colour + (dark ? " dark" : " light"))
                }
            }
        }
        mark.colour = "no such colour"
        compare(mark.known, false)
        verify(mark.border.width > 0, "a ring")
    }
}
