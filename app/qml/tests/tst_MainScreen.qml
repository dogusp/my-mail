import QtQuick
import QtQuick.Templates as T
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
            property alias contacts: contacts
            property alias contactsPane: contactsPane
            property alias contactDetails: contactDetails
            property alias contactForm: contactForm
            property alias contactGroups: contactGroups
            property alias groupPeople: groupPeople
            property alias contactTwins: contactTwins
            property alias personCard: personCard
            property alias calendarView: calendarView
            property alias nextMeeting: nextMeeting
            property alias smallMonth: smallMonth
            property alias calendars: calendars
            property alias meetingReminder: meetingReminder
            property alias reminders: reminders
            property alias search: search
            property alias calendarSearch: calendarSearch
            property alias calendarQuestion: calendarQuestion
            property alias eventDetails: eventDetails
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
            Core.EventDetails { id: eventDetails }
            Core.CalendarQuestion { id: calendarQuestion }
            Core.QuickEvent { id: quickEvent }
            Core.CalendarTarget { id: calendarTarget }
            Core.NextMeeting { id: nextMeeting }
            Core.SmallMonth { id: smallMonth }
            Core.Calendars { id: calendars }
            Core.CalendarZones { id: calendarZones }
            Core.CalendarSearch { id: calendarSearch }
            Core.MeetingReminder {
                id: meetingReminder

                next: nextMeeting
            }
            Core.Reminders { id: reminders }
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
            Core.Contacts { id: contacts }
            Core.ContactsPane { id: contactsPane }
            Core.ContactDetails { id: contactDetails }
            Core.ContactForm { id: contactForm }
            Core.ContactGroups { id: contactGroups }
            Core.GroupPeople { id: groupPeople }
            Core.ContactTwins { id: contactTwins }
            Core.PersonCard { id: personCard }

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
                eventDetails: eventDetails
                calendarQuestion: calendarQuestion
                quickEvent: quickEvent
                calendarTarget: calendarTarget
                nextMeeting: nextMeeting
                smallMonth: smallMonth
                calendars: calendars
                calendarZones: calendarZones
                calendarSearch: calendarSearch
                meetingReminder: meetingReminder
                reminders: reminders
                search: search
                searchDates: searchDates
                actions: actions
                mailFiles: MailFiles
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
                contacts: contacts
                contactsPane: contactsPane
                contactDetails: contactDetails
                contactForm: contactForm
                contactGroups: contactGroups
                groupPeople: groupPeople
                contactTwins: contactTwins
                personCard: personCard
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
            chipPeople: Core.ChipPeople {}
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

    function test_a_reply_to_a_search_result_leaves_the_search_open() {
        const host = make()
        host.search.setText("harbour")
        tryVerify(() => host.screen.searching)
        host.reading.fill("plain")
        host.compose.inlineDraft = "7"
        host.compose.raiseRequested("7")
        tryVerify(() => host.screen.reply.activeFocus)
        verify(host.screen.searching, "the results are there still")
        compare(host.search.text, "harbour")
    }

    // "Send it by mail" can be pressed in a toast, wherever one is: what is asked then is seen there too.
    function test_a_question_of_the_calendar_is_asked_over_the_mail() {
        const host = make()
        verify(!find(host, "calendarArea").visible)
        const had = host.activeFocusItem
        host.calendarQuestion.show("readable")
        const question = find(host, "calendarQuestion")
        tryVerify(() => question.opened)
        compare(question.title, "Send this without encryption?")
        verify(question.contentItem.visible, "it is over the whole window")
        keyClick(Qt.Key_Return)
        // The keyboard was on Don't send.
        tryCompare(host.calendarQuestion, "calls", ["back"])
        tryVerify(() => !question.visible)
        compare(host.activeFocusItem, had)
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
    }

    // Mail has commands with the same keys, and the window hears those first.
    function test_the_calendars_keys_are_the_calendars_data(): var {
        const shifted = Qt.ControlModifier | Qt.ShiftModifier
        return [
            { tag: "new", command: "new-mail", keys: "Ctrl+N", key: Qt.Key_N, held: Qt.ControlModifier, call: "newEvent" },
            { tag: "meeting", command: "", keys: "Ctrl+Shift+Q", key: Qt.Key_Q, held: shifted, call: "newMeeting" },
            { tag: "delete", command: "delete", keys: "Delete", key: Qt.Key_Delete, held: Qt.NoModifier, call: "deleteChosen" },
            { tag: "rename", command: "rename-folder", keys: "F2", key: Qt.Key_F2, held: Qt.NoModifier, call: "rename" },
            { tag: "move", command: "move", keys: "Ctrl+Shift+V", key: Qt.Key_V, held: shifted, call: "moveToCalendar" },
            { tag: "open", command: "open-window", keys: "Ctrl+O", key: Qt.Key_O, held: Qt.ControlModifier, call: "openWindow" },
            { tag: "next", command: "next-message", keys: "Ctrl+.", key: Qt.Key_Period, held: Qt.ControlModifier, call: "move next-event" },
            { tag: "previous", command: "previous-message", keys: "Ctrl+Shift+.", key: Qt.Key_Period, held: shifted, call: "move previous-event" },
            { tag: "taller", command: "zoom-in", keys: "Ctrl++", key: Qt.Key_Plus, held: Qt.ControlModifier, call: "tallerHours 1" },
            { tag: "lower", command: "zoom-out", keys: "Ctrl+-", key: Qt.Key_Minus, held: Qt.ControlModifier, call: "tallerHours -1" }
        ]
    }
    function test_the_calendars_keys_are_the_calendars(data: var) {
        const host = make()
        // Mail has none for a new meeting.
        if (data.command.length > 0)
            host.commands.append({ commandId: data.command, keys: data.keys, ready: true })
        host.calendarView.fillWorkWeek()
        host.screen.show("calendar")
        const grid = find(host, "calendarHours")
        tryVerify(() => grid.activeFocus)
        host.calendarView.choose(0)
        host.commands.calls = []
        host.calendarView.calls = []
        keyClick(data.key, data.held)
        verify(host.calendarView.calls.some(call => call.startsWith(data.call)), host.calendarView.calls.join(", "))
        compare(host.commands.calls, [])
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

    function test_the_search_field_looks_for_events() {
        const host = make()
        const field = find(host, "searchBoxField")
        host.commands.run("show-calendar")
        compare(field.placeholderText, "Search the calendar")
        keyClick(Qt.Key_E, Qt.ControlModifier)
        verify(field.activeFocus)
        keyClick(Qt.Key_P)
        tryVerify(() => host.calendarSearch.calls.includes("setText p"))
        const list = find(host, "calendarSearch")
        tryCompare(list, "visible", true)
        verify(host.screen.calendar && !host.search.active, "mail is not searched")
        compare(host.search.calls.filter(call => call.startsWith("setText")), [])
        // Tab goes from the × to the filters, Down to the events, and Up from the first one back.
        keyClick(Qt.Key_Tab)
        verify(find(host, "searchClear").activeFocus)
        keyClick(Qt.Key_Tab)
        verify(find(list, "filter-calendar").activeFocus)
        host.commands.run("search")
        verify(field.activeFocus)
        keyClick(Qt.Key_Down)
        const control = find(list, "agendaControl")
        tryCompare(control, "activeFocus", true)
        keyClick(Qt.Key_Down)
        compare(host.calendarSearch.currentRow, 2)
        keyClick(Qt.Key_Up)
        tryCompare(field, "activeFocus", true)
        keyClick(Qt.Key_Escape)
        verify(!host.calendarSearch.active)
        compare(field.text, "")
        tryCompare(find(host, "calendarArea"), "activeFocus", true)
    }

    function test_a_search_among_the_events_ends_with_the_place_data() {
        return [{ tag: "mail", command: "show-mail" }, { tag: "contacts", command: "show-contacts" },
                { tag: "the calendar again", command: "show-calendar" }]
    }
    function test_a_search_among_the_events_ends_with_the_place(data) {
        const host = make()
        host.commands.run("show-calendar")
        host.calendarSearch.find()
        const field = find(host, "searchBoxField")
        compare(field.text, "planning")
        host.commands.run(data.command)
        verify(!host.calendarSearch.active)
        compare(field.text, "")
        compare(host.screen.place, data.command.slice(5))
        host.commands.run("show-calendar")
        verify(!find(host, "calendarSearch").visible)
    }

    function test_down_leads_from_an_event_back_to_the_others() {
        const host = make({ width: 500 })
        host.commands.run("show-calendar")
        host.calendarSearch.find()
        const area = find(host, "calendarArea")
        area.focusBody(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        host.eventDetails.show("standUp", true)
        keyClick(Qt.Key_Return)
        tryVerify(() => area.canGoBack)
        area.showResults(Qt.TabFocusReason)
        verify(!area.canGoBack)
        tryCompare(find(find(host, "calendarSearch"), "agendaControl"), "activeFocus", true)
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
        // Its own pane stands in the folders' place, as wide as they are.
        const pane = find(host, "calendarPane")
        const folders = find(host, "folderPane")
        verify(pane.visible && !folders.visible)
        compare(Qt.rect(pane.x, pane.y, pane.width, pane.height), Qt.rect(folders.x, folders.y, folders.width, folders.height))
        verify(find(pane, "showCalendar").current && !find(pane, "showMail").current)
        verify(find(pane, "calendarList").visible)
        // The same command again changes nothing.
        find(pane, "smallMonthDays").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_2, Qt.ControlModifier)
        verify(find(pane, "smallMonthDays").activeFocus)
        keyClick(Qt.Key_1, Qt.ControlModifier)
        verify(list.visible && !calendar.visible)
        verify(find(host, "messageList").activeFocus)
        verify(folders.visible && !pane.visible)
        compare(host.calendarView.calls[host.calendarView.calls.length - 1], "setShown false")
    }

    // Making and changing events comes with the object that answers for it; the week can be set.
    function test_the_calendar_offers_only_what_the_core_answers() {
        const host = make()
        host.calendarView.fillWorkWeek()
        keyClick(Qt.Key_2, Qt.ControlModifier)
        const calendar = find(host, "calendarArea")
        verify(calendar.editable)
        host.screen.quickEvent = null
        verify(!calendar.editable)
        mouseClick(find(host, "calendarMoreButton"))
        const menu = findChild(find(host, "calendarMoreButton"), "calendarMoreMenu") ?? find(host, "calendarMoreMenu")
        tryVerify(() => menu.opened)
        const line = (name) => findChild(menu.contentItem, name)
        verify(line("more-date").visible && line("more-taller").visible)
        for (const name of ["more-weeks", "more-zone", "more-settings"])
            verify(line(name).visible && line(name).height > 0, name)
        const setting = spy(host.screen, "settingRequested")
        line("more-settings").triggered()
        compare(setting.count, 1)
        compare(setting.signalArguments[0][0], "Calendar")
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
        for (const name of ["meetingArea", "mainHeader", "calendarPane", "calendarAgenda"]) {
            keyClick(Qt.Key_F6)
            verify(host.screen.within(host.screen.focusItem, find(host, name)), name)
        }
        keyClick(Qt.Key_F6, Qt.ShiftModifier)
        verify(host.screen.within(host.screen.focusItem, find(host, "calendarPane")))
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
        for (const name of ["mainHeader", "calendarPane", "calendarArea"]) {
            keyClick(Qt.Key_F6)
            verify(host.screen.within(host.screen.focusItem, find(host, name)), name)
        }
    }

    function test_the_foot_of_the_calendar_s_pane_brings_mail_back() {
        const host = make()
        host.calendarView.fillWorkWeek()
        mouseClick(find(host, "showCalendar"))
        verify(find(host, "calendarArea").visible)
        mouseClick(find(find(host, "calendarPane"), "showMail"))
        verify(find(host, "messageListPane").visible && find(host, "folderPane").visible)
        verify(find(host, "messageList").activeFocus)
        // A folder is opened there with a key, as before.
        find(host, "folderTree").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        verify(find(host, "messageList").visualFocus)
    }

    function test_the_calendar_s_pane_acts_on_the_calendar() {
        const host = make()
        host.calendarView.fillWorkWeek()
        keyClick(Qt.Key_2, Qt.ControlModifier)
        const pane = find(host, "calendarPane")
        host.calendarView.calls = []
        mouseClick(find(pane, "newEvent"))
        compare(host.calendarView.calls, ["newEvent"])
        // The calendars are the core's, and are hidden and shown there.
        host.calendars.fill()
        waitForRendering(pane)
        pane.focusCalendars(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Space)
        compare(host.calendars.calls, ["setShown 1 false"])
        // A day that is chosen leaves the keyboard where it is.
        const days = find(pane, "smallMonthDays")
        days.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        compare(host.smallMonth.calls, ["moveCursor 1", "choose 16"])
        verify(days.activeFocus)
        // The calendar's own keys are its keys here too, also those that mail has a command for.
        host.commands.append({ commandId: "new-mail", keys: "Ctrl+N", ready: true })
        host.commands.calls = []
        host.calendarView.calls = []
        keyClick(Qt.Key_N, Qt.ControlModifier)
        keyClick(Qt.Key_T, Qt.ControlModifier)
        keyClick(Qt.Key_Down, Qt.AltModifier)
        compare(host.calendarView.calls, ["newEvent", "goToday", "goBy week 1"])
        compare(host.commands.calls, [])
        // Nothing can be made without a calendar.
        host.calendarView.state = "none"
        verify(!find(pane, "newEvent").enabled)
        host.calendarView.state = "ready"
        host.screen.quickEvent = null
        verify(!find(pane, "newEvent").enabled)
        keyClick(Qt.Key_B, Qt.ControlModifier)
        tryVerify(() => !pane.visible)
        verify(find(host, "calendarHours").activeFocus)
    }

    function test_something_new_from_anywhere() {
        const host = withContacts()
        host.calendarView.fillWorkWeek()
        host.calendarView.calls = []
        host.contactsPane.calls = []
        keyClick(Qt.Key_A, Qt.ControlModifier | Qt.ShiftModifier)
        verify(host.screen.calendar)
        tryVerify(() => host.calendarView.calls.includes("newEvent"))
        keyClick(Qt.Key_C, Qt.ControlModifier | Qt.ShiftModifier)
        verify(host.screen.contactsShown)
        tryVerify(() => host.contactsPane.calls.includes("newContact"))
        // Nothing can be made without a calendar; it is shown all the same.
        host.calendarView.state = "none"
        host.calendarView.calls = []
        host.commands.requested("new-event")
        verify(host.screen.calendar)
        wait(0)
        verify(!host.calendarView.calls.includes("newEvent"))
    }

    // In a reply the same keys attach a file and show Cc (DESIGN §4.2).
    function test_the_keys_of_something_new_are_a_reply_s_own() {
        const host = make()
        host.reading.fill("plain")
        host.compose.inlineDraft = "7"
        tryVerify(() => host.screen.reply && host.screen.reply.visible)
        const reply = host.screen.reply
        const listed = find(host, "commandShortcuts")
        const free = keys => {
            for (let at = 0; at < listed.count; ++at) {
                if (listed.objectAt(at).keys === keys)
                    return listed.objectAt(at).enabled
            }
            return null
        }
        find(host, "messageList").forceActiveFocus(Qt.TabFocusReason)
        verify(free("Ctrl+Shift+A") && free("Ctrl+Shift+C") && free("Ctrl+Shift+B"))
        reply.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => reply.view.listening)
        compare([free("Ctrl+Shift+A"), free("Ctrl+Shift+C"), free("Ctrl+Shift+B")], [false, false, false])
        verify(free("F9"))
    }

    // --- Reminders ---

    function test_the_reminder_is_on_the_card_of_every_place() {
        const host = withContacts()
        host.nextMeeting.show("reminder")
        for (const [key, name] of [[Qt.Key_1, "folderPane"], [Qt.Key_2, "calendarPane"], [Qt.Key_3, "contactPlacesPane"]]) {
            keyClick(key, Qt.ControlModifier)
            const pane = find(host, name)
            tryVerify(() => pane.visible)
            verify(find(pane, "reminderDone").visible, name)
            compare(find(pane, "nextMeetingButton").Accessible.description, "Opens the event in the calendar")
        }
        mouseClick(find(find(host, "contactPlacesPane"), "reminderDone"))
        compare(host.meetingReminder.calls, ["done"])
        verify(!find(find(host, "contactPlacesPane"), "reminderButtons").visible)
        compare(find(find(host, "contactPlacesPane"), "nextMeetingButton").Accessible.description, "Opens the agenda")
    }

    function test_what_came_while_it_was_closed() {
        const host = make()
        const panel = find(host, "remindersPanel")
        verify(!panel.visible)
        const list = find(host, "messageList")
        list.forceActiveFocus(Qt.TabFocusReason)
        host.reminders.fill()
        waitForRendering(host)
        verify(panel.visible && list.activeFocus)
        // At the lower left, over the panes and not over the status bar.
        compare(leftOf(host, "remindersPanel"), Theme.space12)
        compare(panel.mapToItem(host, 0, panel.height).y, find(host, "statusBar").mapToItem(host, 0, 0).y - Theme.space12)
        // F6 comes to it, before the header.
        const within = (name) => host.screen.within(host.screen.focusItem, find(host, name))
        for (const name of ["readingArea", "remindersPanel", "mainHeader"]) {
            keyClick(Qt.Key_F6)
            verify(within(name), name)
        }
        keyClick(Qt.Key_F6, Qt.ShiftModifier)
        verify(find(host, "remindersGotIt").activeFocus)
        keyClick(Qt.Key_Return)
        tryCompare(host.reminders, "calls", ["gotIt"])
        verify(!panel.visible)
        tryVerify(() => list.activeFocus)
        // What was over by itself leaves the keyboard on the list as well.
        host.reminders.fill()
        panel.forceActiveFocus(Qt.TabFocusReason)
        host.reminders.rows = []
        tryVerify(() => list.activeFocus)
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
        // Its pane lies over the grid, and closes after a choice in the month or Esc (§3.44).
        const pane = find(host, "calendarPane")
        keyClick(Qt.Key_B, Qt.ControlModifier)
        tryCompare(pane, "x", 0)
        verify(host.screen.folderOverlay && find(host, "overlayShadow").visible)
        verify(find(pane, "newEvent").activeFocus)
        keyClick(Qt.Key_Escape)
        verify(!host.screen.folderOverlay && find(host, "calendarHours").activeFocus)
        keyClick(Qt.Key_B, Qt.ControlModifier)
        tryCompare(pane, "x", 0)
        find(pane, "smallMonthDays").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        compare(host.smallMonth.calls, ["choose 15"])
        verify(!host.screen.folderOverlay && find(host, "calendarHours").activeFocus)
        keyClick(Qt.Key_B, Qt.ControlModifier)
        tryCompare(pane, "x", 0)
        host.calendarView.calls = []
        mouseClick(find(pane, "newEvent"))
        verify(!host.screen.folderOverlay)
        verify(host.calendarView.calls.includes("newEvent"))
    }

    // A colleague's calendar that is in the list already: its row has the keyboard, whatever was shown.
    function test_the_row_of_a_calendar_is_wanted_data() {
        return [{ tag: "wide", width: 1400, narrow: false }, { tag: "hidden", width: 1400, narrow: false }, { tag: "narrow", width: 800, narrow: true }]
    }
    function test_the_row_of_a_calendar_is_wanted(data) {
        const host = make({ width: data.width })
        host.calendars.fill()
        host.calendarView.fillWorkWeek()
        host.mainView.folderPaneShown = data.tag !== "hidden"
        compare(host.screen.narrow, data.narrow)
        verify(host.screen.mail)
        host.calendars.rowWanted(3)
        verify(host.screen.calendar)
        verify(host.screen.foldersShown)
        compare(host.screen.folderOverlay, data.narrow)
        const list = find(host, "calendarList")
        tryCompare(list, "activeFocus", true)
        verify(list.visualFocus)
        tryVerify(() => find(host, "calendarRow3").focusShown)
        // Once more, while it is shown.
        host.calendars.rowWanted(1)
        tryVerify(() => find(host, "calendarRow1").focusShown)
        verify(host.screen.foldersShown)
    }

    // --- The contacts --------------------------------------------------------------------------------------------------------------

    function withContacts(properties) {
        const host = make(properties)
        host.contacts.fill()
        host.contactsPane.fill()
        host.contactDetails.showPerson()
        host.contacts.calls = []
        return host
    }

    function test_the_contacts_take_the_list_s_place() {
        const host = withContacts()
        const list = find(host, "messageListPane")
        const header = find(host, "mainHeader")
        keyClick(Qt.Key_3, Qt.ControlModifier)
        const people = find(host, "contactsPane")
        const page = find(host, "contactPage")
        verify(people.visible && page.visible && find(host, "contactPlacesPane").visible)
        verify(!list.visible && !find(host, "readingArea").visible && !find(host, "folderPane").visible)
        verify(host.contacts.calls.includes("setShown true"))
        verify(find(host, "contactsList").activeFocus)
        // Where mail had them, to the pixel.
        compare(leftOf(host, "contactsPane"), leftOf(host, "messageListPane"))
        compare(people.width, list.width)
        compare(leftOf(host, "contactPage"), leftOf(host, "readingArea"))
        compare(find(host, "contactPlacesPane").width, find(host, "folderPane").width)
        verify(!find(host, "readingToggle").visible, "there is no reading pane to hide")
        // The same command again changes nothing.
        find(host, "contactPlaces").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_3, Qt.ControlModifier)
        verify(find(host, "contactPlaces").activeFocus)
        keyClick(Qt.Key_1, Qt.ControlModifier)
        verify(list.visible && !people.visible && !page.visible)
        verify(find(host, "messageList").activeFocus)
        compare(host.contacts.calls[host.contacts.calls.length - 1], "setShown false")
        verify(header.hasReadingPane)
    }

    function test_the_line_beside_the_contacts_is_the_list_s() {
        const host = withContacts()
        keyClick(Qt.Key_3, Qt.ControlModifier)
        verify(!find(host, "listSplitter").visible)
        const line = find(host, "contactsSplitter")
        line.moved(400)
        const people = find(host, "contactsPane")
        compare(people.width, 400)
        keyClick(Qt.Key_1, Qt.ControlModifier)
        compare(find(host, "messageListPane").width, 400)
    }

    function test_f6_goes_round_the_contacts() {
        const host = withContacts()
        keyClick(Qt.Key_3, Qt.ControlModifier)
        for (const name of ["contactPage", "mainHeader", "contactPlacesPane", "contactsPane"]) {
            keyClick(Qt.Key_F6)
            verify(host.screen.within(host.screen.focusItem, find(host, name)), name)
        }
        keyClick(Qt.Key_F6, Qt.ShiftModifier)
        verify(host.screen.within(host.screen.focusItem, find(host, "contactPlacesPane")))
    }

    function test_the_search_field_looks_through_the_contacts() {
        const host = withContacts()
        const field = find(host, "searchBoxField")
        compare(field.placeholderText, "Search mail and people")
        keyClick(Qt.Key_3, Qt.ControlModifier)
        compare(field.placeholderText, "Search contacts")
        keyClick(Qt.Key_E, Qt.ControlModifier)
        keyClick(Qt.Key_P)
        tryVerify(() => host.contacts.calls.includes("search p"))
        host.contacts.searchText = "p"
        verify(!host.search.active && host.screen.contactsShown, "mail is not searched")
        keyClick(Qt.Key_Down)
        verify(find(host, "contactsList").activeFocus)
        // In mail the field has mail's words, and here again these.
        keyClick(Qt.Key_1, Qt.ControlModifier)
        compare(field.text, "")
        keyClick(Qt.Key_3, Qt.ControlModifier)
        compare(field.text, "p")
        keyClick(Qt.Key_E, Qt.ControlModifier)
        keyClick(Qt.Key_Escape)
        compare(host.contacts.calls[host.contacts.calls.length - 1], "search ")
        verify(!host.contacts.calls.some(call => call.startsWith("askDirectory")))
    }

    function test_only_enter_asks_a_directory() {
        const host = withContacts()
        keyClick(Qt.Key_3, Qt.ControlModifier)
        host.contacts.state = "directory"
        keyClick(Qt.Key_E, Qt.ControlModifier)
        keyClick(Qt.Key_P)
        tryVerify(() => host.contacts.calls.includes("search p"))
        verify(!host.contacts.calls.includes("askDirectory p"))
        keyClick(Qt.Key_Return)
        verify(host.contacts.calls.includes("askDirectory p"))
        verify(find(host, "searchBoxField").activeFocus, "more can be typed")
    }

    function test_a_new_contact_from_anywhere_data() {
        return [{ tag: "places", from: "contactPlaces" }, { tag: "list", from: "contactsList" },
                { tag: "header", from: "folderToggle" }, { tag: "search", from: "searchBoxField" }]
    }
    function test_a_new_contact_from_anywhere(data) {
        const host = withContacts()
        keyClick(Qt.Key_3, Qt.ControlModifier)
        host.contactsPane.calls = []
        find(host, data.from).forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_N, Qt.ControlModifier)
        compare(host.contactsPane.calls, ["newContact"])
    }

    // "Edit" in the small card and in a toast.
    function test_the_form_opens_over_mail() {
        const host = withContacts()
        host.contactForm.fillEdit()
        host.contactDetails.editRequested()
        const form = findChild(host.screen, "contactForm")
        verify(form, "the form")
        tryVerify(() => form.opened)
        verify(find(host, "messageListPane").visible)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !form.visible)
        verify(find(host, "messageList").activeFocus)
    }

    function test_a_sender_opens_the_small_card() {
        const host = withContacts()
        host.reading.fill("message")
        const sender = find(host, "senderRow")
        sender.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        const name = () => findChild(host.T.Overlay.overlay, "cardName")
        tryVerify(() => name()?.visible ?? false)
        compare(host.personCard.calls[0].split(" ")[0], "openFor")
        compare(host.personCard.calls[0].split(" ")[2], "7", "with the message's account")
        keyClick(Qt.Key_Escape)
        tryVerify(() => sender.activeFocus)
    }

    function test_the_contacts_in_a_narrow_window() {
        const host = withContacts({ width: 700 })
        keyClick(Qt.Key_3, Qt.ControlModifier)
        const people = find(host, "contactsPane")
        const page = find(host, "contactPage")
        verify(people.visible && !page.visible)
        compare(leftOf(host, "contactsPane"), 0)
        verify(!find(host, "contactPlacesPane").visible)
        keyClick(Qt.Key_Return)
        verify(!people.visible && page.visible)
        verify(host.screen.canGoBack && host.screen.focusItem.visualFocus)
        keyClick(Qt.Key_Left, Qt.AltModifier)
        verify(people.visible && !page.visible)
        verify(find(host, "contactsList").visualFocus)
        // The places float over it, until one is chosen.
        keyClick(Qt.Key_B, Qt.ControlModifier)
        tryCompare(find(host, "contactPlacesPane"), "x", 0)
        verify(find(host, "contactPlaces").activeFocus)
        verify(find(host, "overlayShadow").visible)
        keyClick(Qt.Key_Return)
        verify(!host.screen.folderOverlay)
        verify(find(host, "contactsList").visualFocus)
        keyClick(Qt.Key_B, Qt.ControlModifier)
        keyClick(Qt.Key_Escape)
        verify(!host.screen.folderOverlay)
        verify(find(host, "contactsList").activeFocus)
    }

    function test_a_group_is_named_where_the_places_were_hidden_data() {
        return [{ tag: "wide", width: 1200 }, { tag: "narrow", width: 700 }]
    }
    function test_a_group_is_named_where_the_places_were_hidden(data) {
        const host = withContacts({ width: data.width })
        keyClick(Qt.Key_3, Qt.ControlModifier)
        if (host.screen.foldersShown)
            keyClick(Qt.Key_B, Qt.ControlModifier)
        verify(!host.screen.foldersShown)
        host.contactsPane.rename(6)
        verify(host.contactsPane.editRow >= 0)
        verify(host.screen.foldersShown)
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
                       "folderTree", "showMail", "showCalendar", "showContacts",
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

    // Files with mail over the folders (DESIGN §3.43). What a system drags in can't be made here: the area is told where it is.
    function test_files_over_a_folder() {
        const host = make()
        const area = find(host, "filesDrop")
        const pane = find(host, "folderPane")
        const label = findChild(find(host, "filesDropLabel"), "dragLabel")
        verify(!label.visible)
        const row = [1, 2, 3, 4].find(at => pane.rowAt(Qt.point(pane.width / 2, at * Theme.scaled(Theme.control))) > 0)
        const over = Qt.point(pane.width / 2, row * Theme.scaled(Theme.control))
        const event = { x: over.x, y: over.y, accepted: true }
        MailFiles.calls = []
        area.urls = ["file:///old/a.png"]
        area.follow(event)
        verify(!event.accepted && area.targetRow === -1 && !label.visible)
        verify(!area.take())
        area.urls = ["file:///old/a.eml", "file:///old/b.eml"]
        area.follow(event)
        verify(event.accepted)
        compare(area.targetRow, pane.rowAt(over))
        compare(pane.dropRow, area.targetRow)
        verify(label.visible)
        compare(findChild(label, "dragText").text, "Bring 2 messages into Travel")
        const target = area.targetRow
        verify(area.take())
        compare(MailFiles.calls, ["dropOn 2 " + target])
        verify(!label.visible && pane.dropRow === -1)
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
            wait(find(host, "changeAnswer").hold.gap + 20)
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

    // Enter in the list leads to the first button, which acts on all of them: a double Enter archives nothing.
    function test_a_second_enter_acts_on_none_of_several() {
        const host = make()
        host.actions.select(3)
        tryVerify(() => findChild(host, "severalMessages") !== null)
        find(host, "messageList").forceActiveFocus(Qt.TabFocusReason)
        host.screen.focusReading(Qt.TabFocusReason)
        const archive = find(host, "several-archive")
        verify(archive.visualFocus)
        const before = host.commands.calls.length
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        wait(archive.hold.gap + 20)
        compare(host.commands.calls.length, before)
        keyClick(Qt.Key_Return)
        tryVerify(() => host.commands.calls.length === before + 1)
        compare(host.commands.calls.slice(-1), ["archive"])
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
            compare(findChild(find(host, "drag"), "dragText").text, "Move to " + target.name)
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
        // Each of the others makes the room it needs by itself.
        for (const text of ["keyringText", "keyText"]) {
            host.notices[text] = "Something about it"
            verify(bars.visible, text)
            tryVerify(() => bars.height > 0, 5000, text)
            host.notices[text] = ""
            verify(!bars.visible, text)
        }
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

    // "Clear flag" goes with its line: another Space reads on and doesn't set the flag again.
    function test_a_line_that_goes_leaves_the_keyboard_to_the_message() {
        const host = make()
        host.reading.fill("plain")
        const notes = { labels: false, junk: false, flag: "Flagged · due Friday 18 December", snooze: "", categories: [] }
        host.actions.notes = notes
        waitForRendering(host)
        const clear = findChild(find(host, "flagNote"), "noteEnd")
        clear.forceActiveFocus(Qt.TabFocusReason)
        host.commands.calls = []
        keyClick(Qt.Key_Space)
        tryVerify(() => host.commands.calls.length === 1)
        host.actions.notes = Object.assign({}, notes, { flag: "" })
        tryVerify(() => !clear.activeFocus)
        const now = host.Window.activeFocusItem
        verify(now && now.visible)
        keyClick(Qt.Key_Space)
        compare(host.commands.calls, ["toggle-flag"])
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
