import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The main window without its reading pane (DESIGN §3.1), and where there is room for one pane only (§3.44): the
// list has the room, and a message that is opened stands in its place until one goes back.
TestCase {
    id: testCase

    name: "HiddenPane"
    width: 1400
    height: 850
    visible: true
    when: windowShown

    Component {
        id: hostComponent

        Item {
            id: host

            property int visibility: Window.Windowed
            property alias folders: folders
            property alias messages: messages
            property alias reading: reading
            property alias commands: commands
            property alias mainView: mainView
            property alias agenda: agenda
            property alias calendarView: calendarView
            property alias search: search
            property alias screen: screen
            property alias actions: actions
            property alias compose: compose
            property alias outbox: outbox
            property alias toasts: toasts

            function showMinimized() {}
            function showMaximized() {}
            function showNormal() {}
            function close() {}

            // As the core does it: what is opened stands in the list's place when no pane is beside it.
            function opened() {
                if (!mainView.readingPaneShown || width < 740)
                    mainView.messageOpened = true
            }

            width: 1280
            height: 800

            Core.Folders { id: folders }
            Core.Messages {
                id: messages

                function clickRow(row: int) {
                    record("clickRow " + row)
                    selectRow(row)
                    reading.fill("plain")
                    host.opened()
                }
            }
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
            Core.SmallMonth { id: smallMonth }
            Core.Calendars { id: calendars }
            Core.CalendarZones { id: calendarZones }
            Core.CalendarSearch { id: calendarSearch }
            Core.MeetingReminder {
                id: meetingReminder

                next: nextMeeting
            }
            Core.Reminders { id: reminders }
            Core.Search {
                id: search

                function clickRow(row: int) {
                    record("clickRow " + row)
                    selectRow(row)
                    reading.fill("plain")
                    host.opened()
                }
            }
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
            Core.Outbox {
                id: outbox

                function openRow(row: int) {
                    record("openRow " + row)
                    selectRow(row)
                    host.opened()
                }
            }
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

    function init() {
        Session.reset()
    }

    function cleanup() {
        Session.reset()
    }

    function make(properties) {
        const host = createTemporaryObject(hostComponent, testCase, properties ?? {})
        host.folders.fill("")
        host.mainView.readingPaneShown = false
        host.screen.focusStart()
        waitForRendering(host)
        return host
    }

    function find(host, name) {
        const found = findChild(host, name)
        verify(found, name)
        return found
    }

    function row(host, at) {
        const list = find(host, "messageList").contentItem
        list.forceLayout()
        return list.itemAtIndex(at)
    }

    function opens(host, call) {
        call()
        tryVerify(() => find(host, "readingArea").visible)
        verify(!find(host, "messageListPane").visible)
    }

    function inTheList(host) {
        tryVerify(() => find(host, "messageListPane").visible && !find(host, "readingArea").visible)
        tryVerify(() => find(host, "messageList").activeFocus)
    }

    // --- Room -------------------------------------------------------------------------------------------

    function test_the_list_has_the_room_of_the_pane() {
        const host = make()
        const list = find(host, "messageListPane")
        const right = item => item.mapToItem(host, item.width, 0).x
        compare(right(list), host.width)
        verify(!find(host, "readingArea").visible)
        verify(!find(host, "listSplitter").visible)
        verify(find(host, "folderSplitter").visible)
        compare(find(host, "readingToggle").Accessible.name, "Show the reading pane")
        mouseClick(find(host, "readingToggle"))
        compare(host.mainView.calls, ["setReadingPaneShown true"])
        verify(find(host, "readingArea").visible && find(host, "listSplitter").visible)
        compare(right(list), find(host, "readingArea").x - Theme.splitterLine, "its own width again")
        compare(find(host, "readingToggle").Accessible.name, "Hide the reading pane")
    }

    // It doesn't hide by itself before there is room for one pane only.
    function test_the_folders_stay_down_to_740() {
        const host = make({ width: 740 })
        verify(!host.screen.narrow)
        tryVerify(() => find(host, "folderPane").visible)
        const list = find(host, "messageListPane")
        verify(list.width >= Theme.listPaneMin)
        verify(find(host, "readingToggle").visible)
        host.width = 739
        verify(host.screen.narrow)
        tryVerify(() => !find(host, "folderPane").visible)
        verify(!find(host, "readingToggle").visible)
        host.width = 1000
        host.mainView.readingPaneShown = true
        verify(host.screen.narrow, "with the pane beside the list they do earlier")
    }

    // Whether the reading pane is hidden is the mail's.
    function test_the_calendar_has_all_the_room() {
        const host = make()
        opens(host, () => mouseClick(row(host, 1)))
        host.commands.run("show-calendar")
        verify(find(host, "calendarArea").visible)
        verify(!find(host, "listSplitter").visible && !find(host, "readingArea").visible)
        verify(!find(host, "readingToggle").visible)
        host.commands.run("show-mail")
        verify(find(host, "readingArea").visible, "the message is still open")
        tryVerify(() => find(host, "readingArea").activeFocus)
    }

    // --- Opening, and back -----------------------------------------------------------------------------

    function test_the_arrows_only_choose() {
        const host = make()
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_End)
        keyClick(Qt.Key_Home)
        verify(host.messages.calls.length > 0)
        verify(!host.messages.calls.some(call => call.startsWith("clickRow")))
        mouseClick(row(host, 2), 60, 20, Qt.LeftButton, Qt.ControlModifier)
        mouseClick(row(host, 3), 60, 20, Qt.LeftButton, Qt.ShiftModifier)
        wait(20)
        verify(!host.mainView.messageOpened)
        verify(find(host, "messageListPane").visible)
        verify(find(host, "messageList").activeFocus)
    }

    function test_a_click_opens_and_three_ways_lead_back_data() {
        return [{ tag: "arrow", back: host => mouseClick(find(host, "backToList")), shown: false },
                { tag: "Esc", back: () => keyClick(Qt.Key_Escape), shown: true },
                { tag: "Alt+Left", back: () => keyClick(Qt.Key_Left, Qt.AltModifier), shown: true }]
    }

    function test_a_click_opens_and_three_ways_lead_back(data) {
        const host = make()
        const list = find(host, "messageList").contentItem
        // Somewhere further down.
        list.contentY = Math.min(100, list.contentHeight - list.height)
        const scrolled = list.contentY
        const at = Math.max(1, list.firstRow + 1)
        opens(host, () => mouseClick(row(host, at)))
        const area = find(host, "readingArea")
        compare(area.x, host.screen.listX + Theme.splitterLine)
        compare(area.x + area.width, host.width)
        tryVerify(() => area.activeFocus)
        const arrow = find(host, "backToList")
        compare(arrow.Accessible.name, "Back to Inbox")
        compare(arrow.toolTipText, "Back to Inbox (Esc)")
        compare(find(area, "placeName").text, "Inbox")
        verify(arrow.mapToItem(host, 0, 0).x < find(host, "reply").mapToItem(host, 0, 0).x)
        wait(Application.styleHints.mouseDoubleClickInterval + 20)
        data.back(host)
        inTheList(host)
        compare(host.messages.currentRow, at)
        compare(list.contentY, scrolled)
        compare(find(host, "messageList").visualFocus, true, "its row is marked")
    }

    function test_enter_opens() {
        const host = make()
        keyClick(Qt.Key_Down)
        const chosen = host.messages.currentRow
        opens(host, () => keyClick(Qt.Key_Return))
        tryVerify(() => find(host, "readingArea").activeFocus)
        verify(host.messages.calls.includes("clickRow " + chosen))
        keyClick(Qt.Key_Escape)
        inTheList(host)
    }

    // The message is still being read when it is opened: the keyboard goes on to it then.
    function test_the_keyboard_goes_on_to_the_message() {
        const host = make()
        host.reading.fill("none")
        host.mainView.messageOpened = true
        const arrow = find(host, "backToList")
        tryVerify(() => arrow.activeFocus)
        host.reading.fill("plain")
        verify(!arrow.activeFocus && find(host, "readingArea").activeFocus)
        verify(host.Window.activeFocusItem.contentY !== undefined, "the arrows scroll")
        // Taken elsewhere meanwhile, it stays there.
        host.reading.fill("none")
        host.screen.focusReading(Qt.TabFocusReason)
        find(host, "folderTree").forceActiveFocus(Qt.TabFocusReason)
        host.reading.fill("plain")
        verify(find(host, "folderTree").activeFocus)
    }

    // With several chosen none of them is the one.
    function test_enter_with_several_chosen() {
        const host = make()
        keyClick(Qt.Key_Down)
        verify(host.messages.currentRow >= 0)
        host.actions.select(3)
        host.messages.calls = []
        keyClick(Qt.Key_Return)
        wait(20)
        verify(!host.mainView.messageOpened)
        compare(host.messages.calls.filter(call => call.startsWith("clickRow")), [])
        verify(find(host, "messageList").activeFocus)
        // With one again, it opens.
        host.actions.select(0)
        opens(host, () => keyClick(Qt.Key_Return))
    }

    // What has the keys keeps them: the message under it stays.
    function test_alt_left_waits_for_an_open_panel_data() {
        return [{ tag: "times", command: "snooze-date", name: "timePicker" },
                { tag: "folders", command: "move", name: "folderPicker" },
                { tag: "sheet", command: "shortcuts", name: "shortcutSheet" }]
    }

    function test_alt_left_waits_for_an_open_panel(data) {
        const host = make()
        opens(host, () => mouseClick(row(host, 1)))
        tryVerify(() => find(host, "readingArea").activeFocus)
        host.commands.requested(data.command)
        const panel = find(host, data.name)
        tryVerify(() => panel.engaged)
        keyClick(Qt.Key_Left, Qt.AltModifier)
        wait(50)
        verify(panel.engaged && host.mainView.messageOpened)
        keyClick(Qt.Key_Escape)
        // From the month it goes back to the choices first.
        if (panel.engaged)
            keyClick(Qt.Key_Escape)
        tryVerify(() => !panel.engaged)
        verify(host.mainView.messageOpened)
        keyClick(Qt.Key_Left, Qt.AltModifier)
        inTheList(host)
    }

    // Alt alone closes a menu, as Qt has it everywhere; Left then goes back.
    function test_alt_left_with_a_menu_open() {
        const host = make()
        opens(host, () => mouseClick(row(host, 1)))
        tryVerify(() => find(host, "readingArea").activeFocus)
        keyClick(Qt.Key_F10)
        const menu = find(host, "mainMenu")
        tryVerify(() => menu.opened)
        keyPress(Qt.Key_Alt)
        verify(!menu.engaged && host.mainView.messageOpened)
        keyClick(Qt.Key_Left, Qt.AltModifier)
        keyRelease(Qt.Key_Alt)
        inTheList(host)
        tryVerify(() => !menu.visible)
        verify(find(host, "messageList").activeFocus, "the menu leaves the keyboard there")
    }

    // The first press opens it here, the second still counts for the row.
    function test_a_double_click_opens_a_window_and_the_list_stays() {
        const host = make()
        const at = row(host, 1).mapToItem(host, 90, 30)
        mouseClick(host, at.x, at.y)
        verify(find(host, "readingArea").visible)
        mousePress(host, at.x + 2, at.y + 1)
        compare(host.commands.calls, ["open-window"])
        mouseRelease(host, at.x + 2, at.y + 1)
        inTheList(host)
        verify(!find(host, "secondPress").visible)
        compare(host.messages.currentRow, 1)
    }

    function test_a_press_elsewhere_right_after_is_the_message_s() {
        const host = make()
        mouseClick(row(host, 1))
        verify(find(host, "secondPress").visible)
        // Its place is known once it is drawn.
        waitForRendering(find(host, "readingToolbar"))
        verify(find(host, "secondPress").visible)
        mouseClick(find(host, "backToList"))
        compare(host.commands.calls, [])
        inTheList(host)
    }

    function test_a_second_press_later_is_the_message_s() {
        const host = make()
        const at = row(host, 1).mapToItem(host, 90, 30)
        mouseClick(host, at.x, at.y)
        tryVerify(() => !find(host, "secondPress").visible, 5000)
        mouseClick(host, at.x, at.y)
        compare(host.commands.calls, [])
        verify(find(host, "readingArea").visible)
    }

    // A menu that is open over the message closes first.
    function test_escape_closes_a_menu_first() {
        const host = make()
        opens(host, () => mouseClick(row(host, 1)))
        host.commands.run("main-menu")
        const menu = find(host, "actionsHost").mainMenu
        tryVerify(() => menu.opened)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menu.visible)
        verify(find(host, "readingArea").visible)
        keyClick(Qt.Key_Escape)
        inTheList(host)
    }

    // "Open nothing", or no message is left: the core goes back.
    function test_the_core_goes_back() {
        const host = make()
        opens(host, () => mouseClick(row(host, 1)))
        tryVerify(() => find(host, "readingArea").activeFocus)
        host.mainView.messageOpened = false
        inTheList(host)
    }

    function test_a_notification_opens_in_the_same_place() {
        const host = make()
        host.reading.fill("plain")
        host.mainView.messageOpened = true
        tryVerify(() => find(host, "readingArea").activeFocus)
        verify(!find(host, "messageListPane").visible)
    }

    function test_a_folder_closes_the_message() {
        const host = make()
        opens(host, () => mouseClick(row(host, 1)))
        find(host, "folderTree").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        host.mainView.messageOpened = false
        inTheList(host)
        verify(find(host, "messageList").visualFocus)
    }

    // --- Hiding and showing ----------------------------------------------------------------------------

    function test_hiding_goes_to_the_list_and_showing_keeps_the_focus() {
        const host = make()
        host.mainView.readingPaneShown = true
        host.reading.fill("plain")
        mouseClick(row(host, 1))
        keyClick(Qt.Key_Return)
        verify(find(host, "readingArea").activeFocus)
        host.mainView.setReadingPaneShown(false)
        inTheList(host)
        opens(host, () => keyClick(Qt.Key_Return))
        tryVerify(() => find(host, "readingArea").activeFocus)
        const at = host.Window.activeFocusItem
        host.mainView.setReadingPaneShown(true)
        wait(20)
        verify(find(host, "messageListPane").visible && find(host, "readingArea").visible)
        verify(host.Window.activeFocusItem === at, "it stays where it is")
        verify(!find(host, "backToList").visible)
    }

    // An answer that is being written keeps its place, over the whole width.
    function test_hiding_while_an_answer_is_written() {
        const host = make()
        host.mainView.readingPaneShown = true
        host.reading.fill("plain")
        host.compose.inlineDraft = "7"
        host.compose.raiseRequested("7")
        tryVerify(() => host.screen.reply?.activeFocus)
        const reply = host.screen.reply
        host.mainView.readingPaneShown = false
        host.mainView.messageOpened = true
        wait(20)
        verify(host.screen.reply === reply && reply.visible && reply.activeFocus)
        verify(!find(host, "messageListPane").visible)
        compare(find(host, "readingArea").x, find(host, "messageListPane").x)
    }

    function test_a_narrow_window_has_one_pane() {
        const host = make({ width: 1280 })
        host.mainView.readingPaneShown = true
        host.reading.fill("plain")
        mouseClick(row(host, 1))
        keyClick(Qt.Key_Return)
        verify(find(host, "readingArea").activeFocus)
        host.mainView.calls = []
        host.width = 700
        compare(host.mainView.calls, ["setOnePane true true"])
        verify(find(host, "readingArea").visible && !find(host, "messageListPane").visible)
        compare(find(host, "readingArea").width, 700)
        keyClick(Qt.Key_Escape)
        inTheList(host)
        compare(find(host, "messageListPane").width, 700)
        host.width = 1280
        compare(host.mainView.calls, ["setOnePane true true", "backToList", "setOnePane false false"])
        verify(find(host, "readingArea").visible && find(host, "messageListPane").visible)
    }

    // --- Getting narrow and wide while something is open (§3.44) ----------------------------------------------

    // With the pane beside the list, and the keyboard on the message or on the list.
    function beside(onMessage) {
        const host = make({ width: 1280 })
        host.mainView.readingPaneShown = true
        host.reading.fill("plain")
        host.messages.selectRow(1)
        host.agenda.fill()
        if (onMessage)
            host.screen.focusReading(Qt.TabFocusReason)
        else
            host.screen.focusList(Qt.TabFocusReason)
        verify(find(host, onMessage ? "readingArea" : "messageList").activeFocus)
        return host
    }

    // What waits to happen after a change of width has happened.
    function resize(host, width) {
        host.width = width
        waitForRendering(host)
        wait(20)
    }

    function test_what_is_open_stays_in_every_width_data() {
        const popups = [{ name: "mainMenu", open: host => keyClick(Qt.Key_F10) },
                        { name: "moreMenu", open: host => mouseClick(find(host, "moreActions")), onMessage: true },
                        { name: "messageMenu", open: host => mouseClick(row(host, 1), 60, 20, Qt.RightButton), onList: true },
                        { name: "timePicker", open: host => host.commands.requested("snooze-date") },
                        { name: "folderPicker", open: host => host.commands.requested("move") },
                        { name: "commandPalette", open: host => host.commands.requested("command-palette") },
                        { name: "shortcutSheet", open: host => host.commands.requested("shortcuts") },
                        { name: "question", open: host => host.actions.asking = true }]
        const data = []
        for (const popup of popups) {
            for (const onMessage of [true, false])
                data.push(Object.assign({ tag: popup.name + (onMessage ? ", message" : ", list"), from: onMessage }, popup))
        }
        return data
    }

    function test_what_is_open_stays_in_every_width(data) {
        const host = beside(data.from)
        data.open(host)
        const popup = find(host, data.name)
        // The one for times is two in one.
        tryVerify(() => popup.engaged && popup.opened !== false)
        tryVerify(() => host.Window.activeFocusItem.parent !== null && !host.screen.within(host.Window.activeFocusItem, host.screen))
        wait(Theme.fadeNormal)
        const at = host.Window.activeFocusItem
        // A menu belongs to what it was opened from, wherever the keyboard was before.
        const message = data.onMessage || data.from && !data.onList
        const there = () => {
            verify(popup.engaged, "it is open")
            verify(host.Window.activeFocusItem === at, "it has the keyboard")
        }
        resize(host, 700)
        there()
        compare(find(host, "readingArea").visible, message)
        compare(find(host, "messageListPane").visible, !message)
        resize(host, 1280)
        there()
        verify(find(host, "readingArea").visible && find(host, "messageListPane").visible)
        resize(host, 700)
        there()
        compare(find(host, "readingArea").visible, message)
        // Esc closes the topmost first.
        keyClick(Qt.Key_Escape)
        if (popup.engaged)
            keyClick(Qt.Key_Escape)
        tryVerify(() => !popup.engaged)
        compare(host.mainView.messageOpened, message)
        tryVerify(() => find(host, message ? "readingArea" : "messageList").activeFocus)
        keyClick(Qt.Key_Escape)
        inTheList(host)
    }

    // The message is read, and the keyboard is in the header or at its buttons.
    function test_the_message_that_was_read_stays() {
        const host = beside(true)
        find(host, "folderToggle").forceActiveFocus(Qt.TabFocusReason)
        resize(host, 700)
        verify(find(host, "readingArea").visible && find(host, "folderToggle").activeFocus)
        // Another folder, and nothing is read any more.
        resize(host, 1280)
        find(host, "folderTree").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        host.reading.fill("none")
        find(host, "folderToggle").forceActiveFocus(Qt.TabFocusReason)
        resize(host, 700)
        verify(find(host, "messageListPane").visible)
    }

    // The way back has the keyboard and is not needed any more.
    function test_the_keyboard_stays_in_the_message_without_the_arrow() {
        const host = beside(true)
        resize(host, 700)
        find(host, "backToList").forceActiveFocus(Qt.TabFocusReason)
        resize(host, 1280)
        verify(find(host, "readingArea").activeFocus && host.Window.activeFocusItem.visible)
        // Neither is the button that hides the pane where there is one only.
        find(host, "readingToggle").forceActiveFocus(Qt.TabFocusReason)
        resize(host, 700)
        verify(host.Window.activeFocusItem.visible && find(host, "readingArea").activeFocus)
    }

    function test_the_agenda_stays_and_the_mail_as_it_was_data() {
        return [{ tag: "list, agenda", mail: false, meeting: false }, { tag: "list, meeting", mail: false, meeting: true },
                { tag: "message, agenda", mail: true, meeting: false }, { tag: "message, meeting", mail: true, meeting: true },
                { tag: "meeting, menu", mail: false, meeting: true, menu: true },
                { tag: "agenda, menu", mail: true, meeting: false, menu: true }]
    }

    function test_the_agenda_stays_and_the_mail_as_it_was(data) {
        const host = beside(data.mail)
        host.calendarView.view = "agenda"
        host.commands.run("show-calendar")
        const agenda = find(host, "calendarAgenda")
        const meeting = find(host, "meetingArea")
        tryVerify(() => find(host, "agendaControl").activeFocus)
        keyClick(Qt.Key_Down)
        if (data.meeting)
            keyClick(Qt.Key_Return)
        const own = data.meeting ? meeting : agenda
        tryVerify(() => own.activeFocus)
        const menu = find(host, "mainMenu")
        if (data.menu) {
            keyClick(Qt.Key_F10)
            tryVerify(() => menu.opened)
        }
        const at = host.Window.activeFocusItem
        for (const width of [700, 1280, 700]) {
            resize(host, width)
            compare(host.screen.place, "calendar")
            verify(own.visible && host.Window.activeFocusItem === at)
            compare(agenda.visible && meeting.visible, width > 740)
            compare(menu.engaged, data.menu === true)
        }
        if (data.menu) {
            keyClick(Qt.Key_Escape)
            tryVerify(() => !menu.visible && own.activeFocus)
        }
        verify(own.visible)
        // Nothing was opened in the mail behind it, or closed.
        host.commands.run("show-mail")
        compare(find(host, "readingArea").visible, data.mail)
        compare(find(host, "messageListPane").visible, !data.mail)
    }

    // The folder's menu lies over the folder list: that stays with it.
    function test_a_folder_menu_keeps_its_list() {
        const host = beside(false)
        find(host, "folderTree").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Menu)
        const menu = find(host, "folderMenu")
        tryVerify(() => menu.engaged)
        for (const width of [900, 700, 1280, 700]) {
            resize(host, width)
            verify(menu.engaged && find(host, "folderPane").visible, width)
        }
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menu.visible && find(host, "folderTree").activeFocus)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !find(host, "folderPane").visible)
        verify(find(host, "messageList").activeFocus)
    }

    // A result that is read, and one of the outbox.
    function test_a_result_and_a_waiting_mail_stay_data() {
        return [{ tag: "search", start: host => host.search.setText("budget"), list: "resultsPane", area: "readingArea", own: "readingArea" },
                { tag: "outbox", start: host => { host.outbox.fill(); host.outbox.selectRow(0); host.outbox.open() }, list: "outboxPane", area: "outboxArea", own: "outboxEdit" }]
    }

    function test_a_result_and_a_waiting_mail_stay(data) {
        const host = beside(true)
        data.start(host)
        tryVerify(() => find(host, data.list).visible)
        host.screen.focusList(Qt.TabFocusReason)
        resize(host, 700)
        verify(find(host, data.list).visible && !find(host, data.area).visible, "nothing of it was read")
        resize(host, 1280)
        host.screen.focusReading(Qt.TabFocusReason)
        verify(find(host, data.own).activeFocus)
        keyClick(Qt.Key_F10)
        const menu = find(host, "mainMenu")
        tryVerify(() => menu.engaged)
        resize(host, 700)
        verify(menu.engaged && find(host, data.area).visible && !find(host, data.list).visible)
        keyClick(Qt.Key_Escape)
        tryVerify(() => find(host, data.own).activeFocus)
        keyClick(Qt.Key_Escape)
        tryVerify(() => find(host, data.list).visible && find(host, data.list).activeFocus)
    }

    function test_the_macs_way_back() {
        const host = make({ width: 700 })
        opens(host, () => mouseClick(row(host, 1)))
        keyClick(Qt.Key_BracketLeft, Qt.ControlModifier)
        verify(find(host, "readingArea").visible, "only there")
        Session.system = "macos"
        keyClick(Qt.Key_BracketLeft, Qt.ControlModifier)
        inTheList(host)
    }

    function test_the_agenda_stands_alone_in_a_narrow_window_data() {
        return [{ tag: "arrow", back: host => mouseClick(find(host, "meetingBack")) },
                { tag: "Esc", back: () => keyClick(Qt.Key_Escape) },
                { tag: "Alt+Left", back: () => keyClick(Qt.Key_Left, Qt.AltModifier) }]
    }

    function test_the_agenda_stands_alone_in_a_narrow_window(data) {
        const host = make({ width: 500 })
        host.agenda.fill()
        host.calendarView.view = "agenda"
        host.commands.run("show-calendar")
        const agenda = find(host, "calendarAgenda")
        const meeting = find(host, "meetingArea")
        tryVerify(() => find(host, "agendaControl").activeFocus)
        verify(agenda.visible && !meeting.visible && !find(host, "listSplitter").visible)
        compare(agenda.width, 500)
        keyClick(Qt.Key_Down)
        verify(agenda.visible, "moving opens nothing")
        const chosen = host.agenda.currentRow
        keyClick(Qt.Key_Return)
        tryVerify(() => meeting.visible && !agenda.visible && meeting.activeFocus)
        compare(meeting.width, 500)
        compare(find(host, "meetingBack").Accessible.name, "Back to Agenda")
        compare(find(meeting, "placeName").text, "Agenda")
        waitForRendering(meeting)
        data.back(host)
        tryVerify(() => agenda.visible && !meeting.visible)
        verify(find(host, "agendaControl").activeFocus)
        compare(host.agenda.currentRow, chosen)
        // Wide again, both are there and nothing leads back.
        host.width = 1280
        verify(agenda.visible && meeting.visible && !find(host, "meetingBack").visible)
    }

    function test_a_click_opens_a_meeting_in_a_narrow_window() {
        const host = make({ width: 500 })
        host.agenda.fill()
        host.calendarView.view = "agenda"
        host.commands.run("show-calendar")
        const list = find(host, "agendaControl").contentItem
        list.forceLayout()
        let at = 0
        while (host.agenda.get(at).kind !== "event")
            ++at
        mouseClick(list.itemAtIndex(at))
        tryVerify(() => find(host, "meetingArea").visible)
        verify(!find(host, "calendarAgenda").visible)
        // Mail is as it was, and the agenda begins with its list again only when one goes back.
        host.commands.run("show-mail")
        verify(find(host, "messageListPane").visible && !find(host, "meetingArea").visible)
    }

    // --- Search and outbox -----------------------------------------------------------------------------

    function test_a_result_opens_and_leads_back_to_the_results() {
        const host = make()
        host.search.setText("budget")
        const results = find(host, "resultsControl")
        tryVerify(() => results.visible)
        results.forceActiveFocus(Qt.TabFocusReason)
        let message = 0
        while (host.search.get(message).kind === "person")
            ++message
        host.search.selectRow(message)
        keyClick(Qt.Key_Return)
        tryVerify(() => find(host, "readingArea").visible && !find(host, "resultsPane").visible)
        compare(find(host, "backToList").Accessible.name, "Back to the results")
        keyClick(Qt.Key_Escape)
        tryVerify(() => find(host, "resultsPane").visible)
        tryVerify(() => results.activeFocus)
        verify(host.search.active, "the search stays")
        compare(host.search.currentRow, message)
        // The same with a double click.
        const item = results.contentItem.itemAtIndex(message)
        const at = item.mapToItem(host, 90, 20)
        mouseClick(host, at.x, at.y)
        tryVerify(() => find(host, "readingArea").visible)
        mouseClick(host, at.x, at.y)
        compare(host.commands.calls, ["open-window"])
        tryVerify(() => find(host, "resultsPane").visible)
    }

    // Down in the search field, while one of the results covers the others.
    function test_down_goes_to_results_that_are_covered() {
        const host = make()
        host.search.setText("budget")
        const results = find(host, "resultsControl")
        tryVerify(() => results.visible)
        results.forceActiveFocus(Qt.TabFocusReason)
        let message = 0
        while (host.search.get(message).kind === "person")
            ++message
        host.search.selectRow(message)
        keyClick(Qt.Key_Return)
        tryVerify(() => find(host, "readingArea").activeFocus)
        keyClick(Qt.Key_E, Qt.ControlModifier)
        tryVerify(() => find(host, "searchBoxField").activeFocus)
        keyClick(Qt.Key_Down)
        tryVerify(() => find(host, "resultsPane").visible && results.activeFocus)
        verify(!host.mainView.messageOpened)
    }

    function test_the_outbox() {
        const host = make()
        host.outbox.fill()
        host.outbox.open()
        const list = find(host, "outboxRows")
        tryVerify(() => list.visible)
        verify(!find(host, "outboxArea").visible)
        list.forceActiveFocus(Qt.TabFocusReason)
        host.outbox.selectRow(0)
        keyClick(Qt.Key_Down)
        verify(!find(host, "outboxArea").visible)
        keyClick(Qt.Key_Return)
        tryVerify(() => find(host, "outboxArea").visible && !find(host, "outboxPane").visible)
        tryVerify(() => find(host, "outboxEdit").activeFocus)
        compare(find(host, "outboxBack").Accessible.name, "Back to Outbox")
        verify(!host.outbox.calls.includes("act edit"))
        keyClick(Qt.Key_Escape)
        tryVerify(() => list.visible && list.activeFocus)
        // Double click: it is written on again.
        const at = findChild(host, "outboxRow1").mapToItem(host, 90, 60)
        mouseClick(host, at.x, at.y)
        tryVerify(() => find(host, "outboxArea").visible)
        mouseClick(host, at.x, at.y)
        verify(host.outbox.calls.includes("act edit"))
        tryVerify(() => find(host, "outboxPane").visible)
    }

    // --- F6 -----------------------------------------------------------------------------------------------

    function test_f6_without_the_pane() {
        const host = make()
        keyClick(Qt.Key_F6)
        verify(find(host, "folderToggle").activeFocus)
        keyClick(Qt.Key_F6)
        verify(find(host, "folderTree").activeFocus)
        keyClick(Qt.Key_F6)
        verify(find(host, "messageList").activeFocus)
        keyClick(Qt.Key_Down)
        opens(host, () => keyClick(Qt.Key_Return))
        tryVerify(() => find(host, "readingArea").activeFocus)
        keyClick(Qt.Key_F6)
        verify(find(host, "folderToggle").activeFocus)
        keyClick(Qt.Key_F6, Qt.ShiftModifier)
        verify(find(host, "readingArea").activeFocus)
        keyClick(Qt.Key_F6, Qt.ShiftModifier)
        verify(find(host, "folderTree").activeFocus)
    }

    // --- The toolbar's way back --------------------------------------------------------------------------

    function test_the_toolbar_has_room_for_the_way_back_data() {
        return [{ tag: "500", width: 500, scale: 1, title: "Inbox" },
                { tag: "500 long", width: 500, scale: 1, title: "A folder with a very long name" },
                { tag: "740", width: 740, scale: 1, title: "A folder with a very long name" },
                { tag: "1280", width: 1280, scale: 1, title: "A folder with a very long name" },
                { tag: "1280 ×1.5", width: 1280, scale: 1.5, title: "Inbox" }]
    }

    function test_the_toolbar_has_room_for_the_way_back(data) {
        Session.textScale = data.scale
        const host = make({ width: data.width })
        host.messages.title = data.title
        opens(host, () => mouseClick(row(host, 1)))
        waitForRendering(host)
        const bar = find(host, "readingToolbar")
        compare(bar.lines, 1, "in one line")
        const name = find(bar, "placeName")
        verify(name.width >= Theme.space32)
        // Where only a letter of it would fit there is none; the arrow has it in its own name.
        find(bar, "placeName").parent.room = Theme.space40
        verify(!name.visible)
        compare(find(bar, "backToList").Accessible.name, "Back to " + data.title)
        const more = find(bar, "moreActions")
        const last = find(bar, "markRead")
        tryVerify(() => last.mapToItem(bar, last.width, 0).x <= more.mapToItem(bar, 0, 0).x)
    }
}
