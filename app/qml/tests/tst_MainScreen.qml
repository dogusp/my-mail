import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The main window's content as a whole: widths, the narrow window, the panes' keys and the
// shortcuts.
TestCase {
    id: testCase

    name: "MainScreen"
    width: 1400
    height: 850
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        Item {
            id: host

            property int visibility: Window.Windowed
            property var windowCalls: []
            property alias folders: folders
            property alias messages: messages
            property alias reading: reading
            property alias status: status
            property alias commands: commands
            property alias mainView: mainView
            property alias signIn: signIn
            property alias toasts: toasts
            property alias agenda: agenda
            property alias agendaDetails: agendaDetails
            property alias calendarView: calendarView
            property alias nextMeeting: nextMeeting
            property alias search: search
            property alias toastHost: toastHost
            property alias screen: screen
            property alias actions: actions
            property alias commandPalette: commandPalette
            property alias compose: compose
            property alias outbox: outbox
            property alias notices: notices
            property var parts: ({})

            function showMinimized() { windowCalls = windowCalls.concat(["minimise"]) }
            function showMaximized() { windowCalls = windowCalls.concat(["maximise"]); visibility = Window.Maximized }
            function showNormal() { windowCalls = windowCalls.concat(["restore"]); visibility = Window.Windowed }
            function close() { windowCalls = windowCalls.concat(["close"]) }

            width: 1280
            height: 800

            Core.Folders { id: folders }
            Core.Messages { id: messages }
            Core.Reading { id: reading }
            Core.MailStatus { id: status }
            Core.Commands { id: commands }
            Core.MainView { id: mainView }
            Core.SignIn { id: signIn }
            Core.Toasts { id: toasts }
            Core.Agenda { id: agenda }
            Core.AgendaDetails { id: agendaDetails }
            Core.CalendarView { id: calendarView }
            Core.CalendarDay { id: calendarDay }
            Core.CalendarDate { id: calendarDate }
            Core.NextMeeting { id: nextMeeting }
            Core.Search { id: search }
            Core.SearchDates { id: searchDates }
            Core.Actions { id: actions }
            Core.FolderPicker { id: folderPicker }
            Core.CategoryPicker { id: categoryPicker }
            Core.TimeChoices { id: timeChoices }
            Core.MeetingProposal { id: meetingProposal }
            Core.CommandPalette { id: commandPalette }
            Core.Shortcuts { id: shortcuts }
            Core.MessageSource { id: messageSource }
            Core.Compose { id: compose }
            Core.Outbox { id: outbox }
            Core.Notices { id: notices }

            MainScreen {
                id: screen

                anchors.fill: parent
                hostWindow: host
                folders: folders
                messages: messages
                reading: reading
                htmlView: Item {}
                status: status
                commands: commands
                mainView: mainView
                signIn: signIn
                agenda: agenda
                agendaDetails: agendaDetails
                calendarView: calendarView
                calendarDay: calendarDay
                calendarDate: calendarDate
                nextMeeting: nextMeeting
                search: search
                searchDates: searchDates
                actions: actions
                folderPicker: folderPicker
                categoryPicker: categoryPicker
                timeChoices: timeChoices
                meetingProposal: meetingProposal
                commandPalette: commandPalette
                shortcuts: shortcuts
                messageSource: messageSource
                compose: compose
                outbox: outbox
                notices: notices
                partsOf: (draftId, owner) => {
                    const made = partsComponent.createObject(owner)
                    made.draft.draftId = draftId
                    made.to.fill(["Tom Becker"])
                    host.parts[draftId] = made
                    return made
                }
                toastHost: toastHost
            }

            ToastHost {
                id: toastHost

                anchors.fill: parent
                toasts: toasts
                inPaneCycle: true
            }
        }
    }
    Component { id: spyComponent; SignalSpy {} }
    Component {
        id: partsComponent

        ComposeParts {
            draft: Core.Draft { kind: "reply" }
            to: Core.Recipients { field: "to" }
            cc: Core.Recipients { field: "cc" }
            bcc: Core.Recipients { field: "bcc" }
            suggestions: Core.Suggestions {}
            files: Core.DraftFiles {}
        }
    }

    function cleanup() {
        Session.reset()
    }

    function make(properties) {
        const host = createTemporaryObject(hostComponent, testCase, properties ?? {})
        host.folders.fill("")
        host.screen.focusStart()
        waitForRendering(host)
        return host
    }

    function spy(target, name) {
        return createTemporaryObject(spyComponent, testCase, { target: target, signalName: name })
    }

    function find(host, name) {
        const found = findChild(host, name)
        verify(found, name)
        return found
    }

    function leftOf(host, name) {
        return find(host, name).mapToItem(host, 0, 0).x
    }

    // --- Writing and the outbox -------------------------------------------------------------------------------

    function test_a_reply_is_written_above_the_message_with_the_keyboard_in_it() {
        const host = make()
        host.reading.fill("plain")
        compare(host.screen.reply, null)
        host.compose.inlineDraft = "7"
        host.compose.raiseRequested("7")
        const reply = host.screen.reply
        verify(reply)
        tryVerify(() => reply.visible)
        tryVerify(() => reply.activeFocus)
        compare(host.parts["7"].draft.draftId, "7")
        verify(reply.height <= find(host, "readingArea").height, "its height")
        // Another one raised has a window, and is not this one's business.
        host.screen.focusStart()
        host.compose.raiseRequested("8")
        verify(!reply.activeFocus, "left alone")
        // my-mail quits: its text goes to the core.
        host.screen.settleReply()
        verify(host.parts["7"].draft.calls.some(call => call.startsWith("setContent")), "handed over")
    }

    function test_a_reply_that_leaves_gives_the_keyboard_back() {
        const host = make()
        host.reading.fill("plain")
        host.compose.inlineDraft = "7"
        host.compose.raiseRequested("7")
        tryVerify(() => host.screen.reply.activeFocus)
        host.compose.inlineDraft = ""
        tryVerify(() => !host.screen.reply)
        tryVerify(() => find(host, "messageList").activeFocus)
        // The next one is a card of its own.
        host.compose.inlineDraft = "9"
        compare(host.screen.reply.parts.draft.draftId, "9")
    }

    function test_the_outbox_stands_in_the_lists_place() {
        const host = make()
        host.outbox.fill()
        host.status.outboxText = "2 messages waiting to send · 2 need you"
        const link = find(host, "statusOutbox")
        verify(link.visible)
        mouseClick(link)
        compare(host.outbox.calls, ["open"])
        const list = find(host, "outboxPane")
        verify(list.visible)
        verify(!find(host, "messageListPane").visible)
        verify(!find(host, "readingArea").visible)
        tryVerify(() => list.activeFocus)
        host.outbox.selectRow(0)
        keyClick(Qt.Key_F6)
        verify(find(host, "outboxEdit").activeFocus)
        keyClick(Qt.Key_F6, Qt.ShiftModifier)
        verify(list.activeFocus)
        // A search stands over it, and gives it back.
        host.search.setText("budget")
        verify(!list.visible)
        host.search.close()
        verify(list.visible)
        // The last message went.
        host.outbox.shown = false
        verify(find(host, "messageListPane").visible)
        tryVerify(() => find(host, "messageList").activeFocus)
    }

    // Enter on the Outbox in the folder pane, where it stands already: nothing changes, and the keyboard still
    // goes to it.
    function test_enter_on_the_open_outbox_goes_to_it() {
        const host = make()
        host.outbox.fill()
        host.outbox.shown = true
        const pane = find(host, "folderPane")
        pane.focusTree(Qt.TabFocusReason)
        pane.folderOpened(true)
        const focused = () => host.screen.focusItem
        tryVerify(() => focused() === find(host, "outboxRows"))
        verify(focused().visible)
        // From there another folder is opened: its messages have the keyboard once they stand there.
        pane.focusTree(Qt.TabFocusReason)
        pane.folderOpened(true)
        host.outbox.shown = false
        tryVerify(() => find(host, "messageList").activeFocus)
        // The same with the agenda open: its folder is chosen from there.
        host.screen.show("calendar")
        pane.focusTree(Qt.TabFocusReason)
        pane.folderOpened(true)
        tryVerify(() => find(host, "messageList").activeFocus)
    }

    // --- Searching --------------------------------------------------------------------------------------------

    function test_results_stand_in_the_lists_place_and_esc_goes_back() {
        const host = make()
        verify(find(host, "messageList").activeFocus)
        keyClick(Qt.Key_E, Qt.ControlModifier)
        const field = find(host, "searchBoxField")
        verify(field.activeFocus)
        verify(find(host, "messageListPane").visible)
        for (const letter of "budget")
            keyClick(letter)
        keyClick(Qt.Key_Return)
        const results = find(host, "resultsPane")
        verify(results.visible)
        verify(!find(host, "messageListPane").visible)
        compare(results.width, find(host, "messageListPane").width)
        verify(field.activeFocus, "typing goes on")
        keyClick(Qt.Key_Down)
        verify(find(host, "resultsControl").activeFocus)
        compare(host.search.currentRow, 0)
        // Enter goes to the message and Esc comes back, first to the results, then to the folder.
        keyClick(Qt.Key_Return)
        verify(find(host, "readingScroller").activeFocus || find(host, "readingArea").activeFocus)
        find(host, "resultsControl").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Escape)
        verify(!host.search.active)
        verify(find(host, "messageListPane").visible)
        verify(find(host, "messageList").activeFocus)
        compare(field.text, "")
    }

    function test_the_list_has_the_keyboard_when_a_dialog_closes_over_results_that_left() {
        const host = make()
        host.search.setText("budget")
        const results = find(host, "resultsControl")
        results.forceActiveFocus(Qt.TabFocusReason)
        // As the Dialog control leaves it: the item it would go back to is hidden.
        host.screen.listening = false
        host.search.close()
        wait(0)
        results.focus = false
        host.Window.contentItem.forceActiveFocus()
        host.screen.listening = true
        tryVerify(() => find(host, "messageList").activeFocus)
        // What has the keyboard keeps it.
        const settings = find(host, "showCalendar")
        host.screen.listening = false
        settings.forceActiveFocus(Qt.TabFocusReason)
        host.screen.listening = true
        wait(0)
        verify(settings.activeFocus)
    }

    function test_down_searches_for_what_was_typed_last_first() {
        const host = make()
        host.search.setText("budge")
        host.commands.run("search")
        keyClick(Qt.Key_End)
        keyClick("t")
        compare(host.search.text, "budge")
        keyClick(Qt.Key_Down)
        compare(host.search.text, "budget")
        verify(find(host, "resultsControl").activeFocus)
        compare(host.search.currentRow, 0)
    }

    function test_a_search_over_the_calendar_goes_back_to_it() {
        const host = make()
        host.commands.run("show-calendar")
        verify(host.screen.calendar)
        host.search.setText("budget")
        verify(!host.screen.calendar)
        verify(find(host, "resultsPane").visible)
        host.search.close()
        verify(host.screen.calendar)
        verify(!find(host, "resultsPane").visible)
        // A folder that is opened, or Mail, is where one goes instead.
        for (const leave of [() => find(host, "folderPane").folderOpened(false), () => host.commands.run("show-mail")]) {
            host.commands.run("show-calendar")
            host.search.setText("budget")
            leave()
            verify(!host.search.active)
            verify(!host.screen.calendar)
        }
        host.search.setText("budget")
        host.commands.run("show-calendar")
        verify(!host.search.active)
        verify(host.screen.calendar)
    }

    function test_the_keyboard_is_not_lost_with_the_results() {
        const host = make()
        host.search.setText("budget")
        find(host, "resultsControl").forceActiveFocus(Qt.TabFocusReason)
        // As when a folder is opened with its key.
        host.search.close()
        tryVerify(() => find(host, "messageList").activeFocus)
    }

    function test_tab_goes_from_the_box_to_the_results() {
        const host = make()
        host.search.setText("budget")
        host.commands.run("search")
        keyClick(Qt.Key_Tab)
        verify(find(host, "searchClear").activeFocus)
        keyClick(Qt.Key_Tab)
        verify(find(host, "resultsSort").activeFocus)
    }

    function test_what_was_searched_for_is_marked_in_the_message() {
        const host = make()
        host.reading.fill("plain")
        host.reading.subject = "Budget for the budget"
        host.reading.setProperty(0, "bodyText", "The budget is here")
        const bands = () => {
            const found = []
            const collect = item => {
                if (item.objectName === "markBand")
                    found.push(item)
                item.children.forEach(collect)
            }
            collect(find(host, "readingArea"))
            return found
        }
        host.search.setText("budget")
        tryVerify(() => bands().length === 3)
        for (const band of bands())
            verify(Qt.colorEqual(band.color, Theme.selection))
    }

    // --- Widths -----------------------------------------------------------------------------------------------

    function test_widths() {
        const host = make()
        compare(find(host, "folderPane").width, 240)
        compare(find(host, "listSplitter").x + 3, 240 + 384 - 1)
        compare(leftOf(host, "readingArea"), 624)
        verify(leftOf(host, "messageListPane") === 241)
        compare(find(host, "mainHeader").height, 44)
        compare(find(host, "statusBar").height, 28)
        const search = find(host, "searchField")
        fuzzyCompare(leftOf(host, "searchField") + search.width / 2, 638, 4)
        verify(search.enabled)
    }

    function test_the_reading_area_keeps_its_least_width_data() {
        return [{ tag: "1280", width: 1280 }, { tag: "1100", width: 1100 }, { tag: "1044", width: 1044 },
                { tag: "1043", width: 1043 }, { tag: "900", width: 900 }, { tag: "800", width: 800 }]
    }

    function test_the_reading_area_keeps_its_least_width(data) {
        const host = make({ width: data.width })
        host.mainView.folderPaneWidth = Theme.folderPaneMax
        host.mainView.listPaneWidth = Theme.listPaneMax
        tryVerify(() => find(host, "readingArea").width >= Theme.readingPaneMin - 0.5)
        const listWidth = leftOf(host, "readingArea") - leftOf(host, "messageListPane")
        verify(listWidth >= Theme.listPaneMin - 1, "list " + listWidth)
        compare(find(host, "folderPane").visible, data.width >= Theme.folderPaneAutoHide)
        // Wider again, each pane has the width the user gave it.
        host.width = 1400
        tryCompare(find(host, "folderPane"), "width", Theme.folderPaneMax)
        tryVerify(() => leftOf(host, "readingArea") === Theme.folderPaneMax + Theme.listPaneMax)
    }

    function test_splitters() {
        const host = make()
        find(host, "folderSplitter").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Right)
        compare(host.mainView.calls, ["setFolderPaneWidth 250"])
        compare(find(host, "folderPane").width, 250)
        find(host, "listSplitter").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Left)
        compare(host.mainView.calls[1], "setListPaneWidth 374")
        compare(leftOf(host, "readingArea"), 624)
    }

    // --- The folder list, shown and hidden ------------------------------------------------------------------------

    function test_hiding_the_folder_list() {
        const host = make()
        const pane = find(host, "folderPane")
        const button = find(host, "folderToggle")
        compare(button.text, "Hide the folder list")
        keyClick(Qt.Key_B, Qt.ControlModifier)
        compare(host.mainView.calls, ["setFolderPaneShown false"])
        tryVerify(() => !pane.visible)
        compare(leftOf(host, "messageListPane"), 0)
        compare(button.text, "Show the folder list")
        verify(!find(host, "folderSplitter").visible)
        mouseClick(button)
        tryCompare(pane, "x", 0)
        verify(host.mainView.folderPaneShown)
        // Hidden while it has the focus, the focus goes to the list.
        find(host, "folderTree").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_B, Qt.ControlModifier)
        verify(find(host, "messageList").activeFocus)
    }

    function test_reduced_motion() {
        Session.reduceMotion = true
        const host = make()
        host.screen.toggleFolders()
        verify(!find(host, "folderPane").visible, "at once")
        compare(leftOf(host, "messageListPane"), 0)
    }

    function test_the_folder_list_in_a_narrow_window() {
        const host = make({ width: 900 })
        const pane = find(host, "folderPane")
        tryVerify(() => !pane.visible)
        keyClick(Qt.Key_B, Qt.ControlModifier)
        tryCompare(pane, "x", 0)
        verify(find(host, "folderTree").activeFocus)
        compare(leftOf(host, "messageListPane"), 0, "it lies over the list")
        compare(host.mainView.calls, [], "the wide window's choice stays as it was")
        verify(find(host, "overlayShadow").visible)
        // Esc puts it away.
        keyClick(Qt.Key_Escape)
        tryVerify(() => !pane.visible)
        verify(find(host, "messageList").activeFocus)
        // So does choosing a folder.
        keyClick(Qt.Key_B, Qt.ControlModifier)
        tryCompare(pane, "x", 0)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryVerify(() => !pane.visible)
        verify(find(host, "messageList").visualFocus)
        // And a press beside it, which does nothing else.
        mouseClick(find(host, "folderToggle"))
        tryCompare(pane, "x", 0)
        const calls = host.messages.calls.length
        mouseClick(host, 320, 300)
        tryVerify(() => !pane.visible)
        compare(host.messages.calls.length, calls)
        // The key again puts it away too.
        keyClick(Qt.Key_B, Qt.ControlModifier)
        tryCompare(pane, "x", 0)
        keyClick(Qt.Key_B, Qt.ControlModifier)
        tryVerify(() => !pane.visible)
        verify(find(host, "messageList").activeFocus)
        // A window made wide shows its pane beside the list again.
        host.width = 1280
        tryCompare(pane, "x", 0)
        verify(!find(host, "overlayShadow").visible && !find(host, "overlayCatcher").visible)
    }

    // --- F6 -------------------------------------------------------------------------------------------------------------

    function test_f6_goes_round_the_panes() {
        const host = make()
        verify(find(host, "messageList").activeFocus, "the window starts on the messages")
        keyClick(Qt.Key_F6)
        verify(find(host, "readingArea").activeFocus)
        keyClick(Qt.Key_F6)
        verify(find(host, "folderToggle").activeFocus)
        verify(find(host, "folderToggle").visualFocus)
        keyClick(Qt.Key_F6)
        verify(find(host, "folderTree").activeFocus)
        // Each pane gets the focus where it was left.
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Tab)
        verify(find(host, "showCalendar").activeFocus)
        keyClick(Qt.Key_F6)
        verify(find(host, "messageList").activeFocus)
        keyClick(Qt.Key_F6, Qt.ShiftModifier)
        verify(find(host, "showCalendar").activeFocus)
        keyClick(Qt.Key_F6, Qt.ShiftModifier)
        verify(find(host, "folderToggle").activeFocus)
        keyClick(Qt.Key_F6, Qt.ShiftModifier)
        verify(find(host, "readingArea").activeFocus)
        keyClick(Qt.Key_F6)
        // The toast is one of the panes while it shows.
        host.toasts.show("Removed", "Undo", false, true, () => {})
        tryVerify(() => host.toastHost.toast.opened)
        keyClick(Qt.Key_F6)
        tryVerify(() => host.toastHost.toast.holdsFocus)
        keyClick(Qt.Key_F6)
        tryVerify(() => !host.toastHost.toast.holdsFocus)
        verify(find(host, "showCalendar").activeFocus)
        // Hidden panes are passed over.
        host.toasts.dismiss()
        tryVerify(() => !host.toastHost.toast.opened)
        find(host, "messageList").forceActiveFocus(Qt.TabFocusReason)
        host.screen.toggleFolders()
        tryVerify(() => !find(host, "folderPane").visible)
        for (let pane = 0; pane < 3; ++pane)
            keyClick(Qt.Key_F6)
        verify(find(host, "messageList").activeFocus)
    }

    // --- The message -----------------------------------------------------------------------------------------------------

    function test_enter_reads_and_escape_returns() {
        const host = make()
        host.reading.fill("conversation")
        host.messages.selectRow(1)
        waitForRendering(host)
        const list = find(host, "messageList")
        list.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        verify(find(host, "readingScroller").activeFocus)
        keyClick(Qt.Key_Escape)
        verify(list.activeFocus)
    }

    function test_space_reads_on_from_the_list() {
        const host = make()
        const lines = []
        for (let at = 0; at < 200; ++at)
            lines.push("Line " + at)
        host.reading.show("Long", [{ bodyText: lines.join("\n") }])
        host.messages.selectRow(1)
        waitForRendering(host)
        const list = find(host, "messageList")
        list.forceActiveFocus(Qt.TabFocusReason)
        const scroller = find(host, "readingScroller")
        tryVerify(() => scroller.end > 0)
        keyClick(Qt.Key_Space)
        verify(scroller.contentY > 0)
        keyClick(Qt.Key_Space, Qt.ShiftModifier)
        compare(scroller.contentY, 0)
        verify(list.activeFocus)
    }

    function test_f6_to_a_list_that_became_empty() {
        const host = make()
        host.messages.showEmpty("inbox")
        find(host, "folderTree").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_F6)
        verify(find(host, "filterChips").activeFocus)
    }

    // --- Shortcuts -----------------------------------------------------------------------------------------------------------

    function test_shortcuts_run_the_core_s_commands_data() {
        return [{ tag: "F9", key: Qt.Key_F9, mods: Qt.NoModifier, command: "sync-now" },
                { tag: "F5", key: Qt.Key_F5, mods: Qt.NoModifier, command: "sync-now" },
                { tag: "Ctrl+Tab", key: Qt.Key_Tab, mods: Qt.ControlModifier, command: "next-tab" },
                { tag: "Ctrl+Shift+I", key: Qt.Key_I, mods: Qt.ControlModifier | Qt.ShiftModifier, command: "go-to-inbox" },
                { tag: "Ctrl+.", key: Qt.Key_Period, mods: Qt.ControlModifier, command: "next-message" },
                { tag: "Ctrl+1", key: Qt.Key_1, mods: Qt.ControlModifier, command: "show-mail" },
                { tag: "Ctrl+2", key: Qt.Key_2, mods: Qt.ControlModifier, command: "show-calendar" },
                { tag: "Ctrl+,", key: Qt.Key_Comma, mods: Qt.ControlModifier, command: "open-settings" }]
    }

    function test_shortcuts_run_the_core_s_commands(data) {
        const host = make()
        keyClick(data.key, data.mods)
        compare(host.commands.calls, [data.command])
        // A command that cannot run now does not listen.
        for (let row = 0; row < host.commands.count; ++row)
            host.commands.setProperty(row, "ready", false)
        keyClick(data.key, data.mods)
        compare(host.commands.calls.length, 1)
    }

    // --- Mail and calendar -------------------------------------------------------------------------------------------------------

    function test_the_calendar_takes_the_place_of_the_mail() {
        const host = make()
        host.calendarView.fillWorkWeek()
        const list = find(host, "messageListPane")
        const calendar = find(host, "calendarArea")
        verify(list.visible && !calendar.visible)
        // Not seen: that may be said, and changes nothing.
        verify(!host.calendarView.calls.includes("setShown true"))
        host.calendarView.calls = []
        keyClick(Qt.Key_2, Qt.ControlModifier)
        verify(!list.visible && !find(host, "readingArea").visible && calendar.visible)
        verify(host.calendarView.calls.includes("setShown true"))
        verify(find(host, "calendarHours").activeFocus)
        // It has all the room beside the folders, and nothing to pull at in between.
        compare(calendar.x, host.screen.listX)
        compare(calendar.width, host.screen.width - host.screen.listX)
        verify(!find(host, "listSplitter").visible)
        verify(find(host, "showCalendar").current && !find(host, "showMail").current)
        // The same command again changes nothing.
        find(host, "folderTree").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_2, Qt.ControlModifier)
        verify(find(host, "folderTree").activeFocus)
        keyClick(Qt.Key_1, Qt.ControlModifier)
        verify(list.visible && !calendar.visible)
        verify(find(host, "messageList").activeFocus)
        compare(host.calendarView.calls[host.calendarView.calls.length - 1], "setShown false")
    }

    // Making and changing events, a second time zone and the settings of the week come with the objects that answer for them.
    function test_the_calendar_offers_only_what_the_core_answers() {
        const host = make()
        host.calendarView.fillWorkWeek()
        keyClick(Qt.Key_2, Qt.ControlModifier)
        const calendar = find(host, "calendarArea")
        verify(!calendar.editable)
        mouseClick(find(host, "calendarMoreButton"))
        const menu = findChild(find(host, "calendarMoreButton"), "calendarMoreMenu") ?? find(host, "calendarMoreMenu")
        tryVerify(() => menu.opened)
        const line = (name) => findChild(menu.contentItem, name)
        verify(line("more-date").visible && line("more-taller").visible)
        for (const name of ["more-weeks", "more-zone", "more-settings"])
            verify(!line(name).visible && line(name).height === 0, name)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menu.visible)
        const hours = find(host, "calendarHours")
        hours.forceActiveFocus(Qt.TabFocusReason)
        host.calendarView.choose(0)
        host.calendarView.calls = []
        for (const key of [Qt.Key_F2, Qt.Key_Delete, Qt.Key_Menu, Qt.Key_A])
            keyClick(key)
        mouseClick(hours, hours.width / 2, hours.height / 2, Qt.RightButton)
        verify(!host.calendarView.calls.some(call => /rename|delete|openMenu|typeTitle/.test(call)), host.calendarView.calls.join())
    }

    function test_an_account_can_be_added_from_the_calendar_s_page() {
        const host = make()
        const asked = spy(host.screen, "signInRequested")
        keyClick(Qt.Key_2, Qt.ControlModifier)
        host.calendarView.accountWanted()
        compare(asked.count, 1)
        compare(asked.signalArguments[0][0], true)
    }

    // The agenda is one of the calendar's views, with the chosen meeting beside it.
    function test_the_agenda_has_its_meeting_beside_it() {
        const host = make()
        host.agenda.fill()
        host.agendaDetails.fill()
        host.agenda.calls = []
        host.calendarView.view = "agenda"
        host.calendarView.state = "ready"
        keyClick(Qt.Key_2, Qt.ControlModifier)
        const agenda = find(host, "calendarAgenda")
        const details = find(host, "meetingArea")
        verify(agenda.visible && details.visible)
        compare(host.agenda.calls, ["setShown true"])
        verify(find(host, "agendaControl").activeFocus)
        // It has the coming days and no others.
        verify(!find(host, "calendarEarlier").enabled && !find(host, "calendarLater").enabled)
        // Enter goes to the meeting, Esc back.
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        verify(find(host, "detailsJoin").activeFocus)
        keyClick(Qt.Key_Escape)
        verify(find(host, "agendaControl").visualFocus)
        keyClick(Qt.Key_1, Qt.ControlModifier)
        verify(!agenda.visible && !details.visible)
        compare(host.agenda.calls[host.agenda.calls.length - 1], "setShown false")
    }

    function test_f6_goes_round_the_agenda() {
        const host = make()
        host.agenda.fill()
        host.agendaDetails.fill()
        host.calendarView.view = "agenda"
        host.calendarView.state = "ready"
        keyClick(Qt.Key_2, Qt.ControlModifier)
        for (const name of ["meetingArea", "mainHeader", "folderPane", "calendarAgenda"]) {
            keyClick(Qt.Key_F6)
            verify(host.screen.within(host.screen.focusItem, find(host, name)), name)
        }
        keyClick(Qt.Key_F6, Qt.ShiftModifier)
        verify(host.screen.within(host.screen.focusItem, find(host, "folderPane")))
        // Back in mail, F6 finds the list again.
        keyClick(Qt.Key_1, Qt.ControlModifier)
        keyClick(Qt.Key_F6)
        verify(host.screen.within(host.screen.focusItem, find(host, "readingArea")))
        keyClick(Qt.Key_F6, Qt.ShiftModifier)
        verify(find(host, "messageList").activeFocus)
    }

    // The week is one pane.
    function test_f6_goes_round_the_week() {
        const host = make()
        host.calendarView.fillWorkWeek()
        keyClick(Qt.Key_2, Qt.ControlModifier)
        for (const name of ["mainHeader", "folderPane", "calendarArea"]) {
            keyClick(Qt.Key_F6)
            verify(host.screen.within(host.screen.focusItem, find(host, name)), name)
        }
    }

    function test_a_folder_brings_mail_back() {
        const host = make()
        host.calendarView.fillWorkWeek()
        mouseClick(find(host, "showCalendar"))
        verify(find(host, "calendarArea").visible)
        find(host, "folderTree").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        verify(find(host, "calendarArea").visible, "moving opens nothing")
        keyClick(Qt.Key_Return)
        verify(find(host, "messageListPane").visible)
        verify(find(host, "messageList").visualFocus)
    }

    function test_the_calendar_in_a_narrow_window() {
        const host = make({ width: 800 })
        host.calendarView.fillWorkWeek()
        keyClick(Qt.Key_B, Qt.ControlModifier)
        tryCompare(find(host, "folderPane"), "x", 0)
        mouseClick(find(host, "showCalendar"))
        verify(!host.screen.folderOverlay)
        verify(find(host, "calendarArea").visible)
        verify(find(host, "calendarHours").activeFocus)
        compare(leftOf(host, "calendarArea"), 0)
    }

    function test_settings_are_asked_for() {
        const host = make()
        const settings = spy(host.screen, "settingsRequested")
        keyClick(Qt.Key_Comma, Qt.ControlModifier)
        compare(settings.count, 1)
        mouseClick(find(host, "mainMenuButton"))
        const menu = find(host, "actionsHost").mainMenu
        tryVerify(() => menu.opened)
        mouseClick(findChild(menu.contentItem, "menu-open-settings"))
        compare(settings.count, 2)
    }

    // --- Between the panes -------------------------------------------------------------------------------------------------------

    function test_enter_on_a_folder_goes_to_its_messages() {
        const host = make()
        find(host, "folderTree").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Space)
        verify(find(host, "folderTree").activeFocus)
        keyClick(Qt.Key_Return)
        verify(find(host, "messageList").visualFocus)
    }

    function test_every_sign_in_opens_the_card() {
        const host = make()
        const asked = spy(host.screen, "signInRequested")
        host.folders.fill("needs-sign-in")
        host.status.show("needs-sign-in")
        host.messages.signInText = "Sign in again to keep Work up to date."
        host.messages.signInAccount = "a1"
        waitForRendering(host)
        for (const name of ["statusSignIn", "signInButton"])
            mouseClick(find(host, name))
        find(host, "folderPane").signInAgain(3)
        compare(asked.count, 3)
        compare(asked.signalArguments[0][0], false)
        compare(host.signIn.calls, ["signInAgain a1", "signInAgain a1", "signInAgain a1"])
        host.commands.requested("add-account")
        compare(asked.signalArguments[3][0], true)
        compare(host.signIn.calls.length, 3, "the card asks for the address first")
    }

    function test_window_buttons() {
        const host = make()
        for (const name of ["minimiseButton", "maximiseButton", "closeButton"])
            mouseClick(find(host, name))
        compare(host.windowCalls, ["minimise", "maximise", "close"])
        compare(find(host, "maximiseButton").text, "Restore")
        mouseClick(find(host, "maximiseButton"))
        compare(host.windowCalls[3], "restore")
    }

    // Every Tab stop, in the order of the screen, and round again.
    function test_tab_order() {
        const host = make()
        find(host, "folderToggle").forceActiveFocus(Qt.TabFocusReason)
        const order = ["searchBoxField", "readingToggle", "mainMenuButton", "minimiseButton", "maximiseButton", "closeButton",
                       "folderTree", "showMail", "showCalendar",
                       "folderSplitter", "sortAndView", "filterChips", "messageList", "listSplitter", "folderToggle"]
        for (const name of order) {
            keyClick(Qt.Key_Tab)
            verify(find(host, name).activeFocus, name)
        }
        for (const name of order.slice(0, -1).reverse()) {
            keyClick(Qt.Key_Tab, Qt.ShiftModifier)
            verify(find(host, name).activeFocus, "back to " + name)
        }
    }

    // At every width and text size, in both themes, nothing leaves its place or covers another.
    function test_large_text_and_themes_keep_everything_inside_data() {
        const rows = []
        for (const dark of [false, true]) {
            for (const scale of [0.9, 1, 1.5]) {
                for (const width of [800, 1044, 1280])
                    rows.push({ tag: (dark ? "dark " : "light ") + width + " ×" + scale, dark: dark, scale: scale, width: width })
            }
        }
        return rows
    }

    function test_large_text_and_themes_keep_everything_inside(data) {
        Session.dark = data.dark
        Session.textScale = data.scale
        const host = make({ width: data.width, height: 560 })
        const edge = name => leftOf(host, name) + find(host, name).width
        verify(edge("searchField") <= leftOf(host, "readingToggle"))
        verify(edge("mainMenuButton") <= leftOf(host, "minimiseButton"))
        verify(leftOf(host, "searchField") >= leftOf(host, "headerTitle"))
        verify(edge("sortAndView") <= leftOf(host, "readingArea"))
        verify(edge("filterChips") <= leftOf(host, "readingArea"))
        const chips = find(host, "filterChips")
        for (const chip of chips.contentItem.children.filter(child => child.current !== undefined))
            verify(chip.x + chip.width <= chips.width + 0.5, chip.modelData)
        verify(find(host, "messageList").height > 100)
        verify(find(host, "statusText").contentHeight <= find(host, "statusBar").height)
    }

    // --- Actions: menus, several messages, dragging --------------------------------------------------------------------

    function test_menus_come_from_the_core() {
        const host = make()
        host.reading.fill("plain")
        const list = find(host, "messageList")
        host.messages.selectRow(1)
        list.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Menu)
        const menu = find(host, "messageMenu")
        tryVerify(() => menu.opened)
        verify(find(host, "commandShortcuts").listening === false, "the window's keys wait")
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menu.visible)
        verify(list.activeFocus)
        const more = find(host, "moreActions")
        mouseClick(more)
        tryVerify(() => find(host, "moreMenu").opened)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !find(host, "moreMenu").visible)
        find(host, "folderTree").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Menu)
        tryVerify(() => find(host, "folderMenu").opened)
        keyClick(Qt.Key_Escape)
        tryVerify(() => find(host, "commandShortcuts").listening)
    }

    function test_the_menu_of_a_result() {
        const host = make()
        host.search.fill()
        const list = find(host, "resultsControl")
        tryVerify(() => list.visible)
        host.search.selectRow(1)
        list.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Menu)
        const menu = find(host, "messageMenu")
        tryVerify(() => menu.opened)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menu.visible)
        verify(list.activeFocus)
    }

    // "Change" had the keys last in the reading area, and is gone when the answers are back.
    function test_a_menu_of_the_list_gives_the_keys_back_to_the_list_data() {
        return [{ tag: "answered", change: false, other: false }, { tag: "changing the answer", change: true, other: false },
                { tag: "another message", change: false, other: true }]
    }

    function test_a_menu_of_the_list_gives_the_keys_back_to_the_list(data) {
        const host = make()
        host.reading.fill("invitation")
        waitForRendering(host)
        const list = find(host, "messageList")
        host.messages.selectRow(1)
        find(host, "acceptButton").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => find(host, "changeAnswer").activeFocus)
        if (data.change) {
            keyClick(Qt.Key_Return)
            tryVerify(() => find(host, "acceptButton").activeFocus)
            keyClick(Qt.Key_Tab)
        }
        list.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Menu)
        const menu = find(host, "messageMenu")
        tryVerify(() => menu.opened)
        // The message is read again meanwhile, and the answer's button goes with it.
        if (data.other)
            host.reading.fill("plain")
        keyClick(Qt.Key_Escape)
        verify(list.activeFocus)
        tryVerify(() => !menu.visible)
        waitForRendering(host)
        verify(list.activeFocus, "it is there still when the menu has faded")
    }

    function test_several_messages_take_the_reading_area() {
        const host = make()
        host.actions.select(3)
        tryVerify(() => findChild(host, "severalMessages") !== null)
        verify(!find(host, "readingToolbar").visible)
        find(host, "messageList").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_F6)
        verify(find(host, "several-archive").activeFocus)
        mouseClick(find(host, "several-archive"))
        compare(host.commands.calls.slice(-1), ["archive"])
        host.actions.clearSelection()
        tryVerify(() => find(host, "readingToolbar").visible)
    }

    function test_messages_are_dropped_on_a_folder() {
        const host = make()
        const row = find(host, "messageList").contentItem.itemAtIndex(1)
        const tree = find(host, "folderTree").contentItem
        const target = tree.itemAtIndex(10)
        host.actions.takers = ({ 10: target.name })
        const to = target.mapToItem(row, 60, target.height - 10)
        const drag = () => {
            mousePress(row, 100, 30)
            mouseMove(row, 80, 30, -1, Qt.LeftButton)
            mouseMove(row, 40, 30, -1, Qt.LeftButton)
            mouseMove(row, to.x, to.y, -1, Qt.LeftButton)
            tryVerify(() => findChild(target, "dropMark").visible)
            compare(find(host, "dragText").text, "Move to " + target.name)
        }
        drag()
        mouseRelease(row, to.x, to.y)
        verify(host.actions.calls.includes("dropOn 10"))
        host.actions.calls = []
        drag()
        keyClick(Qt.Key_Escape)
        verify(!findChild(target, "dropMark").visible)
        mouseRelease(row, to.x, to.y)
        verify(!host.actions.calls.includes("dropOn 10"))
    }

    // Automatic replies and the question about links stand over the list, with the keyboard's reach.
    function test_what_the_window_reminds_of() {
        const host = make()
        const bars = findChild(host, "listNotices")
        const help = spy(host.screen, "mailLinkHelpRequested")
        verify(!bars.visible)
        host.notices.repliesText = "Automatic replies on until Thu 08:00"
        host.notices.askMailLinks = true
        verify(bars.visible)
        const list = findChild(host, "messageList")
        verify(bars.mapToItem(null, 0, bars.height).y <= list.mapToItem(null, 0, 0).y, "over the list")
        findChild(bars, "mailLinkBar").acted()
        compare(help.count, 1)
        compare(host.notices.calls, ["answerMailLinks"])
        findChild(bars, "repliesBar").acted()
        verify(!bars.visible, "nothing is left to say")
    }

    // The five keys of the first days, in the reading area while nothing is read (DESIGN §3.24).
    function test_the_first_days_teach_the_keys() {
        const host = make()
        host.reading.fill("none")
        const place = () => findChild(host, "firstDays")
        verify(!place() || place().item === null)
        host.notices.teachKeys = true
        tryVerify(() => place()?.item)
        findChild(place(), "allShortcuts").clicked()
        verify(host.commands.calls.includes("shortcuts"))
        host.notices.calls = []
        keySequence("Ctrl+.")
        compare(host.notices.calls, ["keyUsed next-message"])
        host.screen.focusList(Qt.TabFocusReason)
        host.notices.calls = []
        keyClick(Qt.Key_Down)
        compare(host.notices.calls, ["keyUsed next-message"])
        findChild(place(), "gotIt").clicked()
        verify(!place().item)
    }

    // The window of a message is in front: what a command opens is opened there.
    function test_commands_of_another_window_do_nothing_here() {
        const host = make()
        const settings = spy(host.screen, "settingsRequested")
        host.screen.commandsElsewhere = true
        host.commands.requested("open-settings")
        host.commands.requested("shortcuts")
        compare(settings.count, 0)
        verify(!findChild(host, "actionsHost").capturing)
        host.screen.commandsElsewhere = false
        host.commands.requested("open-settings")
        compare(settings.count, 1)
    }

    function test_an_account_s_lines_reach_the_window() {
        const host = make()
        const signIn = spy(host.screen, "signInRequested")
        const settings = spy(host.screen, "accountSettingsRequested")
        const setting = spy(host.screen, "settingRequested")
        host.actions.accountRequested("sign-in-again", "a2")
        compare(signIn.count, 1)
        compare(host.signIn.calls, ["signInAgain a2"])
        host.actions.accountRequested("account-settings", "a2")
        compare(settings.signalArguments[0][0], "a2")
        host.commandPalette.settingRequested("Notifications")
        compare(setting.signalArguments[0][0], "Notifications")
        host.actions.accountRequested("automatic-replies", "a2")
        compare(setting.signalArguments[1][0], "Automatic replies")
        host.commands.requested("add-account")
        compare(signIn.count, 2)
        compare(signIn.signalArguments[1][0], true)
    }

    function test_what_was_done_with_the_message_is_over_it() {
        const host = make()
        host.reading.fill("plain")
        for (const name of ["messageCategories", "snoozeNote", "flagNote", "junkBar"])
            verify(!find(host, name).visible, name)
        host.actions.notes = { labels: false, junk: true, flag: "Flagged · due Friday 18 December",
                               snooze: "Back in Inbox tomorrow at 08:00",
                               categories: [{ name: "Travel", colour: "blue" }] }
        waitForRendering(host)
        mouseClick(findChild(find(host, "messageCategories"), "chipRemove"))
        compare(host.actions.calls, ["removeCategory Travel"])
        host.commands.calls = []
        mouseClick(findChild(find(host, "snoozeNote"), "noteEnd"))
        mouseClick(findChild(find(host, "flagNote"), "noteEnd"))
        mouseClick(findChild(find(host, "junkBar"), "junkNot"))
        compare(host.commands.calls, ["unsnooze", "toggle-flag", "not-junk"])
        mouseClick(findChild(find(host, "flagNote"), "noteChange"))
        tryVerify(() => find(host, "timePicker").engaged)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !find(host, "timePicker").engaged)
    }
}
