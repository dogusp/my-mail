import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The search: the box with its recent searches, the results, the filters and the dates, and the marks
// in a message (DESIGN §3.16; ARCHITECTURE §9.10).
TestCase {
    id: testCase

    name: "Search"
    width: 900
    height: 760
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        Rectangle {
            id: host

            property alias search: search
            property alias dates: dates
            property alias view: view
            property alias box: box
            property alias results: results
            property int closed: 0
            property int opened: 0

            width: 880
            height: 740
            color: Theme.window

            Core.Search {
                id: search

                recents: ["from:nadia has:attachment", "budget", "release notes"]
            }
            Core.SearchDates { id: dates }
            Core.MainView { id: view }

            TextInput {
                objectName: "elsewhere"
                y: 700
                width: 100
                height: 20
            }
            SearchBox {
                id: box

                x: 200
                y: 7
                width: 460
                search: search
                keys: "Ctrl E"
                onResultsRequested: results.focusResults(Qt.TabFocusReason)
                onBackRequested: host.closed += 1
            }
            SearchResults {
                id: results

                y: 44
                width: 384
                height: 640
                visible: search.active
                search: search
                dates: dates
                mainView: view
                onBoxRequested: box.focusField(Qt.TabFocusReason)
                onMessageRequested: host.opened += 1
                onBackRequested: host.closed += 1
            }
        }
    }

    Component {
        id: marksComponent

        Item {
            property alias edit: edit
            property alias bands: bands

            width: 200
            height: 200

            MarkBands {
                id: bands

                anchors.fill: edit
                target: edit
            }
            TextEdit {
                id: edit

                width: 160
                readOnly: true
                wrapMode: TextEdit.Wrap
                textFormat: Text.PlainText
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textLg
            }
        }
    }

    function make(filled: bool): var {
        const host = createTemporaryObject(hostComponent, testCase)
        if (filled)
            host.search.fill()
        waitForRendering(host)
        host.search.calls = []
        return host
    }

    function part(owner: var, name: string): var {
        const found = findChild(owner, name)
        verify(found, name)
        return found
    }

    // What was asked of the core, without what the list tells it while it is laid out.
    function asked(host: var): var {
        return host.search.calls.filter(call => !call.startsWith("showRows"))
    }

    function type(words: string) {
        for (const letter of words)
            keyClick(letter)
    }

    // --- The box ---

    function test_typing_searches_after_a_moment_and_once() {
        const host = make(false)
        host.box.focusField(Qt.ShortcutFocusReason)
        type("budget")
        compare(asked(host), [])
        tryVerify(() => asked(host).length > 0)
        compare(asked(host), ["setText budget"])
        verify(host.search.active)
        // Nothing pending: Enter goes to the results.
        keyClick(Qt.Key_Return)
        verify(part(host.results, "resultsControl").activeFocus)
        compare(host.search.currentRow, 0)
    }

    function test_enter_searches_at_once() {
        const host = make(false)
        host.box.focusField(Qt.ShortcutFocusReason)
        type("mara")
        keyClick(Qt.Key_Return)
        compare(asked(host), ["setText mara"])
        wait(Theme.searchDebounce * 2)
        compare(asked(host).length, 1)
        verify(part(host.box, "searchBoxField").activeFocus)
    }

    function test_an_unchanged_text_is_not_searched_again() {
        const host = make(true)
        host.box.focusField(Qt.ShortcutFocusReason)
        compare(part(host.box, "searchBoxField").selectedText, "budget")
        keyClick(Qt.Key_End)
        keyClick("s")
        keyClick(Qt.Key_Backspace)
        wait(Theme.searchDebounce * 2)
        compare(asked(host), [])
    }

    function test_escape_closes_and_gives_the_keyboard_back() {
        const host = make(true)
        host.box.focusField(Qt.ShortcutFocusReason)
        type("x")
        keyClick(Qt.Key_Escape)
        compare(asked(host), ["close"])
        compare(host.closed, 1)
        compare(part(host.box, "searchBoxField").text, "")
        wait(Theme.searchDebounce * 2)
        compare(asked(host), ["close"])
        verify(!host.box.recentsShown || part(host.box, "searchBoxField").activeFocus)
    }

    function test_the_clear_button() {
        const host = make(true)
        const clear = part(host.box, "searchClear")
        verify(clear.visible)
        mouseClick(clear)
        compare(asked(host), ["close"])
        verify(!clear.visible)
    }

    function test_the_keys_hint_goes_while_typing() {
        const host = make(false)
        const field = part(host.box, "searchBoxField")
        compare(field.keys, "Ctrl E")
        host.box.focusField(Qt.ShortcutFocusReason)
        compare(field.keys, "")
    }

    // --- Recent searches ---

    function test_recent_searches_by_keyboard() {
        const host = make(false)
        const field = part(host.box, "searchBoxField")
        host.box.focusField(Qt.ShortcutFocusReason)
        tryVerify(() => host.box.recentsShown)
        verify(field.activeFocus)
        compare(host.box.marked, 0)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        compare(host.box.marked, 2)
        keyClick(Qt.Key_Delete)
        compare(asked(host), ["removeRecent 2"])
        compare(host.box.marked, 1)
        keyClick(Qt.Key_Return)
        compare(asked(host), ["removeRecent 2", "useRecent 1"])
        compare(field.text, "budget")
        tryVerify(() => !host.box.recentsShown)
        verify(field.activeFocus)
    }

    function test_clear_recent_searches() {
        const host = make(false)
        host.box.focusField(Qt.ShortcutFocusReason)
        tryVerify(() => host.box.recentsShown)
        for (let at = 0; at < 6; ++at)
            keyClick(Qt.Key_Down)
        compare(host.box.marked, 3)
        // It is no search: Delete does nothing to it.
        keyClick(Qt.Key_Delete)
        compare(asked(host), [])
        keyClick(Qt.Key_Return)
        compare(asked(host), ["clearRecents"])
        tryVerify(() => !host.box.recentsShown)
    }

    function test_recent_searches_by_pointer() {
        const host = make(false)
        host.box.focusField(Qt.ShortcutFocusReason)
        const popup = part(host.box, "recentSearches")
        tryVerify(() => popup.opened)
        const remove = part(part(popup.contentItem, "recent0"), "removeRecent")
        compare(remove.Accessible.name, "Remove from:nadia has:attachment")
        mouseClick(remove)
        compare(asked(host), ["removeRecent 0"])
        tryVerify(() => host.search.recents.length === 2 && popup.opened)
        waitForRendering(popup.contentItem)
        mouseClick(part(part(popup.contentItem, "recent1"), "recentText"))
        compare(asked(host), ["removeRecent 0", "useRecent 1"])
    }

    function test_typing_and_leaving_hide_the_recent_searches() {
        const host = make(false)
        host.box.focusField(Qt.ShortcutFocusReason)
        tryVerify(() => host.box.recentsShown)
        type("b")
        tryVerify(() => !host.box.recentsShown)
        keyClick(Qt.Key_Backspace)
        tryVerify(() => host.box.recentsShown)
        part(host, "elsewhere").forceActiveFocus()
        tryVerify(() => !host.box.recentsShown)
    }

    function test_no_recent_searches_no_popup() {
        const host = make(false)
        host.search.recents = []
        host.box.focusField(Qt.ShortcutFocusReason)
        wait(50)
        verify(!host.box.recentsShown)
    }

    // --- The results ---

    function test_the_rows() {
        const host = make(true)
        compare(part(host.results, "resultsTitle").text, "Results for “budget”")
        compare(part(host.results, "resultsCount").text, "5")
        const first = part(host.results, "result0")
        compare(part(first, "resultWhen").text, "Mon · Inbox")
        verify(part(first, "resultCount").visible)
        verify(part(first, "resultFiles").visible)
        verify(part(part(first, "resultSubject"), "markedLine").visible)
        // In unread mail the subject is 600 as a whole; the preview still shows the words.
        const unread = part(host.results, "result1")
        verify(!part(part(unread, "resultSubject"), "markedLine").visible)
        verify(part(part(unread, "resultPreview"), "markedLine").visible)
        verify(first.Accessible.name.startsWith("Nadia Torres, Budget check for December"))
    }

    function test_the_keys_of_the_results() {
        const host = make(true)
        host.box.focusField(Qt.ShortcutFocusReason)
        keyClick(Qt.Key_Down)
        compare(host.search.currentRow, 0)
        keyClick(Qt.Key_Down)
        compare(host.search.currentRow, 1)
        keyClick(Qt.Key_End)
        compare(host.search.currentRow, 4)
        keyClick(Qt.Key_Return)
        compare(host.opened, 1)
        keyClick(Qt.Key_Home)
        keyClick(Qt.Key_Up)
        verify(part(host.box, "searchBoxField").activeFocus)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Escape)
        compare(host.closed, 1)
        verify(!host.search.active)
    }

    // The last result was deleted: the keyboard is where one goes on.
    function test_the_last_result_leaves_the_keyboard_in_the_results() {
        const host = make(true)
        host.results.focusResults(Qt.TabFocusReason)
        verify(host.results.activeFocus)
        host.search.clear()
        host.search.currentRow = -1
        host.search.state = "empty"
        tryVerify(() => {
            const now = host.Window.activeFocusItem
            return now && now.visible && now !== host.results && host.results.activeFocus
        })
    }

    function test_a_protected_message() {
        const host = make(true)
        const result = part(host.results, "result1")
        verify(!part(result, "lockMark").visible)
        host.search.setProperty(1, "locked", true)
        verify(part(result, "lockMark").visible)
        const preview = part(result, "resultPreview")
        host.search.setProperty(1, "sealed", true)
        verify(Qt.colorEqual(preview.color, Theme.textSoft))
        host.search.setProperty(1, "sealed", false)
        verify(Qt.colorEqual(preview.color, result.secondary))
    }

    function test_a_draft_of_this_computer() {
        const host = make(true)
        host.search.setProperty(1, "hereText", "On this computer")
        host.search.setProperty(1, "draft", true)
        const result = part(host.results, "result1")
        const here = part(result, "resultHere")
        const subject = part(result, "resultSubject")
        verify(here.visible && subject.x + subject.width <= here.x)
        verify(here.x + here.width <= part(result, "resultMarks").x)
        compare(here.color, Theme.muted)
        host.search.calls = []
        mouseClick(subject)
        compare(host.search.calls, ["selectRow 1", "openDraft 1"])
        compare(here.color, Theme.accentOn)
        result.windowActive = false
        compare(here.color, Theme.textSoft)
        // Enter writes on it, and the reading pane is not asked for.
        host.search.calls = []
        keyClick(Qt.Key_Return)
        verify(host.search.calls.includes("openDraft 1"))
        compare(host.opened, 0)
    }

    // The menu is about the row that was pointed at, and comes when the core has its message.
    function test_the_menu_of_a_result() {
        const host = make(true)
        const asked = []
        host.results.menuRequested.connect((item, at, byKeyboard) => asked.push([item.parent.objectName, byKeyboard]))
        mouseClick(part(part(host.results, "result2"), "resultSubject"), 4, 4, Qt.RightButton)
        compare(asked, [["result2", false]])
        compare(host.search.currentRow, 2)
        verify(!host.search.calls.some(call => call.startsWith("openDraft")), "a right-click opens no draft")
        verify(part(host.results, "resultsControl").activeFocus)
        keyClick(Qt.Key_Menu)
        keyClick(Qt.Key_F10, Qt.ShiftModifier)
        compare(asked.slice(1), [["result2", true], ["result2", true]])
        // It has to be fetched, and the keys go elsewhere meanwhile.
        host.search.fetching = true
        keyClick(Qt.Key_Menu)
        compare(asked.length, 3)
        host.search.menuReady(2)
        compare(asked.length, 4)
        keyClick(Qt.Key_Menu)
        part(host, "elsewhere").forceActiveFocus()
        host.search.menuReady(2)
        compare(asked.length, 4)
        // A person has none.
        host.search.fetching = false
        host.search.fillPeople()
        waitForRendering(host.results)
        mouseClick(part(part(host.results, "result0"), "resultBody"), 20, 20, Qt.RightButton)
        compare(asked.length, 4)
    }

    function test_people_above_messages() {
        const host = make(false)
        host.search.fillPeople()
        waitForRendering(host.results)
        const person = part(host.results, "result0")
        compare(part(person, "resultHeading").text, "People")
        compare(part(person, "resultBody").height, Theme.personRowHeight)
        verify(!part(part(host.results, "result1"), "resultHeading").visible)
        compare(part(part(host.results, "result2"), "resultHeading").text, "Messages")
        compare(person.Accessible.description, "Mail from Mara")
        mouseClick(part(person, "resultAction"))
        verify(host.search.calls.includes("mailFrom 0"))
        host.results.focusResults(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        verify(host.search.calls.includes("mailFrom 1"))
        compare(host.opened, 0)
    }

    function test_the_server() {
        const host = make(true)
        const button = part(host.results, "searchServer")
        verify(button.visible)
        mouseClick(button)
        verify(host.search.calls.includes("searchServer"))
        compare(part(host.results, "resultsFootText").text, "Searching Microsoft…")
        verify(!button.visible)
        host.search.fillServer()
        tryVerify(() => findChild(host.results, "result3") !== null)
        compare(part(part(host.results, "result3"), "resultHeading").text, "On the server · 2")
    }

    function test_nothing_found() {
        const host = make(false)
        host.search.fillNothing()
        waitForRendering(host.results)
        const empty = part(host.results, "resultsEmpty")
        verify(empty.visible)
        compare(part(empty, "emptyPictureTitle").text, "No results for “bugdet”")
        host.results.focusResults(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => asked(host).length > 0)
        compare(asked(host), ["searchServer"])
        verify(!part(empty, "emptyPictureAction").visible)
        // Without a button the keyboard goes to the filters.
        host.results.focusResults(Qt.TabFocusReason)
        verify(part(host.results, "filter-from").activeFocus)
    }

    // The only result is deleted, and brought back with Undo.
    function test_results_that_come_back_have_the_keyboard_again() {
        const host = make(true)
        const list = part(host.results, "resultsControl")
        waitForRendering(host.results)
        for (const goesOn of [false, true]) {
            host.search.state = "rows"
            tryVerify(() => list.visible)
            list.forceActiveFocus(Qt.TabFocusReason)
            host.search.state = "empty"
            const from = part(host.results, "filter-from")
            tryVerify(() => from.activeFocus || part(host.results, "emptyPictureAction").activeFocus)
            // The user takes it elsewhere meanwhile: there it stays.
            if (goesOn)
                part(host.results, "resultsSort").forceActiveFocus(Qt.TabFocusReason)
            host.search.state = "rows"
            wait(0)
            compare(list.activeFocus, !goesOn)
        }
    }

    function test_a_row_that_was_not_read_yet() {
        const host = make(true)
        host.search.setProperty(1, "loaded", false)
        waitForRendering(host.results)
        const row = part(host.results, "result1")
        verify(part(row, "resultPlaceholder").visible)
        compare(row.Accessible.name, "Getting this message…")
        compare(row.height, part(host.results, "result2").height)
    }

    function test_the_core_hears_what_is_on_screen() {
        const host = make(true)
        host.results.height = 300
        waitForRendering(host.results)
        const last = host.search.calls[host.search.calls.length - 1]
        verify(["showRows 0 1", "showRows 0 2"].includes(last), last)
        // The same rows are told once.
        const times = host.search.calls.length
        host.results.height = 301
        waitForRendering(host.results)
        compare(host.search.calls.length, times)
    }

    function test_sorting() {
        const host = make(true)
        const menu = part(host.results, "resultsMenu")
        mouseClick(part(host.results, "resultsSort"))
        tryVerify(() => menu.opened)
        verify(part(menu.contentItem, "sortNewest").marked)
        mouseClick(part(menu.contentItem, "sortBest"))
        verify(host.search.bestFirst)
    }

    function test_a_long_search_leaves_the_count() {
        const host = make(true)
        host.search.title = "Results for “a very long search with many words that goes on and on”"
        waitForRendering(host.results)
        const count = part(host.results, "resultsCount")
        verify(part(host.results, "resultsTitle").truncated)
        verify(count.x + count.width <= part(host.results, "resultsSort").x)
    }

    // --- The filters ---

    function test_filters_that_go_on_and_off() {
        const host = make(true)
        const chip = part(host.results, "filter-files")
        mouseClick(chip)
        verify(chip.active)
        compare(part(chip, "chipGlyph").glyph, "window-close")
        compare(part(chip, "chipMark").width, Theme.controlXs)
        compare(part(chip, "chipMark").radius, Theme.radiusRemove)
        verify(chip.Accessible.checked)
        mouseClick(chip)
        verify(!chip.active)
        compare(host.search.calls.filter(call => call.includes("Filter")), ["setFilter files", "clearFilter files"])
    }

    function test_a_filter_with_choices_by_keyboard() {
        const host = make(true)
        host.results.filters.go(0)
        verify(part(host.results, "filter-from").activeFocus)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Right)
        const chip = part(host.results, "filter-folder")
        verify(chip.activeFocus)
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Left)
        const from = part(host.results, "filter-from")
        verify(from.activeFocus)
        const menu = part(host.results, "filterMenu")
        keyClick(Qt.Key_Down)
        tryVerify(() => menu.opened)
        compare(part(menu.contentItem, "choice0").text, "Nadia Torres")
        compare(part(menu.contentItem, "choice1").note, "mara.lindqvist@example.com")
        tryVerify(() => part(menu.contentItem, "choice0").highlighted)
        keyClick(Qt.Key_Return)
        tryVerify(() => !menu.visible)
        compare(from.text, "From Nadia Torres")
        verify(from.active)
        tryVerify(() => from.activeFocus)
        keyClick(Qt.Key_Delete)
        compare(from.text, "From")
        verify(!from.active)
    }

    function test_only_the_date_has_between_two_dates() {
        const host = make(true)
        const menu = part(host.results, "filterMenu")
        mouseClick(part(host.results, "filter-folder"))
        tryVerify(() => menu.opened)
        verify(!part(menu.contentItem, "betweenDates").visible)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menu.visible)
        verify(host.search.active)
        mouseClick(part(host.results, "filter-date"))
        tryVerify(() => menu.opened)
        verify(part(menu.contentItem, "betweenDates").visible)
        compare(part(menu.contentItem, "choice3").text, "This year")
    }

    function test_a_filter_without_choices_says_so() {
        const host = make(true)
        host.search.choices.from = [[], []]
        const menu = part(host.results, "filterMenu")
        mouseClick(part(host.results, "filter-from"))
        tryVerify(() => menu.opened)
        const words = part(menu.contentItem, "filterNothing")
        compare(words.visible, host.search.choiceTexts.length === 0)
    }

    function test_between_two_dates_by_keyboard() {
        const host = make(true)
        const menu = part(host.results, "filterMenu")
        const panel = host.results.filters.datesPanel
        host.results.filters.go(1)
        keyClick(Qt.Key_Return)
        tryVerify(() => menu.opened)
        keyClick("b")
        tryVerify(() => part(menu.contentItem, "betweenDates").highlighted)
        // The keys go to the calendar from the start, not only once the panel has faded in.
        const days = part(panel.contentItem, "dayGrid")
        const focusedWhileFading = []
        const note = () => focusedWhileFading.push(!panel.opened)
        days.activeFocusChanged.connect(note)
        keyClick(Qt.Key_Return)
        tryVerify(() => panel.opened)
        days.activeFocusChanged.disconnect(note)
        compare(focusedWhileFading, [true])
        verify(!part(panel.contentItem, "pickerAct").enabled)
        tryVerify(() => part(panel.contentItem, "dayGrid").activeFocus)
        for (let at = 0; at < 5; ++at)
            keyClick(Qt.Key_Left)
        keyClick(Qt.Key_Return)
        compare(host.dates.firstText, "From 10 Dec")
        compare(host.dates.end, "last")
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        compare(host.dates.lastText, "To 11 Dec")
        tryVerify(() => !panel.visible)
        tryVerify(() => part(host.results, "filter-date").activeFocus)
    }

    function test_between_two_dates_by_pointer() {
        const host = make(true)
        const menu = part(host.results, "filterMenu")
        const panel = host.results.filters.datesPanel
        mouseClick(part(host.results, "filter-date"))
        tryVerify(() => menu.opened)
        mouseClick(part(menu.contentItem, "betweenDates"))
        tryVerify(() => panel.opened)
        mouseClick(part(panel.contentItem, "day-2026-12-09"))
        mouseClick(part(panel.contentItem, "day-2026-12-03"))
        // In the order they were in time.
        compare(host.dates.firstText, "From 3 Dec")
        compare(host.dates.lastText, "To 9 Dec")
        const act = part(panel.contentItem, "pickerAct")
        verify(act.enabled)
        mouseClick(act)
        tryVerify(() => !panel.visible)
    }

    function test_chips_wrap_and_stay_inside() {
        const host = make(true)
        host.results.width = 230
        waitForRendering(host.results)
        host.search.put("from", "From a person with a very long name indeed")
        waitForRendering(host.results)
        const filters = part(host.results, "searchFilters")
        for (const id of host.search.filterIds) {
            const chip = part(filters, "filter-" + id)
            verify(chip.x + chip.width <= filters.width, id)
        }
        verify(filters.height > Theme.controlSm)
        verify(part(part(filters, "filter-from"), "chipText").truncated)
    }

    // --- The marks in a message ---

    function test_marks_in_a_text() {
        const host = createTemporaryObject(marksComponent, testCase)
        host.edit.text = "The budget is nearly used up, can we move the budget?"
        host.bands.marks = "4+6 46+6"
        waitForRendering(host)
        compare(host.bands.rects.length, 2)
        const first = host.bands.rects[0]
        compare(first.x, host.edit.positionToRectangle(4).x)
        compare(first.right, host.edit.positionToRectangle(10).x)
        verify(host.bands.rects[1].y > first.y)
        // The bands follow the lines.
        host.edit.width = 60
        waitForRendering(host)
        verify(host.bands.rects[0].y > 0)
    }

    function test_marks_over_a_line_end_and_out_of_the_text() {
        const host = createTemporaryObject(marksComponent, testCase)
        host.edit.text = "one two three four five six seven eight nine ten"
        host.bands.marks = "0+48"
        waitForRendering(host)
        compare(host.bands.rects.length, host.edit.lineCount)
        host.bands.marks = "44+100 200+3 x+1 -1+4"
        for (const rect of host.bands.rects)
            verify(rect.right <= host.edit.width + 1)
        host.bands.marks = ""
        compare(host.bands.rects.length, 0)
    }

    function test_marks_in_right_to_left_text() {
        const host = createTemporaryObject(marksComponent, testCase)
        host.edit.text = "שלום תקציב"
        host.bands.marks = "5+5"
        waitForRendering(host)
        compare(host.bands.rects.length, 1)
        verify(host.bands.rects[0].right - host.bands.rects[0].x > 10)
    }
}
