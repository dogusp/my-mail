pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The calendar where the message list and the reading pane are (DESIGN §3.27, §3.30, §3.44): the view bar and one of the five
// views under it, or a page where there is nothing to show yet.
//
// The keys of §4.4 act here while nothing in it takes them first; each one is the core's to carry out.
FocusScope {
    id: screen

    // The core's `CalendarView`, `CalendarDay`, `Agenda` and `CalendarDate`.
    required property var calendar
    required property var calendarDay
    required property var agenda
    required property var date
    // The other parts are there with what they stand for: without one, its lines, keys and panels aren't either.
    // `EventDetails` of the chosen event, or `AgendaDetails` for the agenda alone; `CalendarZones` and `CalendarTarget`.
    property var details: null
    property var agendaDetails: null
    property var zones: null
    property var target: null
    // `CalendarQuestion` and `QuickEvent` of this window: events can be made and changed.
    property var question: null
    property var quick: null
    // `CalendarSearch`, and the days of its filter.
    property var search: null
    property var searchDates: null
    // The week can be set, in the menu and in Settings.
    property bool hasSettings: true
    readonly property bool editable: quick !== null
    // The chosen event stands beside its list, or in its place: a pane of its own for F6.
    readonly property bool hasEventPane: agendaEvent.visible
    readonly property alias eventPane: agendaEvent
    // Lies over the whole window.
    property alias drag: hours.drag
    // One pane at a time.
    property bool narrow: false
    // The agenda has the chosen event beside it, where there is room (§3.15).
    readonly property bool agendaBeside: !narrow && width >= Theme.listPaneWidth + Theme.readingPaneMin
    // Something over the event was opened with the pointer, by whoever has the menus of the window; or by the calendar itself.
    property bool eventPointed: false
    readonly property bool eventAsked: isWithin(menu.engaged ? menu.parent : (ask.item as CalendarAsk)?.engaged ? agendaEvent : null)
    function isWithin(item: Item): bool {
        for (let at = item; at; at = at.parent) {
            if (at === agendaEvent)
                return isList
        }
        return false
    }
    // Narrow, the event stands in the list's place until one goes back (§3.44).
    readonly property bool canGoBack: isList && steps.canGoBack
    function goBack(reason: int): bool {
        return isList && steps.back(reason)
    }
    PaneSteps {
        id: steps

        narrow: !screen.agendaBeside
        area: agendaArea
        secondPart: agendaEvent
        onSecond: screen.eventPointed || screen.eventAsked
        onSecondEntered: (reason) => agendaEvent.focusPage(reason)
        onFirstEntered: (reason) => screen.list.focusList(reason)
    }

    signal settingsRequested()
    signal newEventRequested()
    // The same form, beginning with who is invited.
    signal newMeetingRequested()
    // The keyboard wants to go to the search box.
    signal searchBoxRequested()

    readonly property bool isAgenda: calendar.view === "agenda"
    readonly property bool isMonth: calendar.view === "month"
    // What was found stands in the agenda's place, over any view, until the search is closed.
    readonly property bool isSearch: search !== null && search.active
    readonly property bool isList: isAgenda || isSearch
    readonly property var list: isSearch ? results.item : agendaList
    readonly property bool isPage: !isList && (calendar.state === "offline" || calendar.state === "none")
    readonly property Item body: isList ? (list.visible ? list : agendaEvent) : isPage ? (page.button.visible ? page.button : restingPlace)
                                : isMonth ? month : hours

    function focusBody(reason: int) {
        if (body === agendaEvent)
            agendaEvent.focusPage(reason)
        else if (isList)
            list.focusList(reason)
        else
            body.forceActiveFocus(reason)
    }

    // What had the keyboard is hidden, and it stands on nothing: it goes on to what is there now.
    onBodyChanged: Qt.callLater(screen.passKeysOn)
    function passKeysOn() {
        if (Window.activeFocusItem === screen)
            focusBody(Qt.OtherFocusReason)
    }

    // The bar with the button that was pressed goes, and the button with it.
    readonly property var barsShown: calendar.bars
    onBarsShownChanged: Qt.callLater(screen.passKeysOn)

    // Another search or view: its list comes first.
    onIsSearchChanged: steps.reset()
    onIsAgendaChanged: steps.reset()

    onVisibleChanged: calendar.setShown(visible)
    Component.onCompleted: {
        if (visible)
            calendar.setShown(true)
        tellRoom()
    }
    Component.onDestruction: if (visible) calendar.setShown(false)

    // What has room is said when one of the numbers changes, not for each pixel.
    readonly property int monthRoom: narrow ? month.roomMarks : month.roomLines
    readonly property string room: [hours.roomDays, hours.roomColumns, monthRoom, narrow].join()
    onRoomChanged: tellRoom()
    function tellRoom() {
        if (width > 0 && height > 0)
            calendar.setRoom(hours.roomDays, hours.roomColumns, monthRoom, narrow)
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.pane
    }

    CalendarBar {
        id: bar

        objectName: "calendarBar"
        width: parent.width
        height: implicitHeight
        calendar: screen.calendar
        narrow: screen.narrow
        goes: !screen.isAgenda || screen.details !== null
        hasZones: screen.zones !== null
        hasSettings: screen.hasSettings
        onDateRequested: (button, byKeyboard) => datePanel.show(button, byKeyboard)
        onZoneRequested: (button, byKeyboard) => (zonePanel.item as RepliesZonePicker)?.show(button, byKeyboard)
        onSettingsRequested: screen.settingsRequested()
    }

    CalendarBars {
        id: bars

        objectName: "calendarNotices"
        anchors.top: bar.bottom
        width: parent.width
        calendar: screen.calendar
        onMenuRequested: (button, byKeyboard) => {
            menu.name = "Series"
            menu.show(screen.calendar.menu, button, null, byKeyboard, true)
        }
    }

    // Both keep their size while hidden, so that what has room is known before they are shown.
    CalendarHours {
        id: hours

        objectName: "calendarHours"
        anchors.top: bars.bottom
        anchors.bottom: parent.bottom
        width: parent.width
        visible: !screen.isList && !screen.isPage && !screen.isMonth
        focus: visible
        live: !screen.isAgenda && !screen.isMonth
        editable: screen.editable
        calendar: screen.calendar
        onMenuRequested: (row, item, at, byKeyboard) => screen.openMenu(row, item, at, byKeyboard)
    }
    CalendarMonth {
        id: month

        objectName: "calendarMonth"
        anchors.top: bars.bottom
        anchors.bottom: parent.bottom
        width: parent.width
        visible: screen.isMonth && !screen.isPage && !screen.isList
        focus: visible
        live: screen.isMonth
        editable: screen.editable
        calendar: screen.calendar
        drag: screen.drag
        onMenuRequested: (row, item, at, byKeyboard) => screen.openMenu(row, item, at, byKeyboard)
    }
    // The list and the event that is chosen in it, side by side or one after the other.
    Item {
        id: agendaArea

        anchors.top: bars.bottom
        anchors.bottom: parent.bottom
        width: parent.width

        AgendaList {
            id: agendaList

            objectName: "calendarAgenda"
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            width: screen.agendaBeside ? Theme.listPaneWidth : parent.width
            visible: screen.isAgenda && !screen.isSearch && steps.firstShown
            barred: true
            agenda: screen.agenda
            onDetailsRequested: steps.open(null, Qt.TabFocusReason)
            onRowClicked: {
                if (steps.narrow)
                    steps.open(null, Qt.OtherFocusReason)
            }
        }
        Loader {
            id: results

            anchors.fill: agendaList
            visible: screen.isSearch && steps.firstShown
            active: screen.search !== null
            sourceComponent: CalendarResults {
                objectName: "calendarSearch"
                visible: results.visible
                focus: true
                search: screen.search
                dates: screen.searchDates
                onBoxRequested: screen.searchBoxRequested()
                onBackRequested: Qt.callLater(screen.focusBody, Qt.TabFocusReason)
                onDetailsRequested: agendaList.detailsRequested()
                onRowClicked: agendaList.rowClicked()
            }
        }
        Rectangle {
            objectName: "agendaLine"
            visible: screen.list.visible && agendaEvent.visible
            x: agendaList.width
            anchors.top: parent.top
            anchors.bottom: parent.bottom
            width: Theme.borderWidth
            color: Theme.border
        }
        Loader {
            id: agendaEvent

            readonly property Item lastButton: (item as EventPage)?.lastButton ?? null

            function focusPage(reason: int) {
                (item as EventPage)?.focusPage(reason);
                (item as AgendaMeeting)?.focusPane(reason)
            }
            function goBack() {
                if (!screen.goBack(Qt.TabFocusReason))
                    screen.list.focusList(Qt.TabFocusReason)
            }

            anchors.top: parent.top
            anchors.bottom: parent.bottom
            anchors.right: parent.right
            width: screen.agendaBeside ? parent.width - agendaList.width - Theme.borderWidth : parent.width
            visible: screen.isList && steps.secondShown
            sourceComponent: screen.details !== null ? eventPage : screen.agendaDetails !== null ? meetingPage : null
        }
    }
    Component {
        id: eventPage

        EventPage {
            objectName: "agendaEvent"
            focus: true
            backTo: !screen.canGoBack ? "" : screen.isSearch ? "the results" : "Agenda"
            details: screen.details
            onMenuRequested: (id, button, byKeyboard) => screen.openPart(id, button, byKeyboard)
            onBackRequested: agendaEvent.goBack()
        }
    }
    Component {
        id: meetingPage

        AgendaMeeting {
            objectName: "meetingArea"
            focus: true
            details: screen.agendaDetails
            backText: screen.canGoBack ? "Back to Agenda" : ""
            onBackRequested: agendaEvent.goBack()
        }
    }

    EmptyPicture {
        id: page

        objectName: "calendarPage"
        anchors.top: bars.bottom
        anchors.bottom: parent.bottom
        width: parent.width
        visible: screen.isPage
        glyph: screen.calendar.state === "offline" ? "empty-offline" : "empty-agenda"
        title: screen.calendar.pageTitle
        note: screen.calendar.pageNote
        action: screen.calendar.pageAction
        onActed: screen.calendar.pageActed()
    }
    RestingPlace {
        id: restingPlace

        objectName: "calendarWords"
        anchors.fill: page
        visible: page.visible && !page.button.visible
        focusPolicy: Qt.TabFocus
        words: [page.title, page.note].filter(part => part.length > 0).join(". ")
    }

    CalendarDayList {
        id: dayList

        objectName: "calendarDayList"
        day: screen.calendarDay
    }

    Connections {
        target: screen.calendar

        function onDayListRequested(row: int) {
            const byKeyboard = screen.view.visualFocus
            dayList.returnFocusTo = screen.view
            dayList.openWithin(screen.view, screen.placeOf(row) ?? screen.view, byKeyboard)
        }
        function onAnnouncement(text: string) {
            if (screen.visible)
                screen.Accessible.announce(text)
        }
    }
    // --- What opens over the grid ---

    Loader {
        id: look

        active: screen.details !== null
        sourceComponent: CalendarLook {
            details: screen.details
            onMenuRequested: (id, button, byKeyboard) => screen.openPart(id, button, byKeyboard)
        }
    }
    CalendarMenu {
        id: menu

        objectName: "calendarEventMenu"
        name: "Event"
        onChosen: (id) => screen.calendar.runMenu(id)
    }
    CalendarDatePanel {
        id: datePanel

        date: screen.date
    }
    Loader {
        id: zonePanel

        active: screen.zones !== null
        sourceComponent: RepliesZonePicker {
            objectName: "calendarZonePanel"
            name: "Second time zone"
            zones: screen.zones
        }
    }
    Loader {
        id: ask

        active: screen.question !== null
        sourceComponent: CalendarAsk {
            question: screen.question
            // At the event it is about, or at the button that asked.
            anchorItem: screen.isList ? agendaEvent.lastButton : screen.view.itemOf(screen.question.row)
        }
    }
    Loader {
        id: quickPanel

        active: screen.quick !== null
        sourceComponent: CalendarQuick {
            quick: screen.quick
        }
    }
    Loader {
        id: targetPanel

        active: screen.target !== null
        sourceComponent: CalendarPicker {
            objectName: "calendarPicker"
            picker: screen.target
        }
    }

    readonly property var view: isMonth ? month : hours

    // The menu of a row, or of the free time that is chosen for -1.
    function openMenu(row: int, item: Item, at: var, byKeyboard: bool) {
        calendar.openMenu(row)
        menu.name = row >= 0 ? "Event" : "New event"
        menu.show(calendar.menu, item, at, byKeyboard, false)
    }
    // More and Categories of the quick look and of the event beside the agenda.
    function openPart(id: string, button: Item, byKeyboard: bool) {
        details.openMenu(id)
        menu.name = id === "more" ? "More" : "Categories"
        menu.show(details.menu, button, null, byKeyboard, true)
    }

    Connections {
        target: screen.editable ? screen.calendar : null

        function onLookRequested(row: int) {
            const place = screen.view.itemOf(row)
            if (place)
                (look.item as CalendarLook)?.showBeside(place, screen.view, screen.view.visualFocus)
        }
        // A new event stands in the grid, and the panel beside it.
        function onQuickRequested(row: int) {
            (quickPanel.item as CalendarQuick)?.showBeside(screen.view.itemOf(row) ?? screen.view, screen.view)
        }
        function onTargetRequested() {
            (targetPanel.item as CalendarPicker)?.show(screen.view.itemOf(screen.calendar.currentRow) ?? bar, screen.view.visualFocus)
        }
        // What it stood beside has gone.
        function onViewChanged() {
            (look.item as CalendarLook)?.close()
        }
    }
    Connections {
        target: screen.calendarDay

        function onFinished() {
            dayList.close()
        }
    }

    // The piece a list opens at; -1 is the day the keys are on.
    function placeOf(row: int): Item {
        return row < 0 ? null : screen.isMonth ? month.placeOf(row) : hours.placeOf(row)
    }

    // --- The keys (§4.4) ---

    readonly property var moves: ({
        [Qt.Key_Up]: "up", [Qt.Key_Down]: "down", [Qt.Key_Left]: "left", [Qt.Key_Right]: "right",
        [Qt.Key_Home]: "home", [Qt.Key_End]: "end", [Qt.Key_PageUp]: "page-up", [Qt.Key_PageDown]: "page-down"
    })

    // Up, Down and the like in the grid itself.
    function goWithKey(event: var): bool {
        const calendar = screen.calendar
        const plain = event.modifiers & ~Qt.KeypadModifier
        const grid = hours.activeFocus || month.activeFocus
        if (!grid)
            return false
        const arrow = { [Qt.Key_Up]: "earlier", [Qt.Key_Down]: "later", [Qt.Key_Left]: "day-before",
                        [Qt.Key_Right]: "day-after" }[event.key]
        const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
        if (editable && plain === (Qt.ControlModifier | Qt.ShiftModifier) && arrow !== undefined) {
            calendar.nudge(arrow)
            return true
        }
        // While something is held, only what belongs to it acts; the rest waits (§4.4).
        if (calendar.dragging) {
            if (plain === Qt.NoModifier && enter)
                calendar.drop()
            else if (event.key === Qt.Key_Escape)
                calendar.putBack()
            else if (plain === Qt.ShiftModifier && (arrow === "earlier" || arrow === "later"))
                calendar.stretch(arrow === "earlier" ? -1 : 1)
            return true
        }
        if (plain === Qt.NoModifier && moves[event.key] !== undefined)
            calendar.move(moves[event.key], hours.screenMinutes)
        else if (plain === Qt.ShiftModifier && event.key === Qt.Key_Up)
            calendar.stretch(-1)
        else if (plain === Qt.ShiftModifier && event.key === Qt.Key_Down)
            calendar.stretch(1)
        else if (plain === Qt.NoModifier && enter)
            calendar.openChosen()
        else if ((plain & ~Qt.ShiftModifier) === Qt.ControlModifier && event.text !== "" && isPeriod(event))
            calendar.move(plain & Qt.ShiftModifier ? "previous-event" : "next-event", hours.screenMinutes)
        else if (!editable)
            return false
        else if (plain === Qt.NoModifier && event.key === Qt.Key_F2 && calendar.currentRow >= 0)
            calendar.rename()
        else if (plain === Qt.NoModifier && event.key === Qt.Key_Delete && calendar.currentRow >= 0)
            calendar.deleteChosen()
        else if (plain === Qt.NoModifier && event.key === Qt.Key_Menu || plain === Qt.ShiftModifier && event.key === Qt.Key_F10)
            openMenu(calendar.currentRow, view.itemOf(calendar.currentRow) ?? view, null, true)
        else if (plain === (Qt.ControlModifier | Qt.ShiftModifier) && event.key === Qt.Key_V && calendar.currentRow >= 0)
            calendar.moveToCalendar()
        else if (plain === Qt.ControlModifier && event.key === Qt.Key_O && calendar.currentRow >= 0)
            calendar.openWindow(calendar.currentRow)
        else
            // A letter or a digit of any script begins an event: the core knows them, and leaves the others to their keys.
            return (plain & ~Qt.ShiftModifier) === Qt.NoModifier && event.text !== "" && calendar.typeTitle(event.text)
        return true
    }

    // Whatever is held goes back when the keyboard goes elsewhere: nothing there could put it down.
    Window.onActiveFocusItemChanged: {
        if (calendar.dragging && Window.activeFocusItem !== null && !hours.activeFocus && !month.activeFocus)
            calendar.putBack()
    }

    // With Shift another sign stands on that key on many keyboards.
    function isPeriod(event: var): bool {
        return event.key === Qt.Key_Period || event.key === Qt.Key_Greater || event.key === Qt.Key_Colon
    }

    // Wherever the keyboard is in the calendar.
    function goAnywhere(event: var): bool {
        const calendar = screen.calendar
        const held = event.modifiers & ~Qt.KeypadModifier
        const step = { [Qt.Key_Left]: -1, [Qt.Key_Right]: 1 }[event.key]
        if (held === Qt.ControlModifier && step !== undefined)
            calendar.go(step)
        else if (held === Qt.AltModifier && (event.key === Qt.Key_Up || event.key === Qt.Key_Down))
            calendar.goBy("week", event.key === Qt.Key_Up ? -1 : 1)
        else if (held === Qt.AltModifier && (event.key === Qt.Key_PageUp || event.key === Qt.Key_PageDown))
            calendar.goBy("month", event.key === Qt.Key_PageUp ? -1 : 1)
        else if (held === Qt.ControlModifier && event.key === Qt.Key_T
                 || held === (Qt.AltModifier | Qt.ShiftModifier) && event.key === Qt.Key_Home)
            calendar.goToday()
        else if (held === (Qt.ControlModifier | Qt.AltModifier) && event.key >= Qt.Key_1 && event.key <= Qt.Key_5)
            calendar.showView(bar.views[event.key - Qt.Key_1])
        else if (held === Qt.ControlModifier && event.key === Qt.Key_G)
            datePanel.show(bar, true)
        else if (editable && held === Qt.ControlModifier && event.key === Qt.Key_N)
            screen.newEventRequested()
        else if (editable && held === (Qt.ControlModifier | Qt.ShiftModifier) && event.key === Qt.Key_Q)
            screen.newMeetingRequested()
        // Plus is on a key of its own, or needs Shift.
        else if ((held & ~Qt.ShiftModifier) === Qt.ControlModifier && (event.key === Qt.Key_Plus || event.key === Qt.Key_Equal))
            calendar.tallerHours(1)
        else if (held === Qt.ControlModifier && event.key === Qt.Key_Minus)
            calendar.tallerHours(-1)
        else
            return false
        return true
    }

    Keys.onPressed: (event) => {
        if (goWithKey(event)) {
            // From now on the ring shows where the keys are.
            view.focusReason = Qt.TabFocusReason
            event.accepted = true
        } else if (goAnywhere(event)) {
            event.accepted = true
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Calendar"
}
