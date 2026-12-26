import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The calendar's five views, their bar and the list of a day (DESIGN §3.27, §3.30, §3.44, §4.4).
TestCase {
    id: testCase

    name: "Calendar"
    width: 1100
    height: 760
    visible: true
    when: windowShown

    Component {
        id: swatchesComponent

        CalendarSwatches {
            swatches: [{ colour: "blue", name: "Blue" }, { colour: "teal", name: "Teal" }]
            current: "blue"
        }
    }

    Component {
        id: hostComponent

        Item {
            id: host

            property alias calendar: calendar
            property alias day: day
            property alias agenda: agenda
            property alias screen: screen
            property alias details: details
            property alias date: date
            property alias zones: zones
            property alias target: target
            property alias meetingProposal: meetingProposal
            property alias question: question
            property alias quick: quick
            property alias search: search
            property alias searchDates: searchDates
            property alias calendars: calendars
            property alias month: month
            property alias commands: commands
            property alias pane: pane
            property var asked: []
            // The left pane stands beside the view.
            property bool whole: false

            Core.CalendarView { id: calendar }
            Core.CalendarDay { id: day }
            Core.Agenda { id: agenda }
            Core.EventDetails { id: details }
            Core.CalendarDate { id: date }
            Core.CalendarZones { id: zones }
            Core.CalendarTarget { id: target }
            Core.MeetingProposal { id: meetingProposal }
            Core.CalendarQuestion { id: question }
            Core.QuickEvent { id: quick }
            Core.CalendarSearch { id: search }
            Core.SearchDates { id: searchDates }
            Core.SmallMonth { id: month }
            Core.Calendars { id: calendars }
            Core.Commands { id: commands }
            Core.NextMeeting { id: nextMeeting }
            CalendarPane {
                id: pane

                visible: host.whole
                width: Theme.folderPaneWidth
                height: parent.height
                month: month
                calendars: calendars
                commands: commands
                nextMeeting: nextMeeting
                onNewEventRequested: host.asked = host.asked.concat(["new"])
                onSignInRequested: host.asked = host.asked.concat(["sign in"])
                onDayChosen: (byKeyboard) => host.asked = host.asked.concat([byKeyboard ? "day" : "day clicked"])
            }
            CalendarScreen {
                id: screen

                x: host.whole ? pane.width : 0
                width: parent.width - x
                height: parent.height
                details: details
                date: date
                zones: zones
                target: target
                meetingProposal: meetingProposal
                question: question
                quick: quick
                search: search
                searchDates: searchDates
                drag: drag
                calendar: calendar
                calendarDay: day
                agenda: agenda
                onNewEventRequested: host.asked = host.asked.concat(["new"])
                onNewMeetingRequested: host.asked = host.asked.concat(["new meeting"])
                onSearchBoxRequested: host.asked = host.asked.concat(["box"])
                onSettingsRequested: host.asked = host.asked.concat(["settings"])
            }
            CalendarDrag {
                id: drag

                anchors.fill: parent
                calendar: calendar
                pane: pane
            }
        }
    }

    function init() {
        Session.reset()
        failOnWarning(/TypeError|ReferenceError|Binding loop/)
    }
    function cleanup() {
        Session.system = "linux"
    }

    function cleanupTestCase() {
        Session.reset()
    }

    function make(fill: string, size: var): var {
        const host = createTemporaryObject(hostComponent, testCase, size ?? { width: 990, height: 740 })
        if (fill === "narrowMonth")
            host.calendar.fillMonth(true)
        else if (fill === "fillMonth")
            host.calendar.fillMonth(false)
        else
            host.calendar[fill]()
        waitForRendering(host)
        host.calendar.calls = []
        return host
    }
    function part(owner: var, name: string): var {
        // What a Repeater made in a popup is found through its content.
        const found = findChild(owner, name) ?? (owner.contentItem ? findChild(owner.contentItem, name) : null)
        verify(found, name)
        return found
    }
    function rowOf(host: var, title: string, day: int): int {
        for (let row = 0; row < host.calendar.count; ++row) {
            const at = host.calendar.get(row)
            if (at.title === title && at.day === day)
                return row
        }
        fail(title)
        return -1
    }
    function eventOf(host: var, title: string, day: int): var {
        return part(host, "calendarEvent" + rowOf(host, title, day))
    }
    function boxOf(host: var, item: Item): rect {
        return item.mapToItem(host, 0, 0, item.width, item.height)
    }
    function grid(host: var): var {
        const view = part(host, host.calendar.view === "month" ? "calendarMonth" : "calendarHours")
        view.forceActiveFocus(Qt.TabFocusReason)
        tryCompare(view, "activeFocus", true)
        return view
    }

    // --- Where things stand ---

    function test_an_hour_is_as_high_as_the_core_says() {
        const host = make("fillWorkWeek")
        const checklist = eventOf(host, "Release checklist", 0)
        const workshop = eventOf(host, "Workshop preparation", 2)
        compare(checklist.height, 48 - Theme.space2)
        compare(workshop.height, 72 - Theme.space2)
        compare(boxOf(host, workshop).y - boxOf(host, checklist).y, 3 * 48)
        host.calendar.hourHeight = 72
        compare(checklist.height, 72 - Theme.space2)
    }

    function test_overlaps_stand_beside_each_other() {
        const host = make("fillWorkWeek")
        const first = boxOf(host, eventOf(host, "Design review", 1))
        const second = boxOf(host, eventOf(host, "Supplier call", 1))
        const alone = boxOf(host, eventOf(host, "Hiring: next steps", 1))
        compare(second.x - (first.x + first.width), Theme.space2)
        compare(first.x, alone.x)
        fuzzyCompare(second.x + second.width, alone.x + alone.width, 0.01)
        verify(first.width >= Theme.eventMinWidth && second.width >= Theme.eventMinWidth)
    }

    function test_more_stands_beside_the_events_it_counts() {
        const host = make("fillCrowd")
        const more = part(host, "calendarMore" + (rowOf(host, "Demo day", 0) + 1))
        const first = eventOf(host, "Design review of the new pages", 0)
        const second = eventOf(host, "Demo day", 0)
        const box = boxOf(host, more)
        verify(boxOf(host, second).x + second.width <= box.x)
        verify(first.width >= Theme.eventMinWidth, first.width)
        verify(second.width >= Theme.eventMinWidth, second.width)
        compare(part(more, "moreWords").text, "+2")
        compare(box.x + box.width, boxOf(host, part(host, "calendarDay1")).x)
        host.calendar.calls = []
        mouseClick(more)
        compare(host.calendar.calls, ["open " + (rowOf(host, "Demo day", 0) + 1)])
    }

    function test_the_room_at_the_right_of_a_day_stays_free() {
        const host = make("fillWorkWeek")
        const alone = boxOf(host, eventOf(host, "Hiring: next steps", 1))
        const next = boxOf(host, part(host, "calendarDay2"))
        verify(next.x - (alone.x + alone.width) >= Theme.eventGap - Theme.borderWidth)
        mouseClick(host, next.x - 3, alone.y + 5)
        compare(host.calendar.calls[0], "pressTime 1 697")
        compare(host.calendar.calls[host.calendar.calls.length - 1], "releaseTime")
    }

    function test_a_short_event_takes_half_an_hour_and_shows_its_true_length() {
        const host = make("fillCrowd")
        const short = eventOf(host, "Quick check with Mara", 3)
        compare(short.height, 24 - Theme.space2)
        compare(part(short, "eventBar").height, 8)
        verify(!part(short, "eventTitle").truncated)
        compare(part(short, "eventTitle").lineCount, 1)
        const long = eventOf(host, "Workshop preparation: agenda and rooms", 3)
        compare(part(long, "eventBar").height, long.height)
        compare(part(long, "eventTitle").lineCount, 2)
        const time = part(long, "eventTime")
        verify(time.visible && time.y >= part(long, "eventTitle").y + part(long, "eventTitle").height)
        compare(time.text, "13:15–14:45 · Room 1")
    }

    function test_words_never_leave_their_event() {
        for (const scale of [1, 1.5]) {
            Session.textScale = scale
            for (const fill of ["fillWorkWeek", "fillCrowd", "fillDay", "fillMonth"]) {
                const host = make(fill)
                for (let row = 0; row < host.calendar.count; ++row) {
                    const event = findChild(host, "calendarEvent" + row)
                    if (!event)
                        continue
                    for (const name of ["eventTitle", "eventTime", "eventLineTime"]) {
                        const words = part(event, name)
                        if (!words.visible)
                            continue
                        verify(words.x + words.contentWidth <= event.width + 0.5, [fill, scale, words.text, words.x, words.contentWidth, event.width].join())
                        verify(words.y + words.height <= event.height + 1.5, [fill, scale, words.text, words.y, words.height, event.height, words.lineCount].join())
                    }
                }
                host.destroy()
            }
        }
    }

    function test_all_day_events_go_across_their_days() {
        const host = make("fillWorkWeek")
        const week = boxOf(host, eventOf(host, "Release week 2.4", 0))
        const away = boxOf(host, eventOf(host, "Sam Lee is away", 2))
        fuzzyCompare(week.x + week.width, part(host, "calendarHead").width - Theme.eventGap + Theme.borderWidth, 1)
        compare(away.y - week.y, Theme.allDayRow)
        compare(week.height, Theme.allDayRow - Theme.space2)
        fuzzyCompare(away.x, boxOf(host, part(host, "calendarDay2")).x + Theme.borderWidth, 0.01)
    }

    function test_now_takes_the_place_of_an_hour_it_covers() {
        const host = make("fillWorkWeek")
        compare(part(host, "calendarNowText").text, "09:48")
        verify(!part(host, "hourName10").visible)
        verify(part(host, "hourName9").visible)
        compare(part(host, "calendarNow").width, part(host, "calendarDay1").width)
        host.calendar.nowMinute = 570
        verify(part(host, "hourName10").visible)
        host.calendar.nowDay = -1
        verify(!part(host, "calendarNow").visible)
        verify(!part(host, "calendarNowText").visible)
    }

    function test_the_day_opens_with_now_a_third_down() {
        const host = make("fillWorkWeek")
        const body = part(host, "calendarBody")
        tryVerify(() => Math.abs(588 * 48 / 60 - body.contentY - body.height * Theme.nowLinePlace) < 1)
        host.calendar.revealRequested(480, false)
        tryCompare(body, "contentY", 480 * 48 / 60)
    }

    function test_taller_hours_keep_the_place() {
        const host = make("fillWorkWeek")
        const body = part(host, "calendarBody")
        host.calendar.revealRequested(480, false)
        tryCompare(body, "contentY", 384)
        host.calendar.hourHeight = 96
        tryCompare(body, "contentY", 768)
    }

    function test_a_second_time_zone_has_its_own_hours() {
        const host = make("fillDay")
        const there = part(host, "secondHourName8")
        const here = part(host, "hourName8")
        compare(there.text, "02:00")
        compare(here.text, "08:00")
        compare(there.y, here.y)
        verify(there.x + there.width < here.x + here.width)
        compare(part(host, "zoneThere").text, "New York")
        compare(part(host, "zoneHere").text, "Berlin")
    }

    function test_the_missing_hour_says_so() {
        const host = make("fillClocksForward")
        const hour = part(host, "clockChange4")
        verify(hour.visible)
        compare(hour.height, 48)
        compare(hour.y, 96)
        verify(!part(host, "clockChange3").visible)
        verify(part(host, "calendarDay4").Accessible.name.endsWith("Clocks go forward at 02:00."))
    }

    // --- How the time is meant ---

    function test_the_form_says_how_the_time_is_meant_data(): var {
        return [
            { tag: "busy", title: "Design review", day: 1, filled: true, bar: true, drawn: "" },
            { tag: "maybe", title: "Maybe there", day: 1, filled: true, bar: true, drawn: "eventStripes" },
            { tag: "not answered", title: "Q1 planning", day: 1, filled: false, bar: false, drawn: "eventDashes" },
            { tag: "free", title: "Lena on call", day: 1, filled: false, bar: true, outline: true, drawn: "" },
            { tag: "elsewhere", title: "From home", day: 1, filled: false, bar: true, outline: true, drawn: "" },
            { tag: "away", title: "Doctor", day: 1, filled: true, bar: true, drawn: "", sign: "away" },
            { tag: "private", title: "Focus time", day: 2, filled: true, bar: true, drawn: "", sign: "lock" },
            { tag: "repeats", title: "Team lunch", day: 2, filled: true, bar: true, drawn: "", sign: "retry" },
            { tag: "cancelled", title: "Supplier call", day: 2, filled: false, bar: true, outline: true, drawn: "" },
            { tag: "not saved", title: "Site visit", day: 2, filled: true, bar: true, drawn: "", sign: "error" },
            { tag: "waits", title: "Reading group", day: 2, filled: true, bar: true, drawn: "", sign: "offline" },
            { tag: "draft", title: "An idea", day: 2, filled: false, bar: false, drawn: "eventDashes", sign: "pencil" }
        ]
    }
    function test_the_form_says_how_the_time_is_meant(data: var) {
        const host = make("fillCrowd")
        const event = eventOf(host, data.title, data.day)
        const ground = part(event, "eventGround")
        compare(Qt.colorEqual(ground.color, Theme.pane), !data.filled)
        compare(ground.border.width, data.outline ? Theme.borderWidth : 0)
        compare(part(event, "eventBar").visible, data.bar)
        for (const name of ["eventStripes", "eventDashes"])
            compare(findChild(event, name) !== null, data.drawn === name, name)
        for (const sign of ["away", "lock", "retry", "error", "offline", "pencil"])
            compare(findChild(event, "sign-" + sign) !== null, data.sign === sign, sign)
        compare(part(event, "eventTitle").font.strikeout, data.tag === "cancelled")
        if (data.sign === "error")
            compare(part(event, "sign-error").color, Theme.negative)
    }

    function test_an_event_that_is_over_is_paler() {
        const host = make("fillCrowd")
        const over = eventOf(host, "Design review", 2)
        const ahead = eventOf(host, "Design review", 1)
        compare(part(over, "eventTitle").color, Theme.muted)
        compare(part(ahead, "eventTitle").color, Theme.text)
        verify(!Qt.colorEqual(part(over, "eventGround").color, part(ahead, "eventGround").color))
    }

    function test_an_event_cut_off_has_a_straight_edge() {
        const host = make("fillCrowd")
        const both = part(eventOf(host, "Release week 2.4", 0), "eventGround")
        compare(both.topLeftRadius, 0)
        compare(both.bottomRightRadius, 0)
        const night = part(eventOf(host, "Night shift", 4), "eventGround")
        compare(night.topLeftRadius, 0)
        compare(night.bottomLeftRadius, Theme.eventRadius)
        const release = part(eventOf(host, "Release", 4), "eventGround")
        compare(release.topLeftRadius, Theme.eventRadius)
        compare(release.bottomLeftRadius, 0)
    }

    // --- Contrast, over every colour a calendar can have (DESIGN §2.16) ---

    function luminance(colour: color): real {
        const part = value => value <= 0.04045 ? value / 12.92 : Math.pow((value + 0.055) / 1.055, 2.4)
        return 0.2126 * part(colour.r) + 0.7152 * part(colour.g) + 0.0722 * part(colour.b)
    }
    function contrast(first: color, second: color): real {
        const one = luminance(first)
        const other = luminance(second)
        return (Math.max(one, other) + 0.05) / (Math.min(one, other) + 0.05)
    }
    function test_every_colour_can_be_read_data(): var {
        return [{ tag: "dark", dark: true }, { tag: "light", dark: false }]
    }
    function test_every_colour_can_be_read(data: var) {
        Session.dark = data.dark
        const names = Object.keys(Theme.categoryShades)
        compare(names.length, 25)
        const lowest = {}
        const measure = (what, needs, first, second, name) => {
            const found = contrast(first, second)
            if (!(lowest[what]?.found <= found))
                lowest[what] = { found: found, name: name, needs: needs }
        }
        for (const name of names) {
            const shade = Theme.calendarColour(name)
            const fill = Theme.mix(Theme.pane, shade, Theme.eventTint)
            const over = Theme.mix(Theme.pane, shade, Theme.eventTint * Theme.eventTintOver)
            const hovered = Theme.mix(fill, Theme.hover, Theme.hover.a)
            const mark = createTemporaryObject(markComponent, testCase, { colour: name })
            measure("text, fill", 4.5, Theme.text, fill, name)
            measure("text, hovered", 4.5, Theme.text, hovered, name)
            measure("textSoft, fill", 4.5, Theme.textSoft, fill, name)
            measure("textSoft, hovered", 4.5, Theme.textSoft, hovered, name)
            measure("muted, over", 4.5, Theme.muted, over, name)
            measure("muted signs, fill", 3, Theme.muted, fill, name)
            measure("negative sign, fill", 3, Theme.negative, fill, name)
            measure("shape, fill", 3, mark.color, fill, name)
            measure("shape, over", 3, mark.color, over, name)
            measure("bar, fill", 3, shade, fill, name)
            measure("outline, pane", 3, shade, Theme.pane, name)
            measure("outline, window", 3, shade, Theme.window, name)
            measure("ring, pane", 3, Theme.accent, Theme.pane, name)
            measure("ring, fill", 3, Theme.accent, fill, name)
        }
        for (const what in lowest)
            verify(lowest[what].found >= lowest[what].needs, what + " " + lowest[what].found + " " + lowest[what].name)
    }
    Component {
        id: markComponent

        CalendarMark {
            shape: "square"
        }
    }

    // --- The month ---

    function test_the_month_fills_the_height() {
        const host = make("fillMonth")
        const weeks = part(host, "monthWeeks")
        const last = part(host, "monthDay34")
        compare(last.y + last.height, weeks.height)
        compare(last.x + last.width, weeks.width)
        verify(part(part(host, "monthDay15"), "todayLine").visible)
        compare(part(part(host, "monthDay0"), "monthNumber").text, "30 Nov")
        compare(part(host, "monthWeekNumber2").text, "51")
        verify(Qt.colorEqual(part(host, "monthDay5").color, Theme.window))
        verify(Qt.colorEqual(part(host, "monthDay0").color, Theme.window))
        verify(Qt.colorEqual(part(host, "monthDay1").color, Theme.pane))
    }

    function test_a_day_of_the_month_is_pressed_or_opened() {
        const host = make("fillMonth")
        const day = part(host, "monthDay8")
        mouseClick(day, 60, 60)
        compare(host.calendar.calls, ["pressDay 8"])
        mouseClick(part(day, "monthNumber"))
        compare(host.calendar.calls, ["pressDay 8", "openDay 8"])
    }

    function test_a_narrow_month_has_marks_for_titles() {
        const host = make("narrowMonth", { width: 500, height: 700 })
        host.screen.narrow = true
        waitForRendering(host)
        const cell = part(host, "monthDay15")
        const right = boxOf(host, cell).x + cell.width
        let signs = 0
        for (let row = 0; row < host.calendar.count; ++row) {
            const at = host.calendar.get(row)
            verify(!findChild(host, "calendarEvent" + row))
            const drawn = findChild(host, "calendarSign" + row) ?? findChild(host, "calendarMore" + row)
            if (drawn && at.week === 2) {
                ++signs
                const box = boxOf(host, drawn)
                verify(box.x + box.width <= right, row + " leaves its day")
            }
        }
        compare(signs, 5)
        compare(part(host, "calendarStrip0").height, Theme.monthMarkLine)
        // A press on a number is a press on its day.
        mouseClick(part(part(host, "monthDay8"), "monthNumber"))
        compare(host.calendar.calls[host.calendar.calls.length - 1], "pressDay 8")
    }

    // Large letters: nothing leaves its day, and nothing is cut.
    function test_a_narrow_month_in_large_letters() {
        const host = make("narrowMonth", { width: 500, height: 560 })
        host.screen.narrow = true
        const bar = part(host, "calendarViewButton"), title = part(host, "calendarTitle")
        const month = part(host, "calendarMonth")
        verify(bar.text.length > 0)
        compare(month.roomMarks, 4)
        Session.textScale = 1.5
        waitForRendering(host)
        tryVerify(() => !month.marksWrap)
        verify(month.roomMarks >= 1 && month.roomMarks < 4)
        const last = host.calendar.calls[host.calendar.calls.length - 1].split(" ")
        compare(last[3] + " " + last[4], month.roomMarks + " true")
        const number = part(part(host, "monthDay0"), "monthNumber")
        compare(number.text, "30 Nov")
        verify(number.contentWidth <= part(host, "monthDay0").width - number.x)
        verify(!title.truncated && bar.text === "")
        compare(bar.Accessible.name, "View: Month")
        bar.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => part(bar, "calendarViewTip").visible)
    }

    // --- What has room ---

    function test_the_core_hears_what_has_room() {
        const host = make("fillWorkWeek")
        compare(host.screen.room.split(",")[0], String(Math.floor((990 - Theme.hoursWidth) / Theme.dayMinWidth)))
        host.width = 500
        tryVerify(() => host.calendar.calls.length > 0)
        const [name, days, columns, lines, narrow] = host.calendar.calls[host.calendar.calls.length - 1].split(" ")
        compare(name, "setRoom")
        compare(Number(days), Math.floor((500 - Theme.hoursWidth) / Theme.dayMinWidth))
        compare(Number(columns), 1)
        verify(Number(lines) >= 1)
        compare(narrow, "false")
        host.calendar.calls = []
        host.width = 501
        waitForRendering(host)
        compare(host.calendar.calls, [])
        host.screen.narrow = true
        compare(host.calendar.calls.length, 1)
        verify(host.calendar.calls[0].endsWith(" true"))
    }

    function test_it_says_when_it_is_shown() {
        const host = make("fillWorkWeek")
        host.visible = false
        compare(host.calendar.calls, ["setShown false"])
        host.visible = true
        compare(host.calendar.calls, ["setShown false", "setShown true"])
    }

    // --- The keys ---

    function test_the_keys_go_to_the_core_data(): var {
        return [
            { tag: "Up", key: Qt.Key_Up, call: "move up" },
            { tag: "Down", key: Qt.Key_Down, call: "move down" },
            { tag: "Left", key: Qt.Key_Left, call: "move left" },
            { tag: "Right", key: Qt.Key_Right, call: "move right" },
            { tag: "Home", key: Qt.Key_Home, call: "move home" },
            { tag: "End", key: Qt.Key_End, call: "move end" },
            { tag: "Page Up", key: Qt.Key_PageUp, call: "move page-up" },
            { tag: "Page Down", key: Qt.Key_PageDown, call: "move page-down" },
            { tag: "Shift+Up", key: Qt.Key_Up, held: Qt.ShiftModifier, call: "stretch -1" },
            { tag: "Shift+Down", key: Qt.Key_Down, held: Qt.ShiftModifier, call: "stretch 1" },
            { tag: "Enter", key: Qt.Key_Return, call: "openChosen" },
            { tag: "Enter of the numbers", key: Qt.Key_Enter, held: Qt.KeypadModifier, call: "openChosen" },
            { tag: "Ctrl+.", key: Qt.Key_Period, held: Qt.ControlModifier, call: "move next-event" },
            { tag: "Ctrl+Shift+.", key: Qt.Key_Period, held: Qt.ControlModifier | Qt.ShiftModifier, call: "move previous-event" },
            { tag: "Ctrl+Left", key: Qt.Key_Left, held: Qt.ControlModifier, call: "go -1" },
            { tag: "Ctrl+Right", key: Qt.Key_Right, held: Qt.ControlModifier, call: "go 1" },
            { tag: "Alt+Up", key: Qt.Key_Up, held: Qt.AltModifier, call: "goBy week -1" },
            { tag: "Alt+Down", key: Qt.Key_Down, held: Qt.AltModifier, call: "goBy week 1" },
            { tag: "Alt+Page Up", key: Qt.Key_PageUp, held: Qt.AltModifier, call: "goBy month -1" },
            { tag: "Alt+Page Down", key: Qt.Key_PageDown, held: Qt.AltModifier, call: "goBy month 1" },
            { tag: "Ctrl+T", key: Qt.Key_T, held: Qt.ControlModifier, call: "goToday" },
            { tag: "Alt+Shift+Home", key: Qt.Key_Home, held: Qt.AltModifier | Qt.ShiftModifier, call: "goToday" },
            { tag: "Ctrl+Alt+1", key: Qt.Key_1, held: Qt.ControlModifier | Qt.AltModifier, call: "showView day" },
            { tag: "Ctrl+Alt+5", key: Qt.Key_5, held: Qt.ControlModifier | Qt.AltModifier, call: "showView agenda" },
            { tag: "Ctrl++", key: Qt.Key_Plus, held: Qt.ControlModifier, call: "tallerHours 1" },
            { tag: "Ctrl+=", key: Qt.Key_Equal, held: Qt.ControlModifier, call: "tallerHours 1" },
            { tag: "Ctrl+-", key: Qt.Key_Minus, held: Qt.ControlModifier, call: "tallerHours -1" }
        ]
    }
    function test_the_keys_go_to_the_core(data: var) {
        for (const fill of ["fillWorkWeek", "fillMonth"]) {
            const host = make(fill)
            grid(host)
            host.calendar.calls = []
            keyClick(data.key, data.held ?? Qt.NoModifier)
            compare(host.calendar.calls, [data.call], fill)
            host.destroy()
        }
    }

    // A Mac has its own (§4.7), and those of the other systems do nothing there.
    function test_a_mac_s_keys_go_to_the_core_data(): var {
        const command = Qt.ControlModifier, option = Qt.AltModifier, control = Qt.MetaModifier
        return [
            { tag: "⌘T", key: Qt.Key_T, held: command, call: "goToday" },
            { tag: "⌥⌘←", key: Qt.Key_Left, held: option | command, call: "go -1" },
            { tag: "⌥⌘→", key: Qt.Key_Right, held: option | command, call: "go 1" },
            { tag: "⌥⌘↑", key: Qt.Key_Up, held: option | command, call: "goBy week -1" },
            { tag: "⌥⌘⇟", key: Qt.Key_PageDown, held: option | command, call: "goBy month 1" },
            { tag: "⌥⌘5", key: Qt.Key_5, held: option | command, call: "showView agenda" },
            { tag: "⌃]", key: Qt.Key_BracketRight, held: control, call: "move next-event" },
            { tag: "⌃[", key: Qt.Key_BracketLeft, held: control, call: "move previous-event" },
            { tag: "⌘←", key: Qt.Key_Left, held: command, call: "" },
            { tag: "⌥↑", key: Qt.Key_Up, held: option, call: "" },
            { tag: "⌘.", key: Qt.Key_Period, held: command, call: "" }
        ]
    }
    function test_a_mac_s_keys_go_to_the_core(data: var) {
        Session.system = "macos"
        const host = make("fillWorkWeek")
        grid(host)
        host.calendar.calls = []
        keyClick(data.key, data.held)
        compare(host.calendar.calls, data.call.length > 0 ? [data.call] : [])
    }

    function test_a_mac_s_keys_change_an_event() {
        Session.system = "macos"
        const host = make("fillWorkWeek")
        grid(host)
        const row = rowOf(host, "Focus time", 4)
        host.calendar.choose(row)
        host.calendar.calls = []
        keyClick(Qt.Key_Down, Qt.MetaModifier | Qt.AltModifier)
        compare(host.calendar.calls, ["nudge later"])
        keyClick(Qt.Key_Return)
        compare(last(host), "drop")
        // The key named "delete" there.
        keyClick(Qt.Key_Backspace)
        compare(last(host), "deleteChosen")
        keyClick(Qt.Key_M, Qt.ControlModifier | Qt.ShiftModifier)
        verify(host.calendar.calls.some(call => call.startsWith("moveToCalendar")), host.calendar.calls.join(", "))
        compare(part(host, "calendarEarlier").toolTipText, "Earlier (Ctrl+Alt+Left)")
    }

    function test_a_letter_begins_an_event() {
        const host = make("fillWorkWeek")
        grid(host)
        keyClick("s")
        keyClick("7")
        compare(host.calendar.calls, ["typeTitle s", "typeTitle 7"])
        host.calendar.calls = []
        // These are other keys' work: the shortcuts, the next control, a menu.
        keyClick("?")
        keyClick(Qt.Key_Space)
        keyClick("s", Qt.ControlModifier)
        compare(host.calendar.calls, [])
    }

    function test_an_event_opens_in_its_own_window() {
        const host = make("fillWorkWeek")
        grid(host)
        keyClick(Qt.Key_O, Qt.ControlModifier)
        compare(host.calendar.calls, [])
        const row = rowOf(host, "Budget check", 2)
        host.calendar.choose(row)
        keyClick(Qt.Key_O, Qt.ControlModifier)
        compare(host.calendar.calls, ["openWindow " + row])
        host.calendar.calls = []
        mouseClick(eventOf(host, "Budget check", 2))
        compare(host.calendar.calls, ["open " + row])
    }

    function test_what_the_keys_come_to_is_seen() {
        const host = make("fillWorkWeek")
        const body = part(host, "calendarBody")
        host.calendar.revealRequested(0, false)
        tryCompare(body, "contentY", 0)
        grid(host)
        const row = rowOf(host, "Pick up the car", 4)
        host.calendar.choose(row)
        const event = part(host, "calendarEvent" + row)
        const seen = () => {
            const at = event.mapToItem(body, 0, 0)
            return at.y >= 0 && at.y + event.height <= body.height
        }
        tryVerify(seen)
        verify(part(event, "eventRing").visible)
        host.calendar.chooseFree(2, 0, 30)
        tryCompare(body, "contentY", 0)
        verify(!part(event, "eventRing").visible)
        verify(part(host, "calendarCursor").visible)
    }

    function test_free_time_is_pulled_over() {
        const host = make("fillWorkWeek")
        const room = part(host, "calendarFreeRoom")
        const x = room.width * 0.9
        mousePress(room, x, 12 * 48 + 2)
        mouseMove(room, x, 13 * 48 + 2)
        mouseRelease(room, x, 13 * 48 + 2)
        const calls = host.calendar.calls
        compare(calls[0], "pressTime 4 722")
        verify(calls.includes("pullTime 4 782"))
        compare(calls[calls.length - 1], "releaseTime")
    }

    // --- The bar ---

    function test_the_bar_moves_and_changes_the_view() {
        const host = make("fillWorkWeek")
        mouseClick(part(host, "calendarToday"))
        mouseClick(part(host, "calendarEarlier"))
        mouseClick(part(host, "calendarLater"))
        compare(host.calendar.calls, ["goToday", "go -1", "go 1"])
        compare(part(host, "calendarTitle").text, "14–18 December 2026")
        verify(!part(host, "calendarTitle").truncated)
        verify(part(host, "calendarWeek").visible)
        const views = part(host, "calendarViews")
        verify(views.visible)
        verify(!part(host, "calendarViewButton").visible)
        host.calendar.calls = []
        views.chosen(3)
        compare(host.calendar.calls, ["showView month"])
    }

    function test_a_narrow_bar_folds_the_views_into_a_menu() {
        const host = make("fillWorkWeek", { width: 500, height: 700 })
        host.screen.narrow = true
        waitForRendering(host)
        verify(!part(host, "calendarViews").visible)
        const button = part(host, "calendarViewButton")
        verify(button.visible)
        compare(button.Accessible.name, "View: Work week")
        const title = part(host, "calendarTitle")
        verify(boxOf(host, title).x + title.width <= boxOf(host, button).x)
        button.forceActiveFocus(Qt.TabFocusReason)
        host.calendar.calls = []
        keyClick(Qt.Key_Space)
        const menu = part(host, "calendarViewMenu")
        tryCompare(menu, "opened", true)
        verify(menu.itemAt(1).marked)
        verify(!menu.itemAt(0).marked)
        menu.itemAt(3).triggered()
        compare(host.calendar.calls, ["showView month"])
        menu.close()
        tryCompare(menu, "visible", false)
    }

    function test_the_more_menu() {
        const host = make("fillWorkWeek")
        part(host, "calendarMoreButton").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        const menu = part(host, "calendarMoreMenu")
        tryCompare(menu, "opened", true)
        const entry = name => {
            for (let at = 0; at < menu.count; ++at)
                if (menu.itemAt(at).objectName === name)
                    return menu.itemAt(at)
            fail(name)
            return null
        }
        verify(entry("more-taller").enabled)
        verify(!entry("more-lower").enabled)
        verify(entry("more-weeks").marked)
        host.calendar.calls = []
        for (const name of ["more-taller", "more-weeks", "more-settings"])
            entry(name).triggered()
        compare(host.calendar.calls, ["tallerHours 1", "setWeekNumbers false"])
        compare(host.asked, ["settings"])
        menu.close()
        tryCompare(menu, "visible", false)
    }

    // --- The list of a day ---

    function test_the_list_of_a_day_gives_the_keyboard_back() {
        const host = make("fillMonth")
        const month = grid(host)
        host.day.fill(8)
        host.calendar.dayListRequested(host.calendar.count - 1)
        const list = part(host, "calendarDayList")
        tryCompare(list, "opened", true)
        const rows = part(list.contentItem, "dayListRows")
        tryCompare(rows, "activeFocus", true)
        compare(rows.Accessible.name, "Tuesday 15 December")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_End)
        compare(host.day.currentRow, 7)
        keyClick(Qt.Key_Home)
        compare(host.day.currentRow, 0)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        verify(host.day.calls.includes("open 1"))
        tryCompare(list, "visible", false)
        verify(host.day.calls.includes("close"))
        tryCompare(month, "activeFocus", true)
        host.calendar.dayListRequested(-1)
        tryCompare(list, "opened", true)
        keyClick(Qt.Key_Escape)
        tryCompare(list, "visible", false)
        tryCompare(month, "activeFocus", true)
    }

    // --- The screen reader ---

    function test_a_screen_reader_hears_the_core_s_sentences() {
        const host = make("fillCrowd")
        const hours = grid(host)
        compare(hours.Accessible.role, Accessible.Table)
        compare(hours.Accessible.name, "14–18 December 2026")
        const event = eventOf(host, "Maybe there", 1)
        compare(event.Accessible.role, Accessible.ListItem)
        compare(event.Accessible.name, "Maybe. Maybe there. Tuesday 15 December, 09:00 to 10:00. Room 4. Work, Calendar.")
        verify(!event.Accessible.focused)
        host.calendar.choose(rowOf(host, "Maybe there", 1))
        verify(event.Accessible.focused)
        verify(event.Accessible.selected)
        compare(part(host, "calendarDay1").Accessible.role, Accessible.ColumnHeader)
        verify(part(host, "calendarDay1").Accessible.name.startsWith("Tuesday 15 December, today"))
        const more = part(host, "calendarMore" + (rowOf(host, "Demo day", 0) + 1))
        compare(more.Accessible.role, Accessible.Button)
        compare(more.Accessible.name, "2 more at 09:30. Monday 14 December.")
        host.calendar.chooseFree(2, 780, 810)
        const cursor = part(host, "calendarCursor")
        compare(cursor.Accessible.name, "Wednesday 16 December, 13:00. Free. Enter for a new event.")
        verify(cursor.Accessible.focused)
        verify(!event.Accessible.focused)
        compare(part(host, "calendarNowText").Accessible.name, "Now, 09:48")
        compare(part(host, "calendarViews").Accessible.name, "View")
        compare(part(host, "calendarEarlier").Accessible.name, "Earlier")
    }

    function test_a_screen_reader_hears_the_days_of_a_month() {
        const host = make("fillMonth")
        grid(host)
        const day = part(host, "monthDay15")
        compare(day.Accessible.role, Accessible.Cell)
        verify(day.Accessible.name.startsWith("Tuesday 15 December, today"))
        verify(!day.Accessible.focused)
        host.calendar.chooseFree(15, 0, 0)
        verify(day.Accessible.focused)
        verify(day.Accessible.selected)
        compare(part(host, "monthWeekNumber2").Accessible.name, "Week 51")
    }

    // --- Tab, and what there is when there is nothing ---

    function test_the_grid_is_one_stop() {
        const host = make("fillWorkWeek")
        grid(host)
        keyClick(Qt.Key_Tab)
        verify(!part(host, "calendarHours").activeFocus)
        keyClick(Qt.Key_Backtab)
        verify(part(host, "calendarHours").activeFocus)
        keyClick(Qt.Key_Backtab)
        verify(part(host, "calendarMoreButton").activeFocus)
    }

    function test_the_keyboard_goes_on_with_the_view() {
        const host = make("fillWorkWeek")
        grid(host)
        host.calendar.fillMonth(false)
        tryCompare(part(host, "calendarMonth"), "activeFocus", true)
        host.agenda.fill()
        host.calendar.view = "agenda"
        tryCompare(part(host, "calendarAgenda"), "activeFocus", true)
        verify(!part(host, "calendarMonth").visible)
        host.calendar.fillWorkWeek()
        tryCompare(part(host, "calendarHours"), "activeFocus", true)
        host.calendar.page("offline")
        tryCompare(part(host, "calendarPage").button, "activeFocus", true)
    }

    // Said over the view, which gets lower by it.
    function test_an_account_to_sign_in_again() {
        const host = make("fillWorkWeek")
        const hours = part(host, "calendarHours")
        const before = hours.height
        host.calendar.signInBar()
        const bar = part(host, "calendarBar-sign-in-work")
        compare(bar.height, Theme.controlXl)
        tryCompare(hours, "height", before - bar.height)
        compare(bar.Accessible.name, "Sign in again to keep the calendars of Work up to date. This is as of 08:30.")
        const button = part(bar, "action-sign-in")
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        // The view has more room then, and may say so.
        compare(host.calendar.calls.filter(call => call.startsWith("barActed")), ["barActed sign-in-work sign-in"])
        // It goes, and the keyboard goes on to the grid.
        tryCompare(hours, "height", before)
        tryCompare(hours, "activeFocus", true)
    }

    function test_the_series_that_are_not_shown_in_full() {
        const host = make("fillWorkWeek")
        host.calendar.seriesBars()
        const which = part(part(host, "calendarBar-often"), "action-which")
        which.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        const menu = part(host, "calendarEventMenu")
        tryCompare(menu, "opened", true)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        compare(host.calendar.calls.slice(-1), ["runMenu series-1"])
        tryCompare(which, "activeFocus", true)
        tryCompare(menu, "visible", false)
        // "Show what" leaves the bar until what it shows was read.
        mouseClick(part(part(host, "calendarBar-split"), "action-what"))
        compare(host.calendar.calls.slice(-1), ["barActed split what"])
        compare(host.calendar.bars.length, 2)
        // One that is dismissed leaves the other, which was heard already.
        const bars = part(host, "calendarBar-split").parent
        compare(Object.keys(bars.heard).sort(), ["often", "split"])
        mouseClick(part(part(host, "calendarBar-split"), "action-dismiss"))
        compare(host.calendar.calls.slice(-1), ["barActed split dismiss"])
        compare(Object.keys(bars.heard), ["often"])
        compare(host.calendar.bars.length, 1)
    }

    function test_a_bar_without_room_has_its_buttons_under_the_words() {
        const host = make("fillWorkWeek", { width: 340, height: 640 })
        host.calendar.signInBar()
        const bar = part(host, "calendarBar-sign-in-work")
        const words = part(bar, "calendarBarWords")
        const button = part(bar, "action-sign-in")
        verify(words.lineCount > 1)
        verify(button.mapToItem(bar, 0, 0).y >= words.y + words.height)
        verify(button.mapToItem(bar, 0, button.height).y <= bar.height)
    }

    function test_the_pages_say_what_to_do_data(): var {
        return [
            { tag: "offline", title: "Your calendar isn't on this computer yet", action: "Try again" },
            { tag: "none", title: "None of your accounts has a calendar", action: "Add a calendar account" }
        ]
    }
    function test_the_pages_say_what_to_do(data: var) {
        const host = make("fillWorkWeek")
        host.calendar.page(data.tag)
        const page = part(host, "calendarPage")
        verify(page.visible)
        verify(!part(host, "calendarHours").visible)
        compare(page.title, data.title)
        compare(page.button.text, data.action)
        waitForRendering(host)
        host.calendar.calls = []
        mouseClick(page.button)
        compare(host.calendar.calls, ["pageActed"])
    }

    function test_the_first_load_and_an_empty_week() {
        const waiting = make("fillLoading")
        for (let day = 0; day < 5; ++day)
            part(waiting, "calendarWaiting" + day)
        waiting.destroy()
        const empty = make("fillNothing")
        verify(!findChild(empty, "calendarWaiting0"))
        verify(part(part(empty, "calendarBars"), "calendarEmpty").visible)
        verify(part(part(empty, "calendarBars"), "calendarEmpty").text.startsWith("Nothing this week."))
    }

    // --- The left pane ---

    function whole(fill: string): var {
        const host = make(fill, { width: 1240, height: 740, whole: true })
        host.calendars.fill()
        waitForRendering(host)
        return host
    }

    function test_the_small_month_is_one_stop() {
        const host = whole("fillWorkWeek")
        const days = part(host.pane, "smallMonthDays")
        days.forceActiveFocus(Qt.TabFocusReason)
        for (const key of [Qt.Key_Right, Qt.Key_Down, Qt.Key_Home, Qt.Key_End, Qt.Key_PageDown, Qt.Key_PageUp, Qt.Key_Return])
            keyClick(key)
        compare(host.month.calls, ["moveCursor 1", "moveCursor 7", "moveCursor -2", "moveCursor 6", "goMonth 1", "goMonth -1", "choose 27"])
        compare(host.asked, ["day"])
        host.month.calls = []
        mouseClick(part(host.pane, "smallMonthDay10"))
        mouseClick(part(host.pane, "smallMonthNext"))
        mouseClick(part(host.pane, "smallMonthPrevious"))
        compare(host.month.calls, ["choose 10", "goMonth 1", "goMonth -1"])
        compare(host.asked, ["day", "day clicked"])
        compare(days.Accessible.name, "December 2026")
        compare(part(host.pane, "smallMonthDay15").Accessible.name, "Tuesday 15 December, today, week 51")
    }

    function test_the_small_month_shows_what_is_on_screen() {
        const host = whole("fillWorkWeek")
        for (let day = 13; day < 20; ++day)
            compare(part(part(host.pane, "smallMonthDay" + day), "smallMonthBand").visible, day >= 14 && day <= 18, day)
        for (let day = 14; day < 17; ++day)
            compare(part(part(host.pane, "smallMonthDay" + day), "smallMonthToday").visible, day === 15, day)
        for (const dark of [true, false]) {
            Session.dark = dark
            const today = part(part(host.pane, "smallMonthDay15"), "smallMonthNumber")
            verify(contrast(today.color, Theme.selection) >= 4.5)
        }
    }

    function test_the_pane_s_stops_with_the_tab_key() {
        const host = whole("fillWorkWeek")
        // The end of the pane keeps its place.
        const foot = part(host.pane, "showCalendar")
        verify(foot.current && !part(host.pane, "showMail").current)
        verify(foot.mapToItem(host.pane, 0, foot.height).y > host.pane.height - Theme.space24)
        const go = (names) => {
            host.pane.focusStart(Qt.TabFocusReason)
            verify(part(host.pane, "newEvent").activeFocus)
            for (const name of names) {
                keyClick(Qt.Key_Tab)
                verify(part(host.pane, name).activeFocus, name)
            }
        }
        go(["smallMonthPrevious", "smallMonthNext", "smallMonthDays", "calendarList", "showMail"])
        // Without a calendar the list is no stop, and there is no new event.
        host.calendars.clear()
        tryCompare(part(host.pane, "calendarList"), "focusPolicy", Qt.NoFocus)
        go(["smallMonthPrevious", "smallMonthNext", "smallMonthDays", "showMail"])
        host.pane.canAdd = false
        verify(!part(host.pane, "newEvent").enabled)
        host.pane.focusStart(Qt.TabFocusReason)
        verify(part(host.pane, "smallMonthDays").activeFocus)
    }

    // An event that is let go beside the calendars goes back.
    function test_the_small_month_takes_no_event() {
        const host = whole("fillWorkWeek")
        const old = boxOf(host, eventOf(host, "Workshop preparation", 2))
        const month = boxOf(host, part(host.pane, "smallMonthDays"))
        mousePress(host, old.x + 40, old.y + 12)
        mouseMove(host, old.x + 20, old.y + 30)
        mouseMove(host, month.x + 40, month.y + 40)
        verify(host.calendar.dragging)
        compare(host.pane.dropRow, -1)
        mouseRelease(host, month.x + 40, month.y + 40)
        verify(!host.calendar.dragging)
        compare(host.calendar.calls[host.calendar.calls.length - 1], "putBack")
        verify(!host.calendar.calls.some(call => call.startsWith("dropOnCalendar")))
    }

    // In a low window the month scrolls to what the keyboard is on, and the end of the pane stays.
    function test_the_small_month_in_a_low_window() {
        const host = whole("fillWorkWeek")
        host.height = 330
        waitForRendering(host)
        const view = part(host.pane, "smallMonthView")
        verify(view.height < view.contentHeight)
        verify(part(host.pane, "showCalendar").mapToItem(host.pane, 0, 0).y > view.mapToItem(host.pane, 0, view.height).y)
        const days = part(host.pane, "smallMonthDays")
        days.forceActiveFocus(Qt.TabFocusReason)
        const seen = () => {
            const day = part(host.pane, "smallMonthDay" + host.month.cursor)
            const top = day.mapToItem(view, 0, 0).y
            return top >= -1 && top + day.height <= view.height + 1
        }
        for (let week = 0; week < 3; ++week) {
            tryVerify(seen)
            keyClick(Qt.Key_Down)
        }
        tryVerify(seen)
        keyClick(Qt.Key_Backtab)
        tryCompare(view, "contentY", 0)
    }

    function test_the_calendars_are_one_stop() {
        const host = whole("fillWorkWeek")
        host.pane.focusCalendars(Qt.TabFocusReason)
        for (const key of [Qt.Key_Space, Qt.Key_Right, Qt.Key_Down, Qt.Key_Space, Qt.Key_Delete, Qt.Key_End, Qt.Key_Space, Qt.Key_Home, Qt.Key_Left])
            keyClick(key)
        compare(host.calendars.calls, ["setExpanded 0 false", "setExpanded 0 true", "setShown 1 false", "deleteRow 1", "setShown 7 false", "setExpanded 0 false"])
        // The grid heard none of it.
        compare(host.calendar.calls, [])
        host.calendars.calls = []
        mouseClick(part(part(host.pane, "calendarRow3"), "calendarRowBody"))
        compare(host.calendars.calls, ["setShown 3 true"])
        const row = part(host.pane, "calendarRow3")
        compare(row.Accessible.role, Accessible.TreeItem)
        verify(row.Accessible.checked)
        verify(part(part(host.pane, "calendarRow4"), "calendarLock").known)
        compare(part(host.pane, "calendarRow4").Accessible.name, "Holidays in Germany, can only be read")
    }

    function test_a_calendar_s_name_is_typed_in_place() {
        const host = whole("fillWorkWeek")
        host.pane.focusCalendars(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_F2)
        const input = part(part(host.pane, "calendarRow2"), "renameInput")
        tryCompare(input, "activeFocus", true)
        compare(input.text, "Team events")
        input.text = "Calendar"
        keyClick(Qt.Key_Return)
        tryCompare(part(part(host.pane, "calendarRow2"), "renameProblemText"), "text", "There is already a calendar called Calendar here.")
        verify(input.activeFocus)
        input.text = "Everybody"
        keyClick(Qt.Key_Return)
        tryCompare(part(part(host.pane, "calendarRow2"), "calendarName"), "text", "Everybody")
        tryCompare(part(host.pane, "calendarList"), "activeFocus", true)
        keyClick(Qt.Key_F2)
        keyClick(Qt.Key_Escape)
        tryCompare(part(host.pane, "calendarList"), "activeFocus", true)
        compare(host.calendars.calls[host.calendars.calls.length - 1], "cancelName")
    }

    function test_a_calendar_s_menu_has_its_colours() {
        const host = whole("fillWorkWeek")
        host.pane.focusCalendars(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_F10, Qt.ShiftModifier)
        const menu = part(host.pane, "calendarRowMenu")
        tryCompare(menu, "opened", true)
        const off = part(menu, "menu-delete")
        compare(off.Accessible.name, "Delete calendar…, Invitations arrive here, so it can't be deleted.")
        mouseClick(off)
        verify(menu.visible)
        compare(host.calendars.calls, ["openMenu 1"])
        mouseClick(part(menu, "swatch-green"))
        verify(host.calendars.calls.includes("setColour green"))
        keyClick(Qt.Key_Escape)
        tryCompare(menu, "visible", false)
        tryCompare(part(host.pane, "calendarList"), "activeFocus", true)
        mouseClick(part(part(host.pane, "calendarRow2"), "calendarRowBody"), 60, 10, Qt.RightButton)
        tryCompare(menu, "opened", true)
        mouseClick(part(menu, "menu-only"))
        tryCompare(menu, "visible", false)
        compare(host.calendars.calls[host.calendars.calls.length - 1], "runMenu only")
    }

    function test_a_new_calendar_is_named_in_its_row() {
        const host = whole("fillWorkWeek")
        host.pane.focusCalendars(Qt.TabFocusReason)
        keyClick(Qt.Key_Menu)
        const menu = part(host.pane, "calendarRowMenu")
        tryCompare(menu, "opened", true)
        compare(part(menu, "menu-new").text, "New calendar…")
        keyClick(Qt.Key_Return)
        const input = () => part(part(host.pane, "calendarRow1"), "renameInput")
        tryVerify(() => input().activeFocus)
        compare(input().text, "New calendar")
        compare(input().selectedText, "New calendar")
        compare(input().Accessible.name, "Calendar name")
        for (const letter of "Rowing")
            keyClick(letter)
        keyClick(Qt.Key_Return)
        tryCompare(part(part(host.pane, "calendarRow1"), "calendarName"), "text", "Rowing")
        compare(host.calendars.calls[host.calendars.calls.length - 1], "acceptName Rowing")
        tryCompare(part(host.pane, "calendarList"), "activeFocus", true)
        // The calendar heard none of the letters.
        compare(host.calendar.calls, [])
    }

    function test_a_colleague_s_calendar_is_asked_for_in_the_account_s_menu() {
        const host = whole("fillWorkWeek")
        const menu = part(host.pane, "calendarRowMenu")
        host.pane.focusCalendars(Qt.TabFocusReason)
        keyClick(Qt.Key_Menu)
        tryCompare(menu, "opened", true)
        compare(part(menu, "menu-shared").text, "Open a shared calendar…")
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(menu, "visible", false)
        compare(host.calendars.calls.slice(-1), ["runMenu shared, with the keyboard"])
        mouseClick(part(part(host.pane, "calendarRow0"), "calendarRowBody"), 60, 10, Qt.RightButton)
        tryCompare(menu, "opened", true)
        mouseClick(part(menu, "menu-shared"))
        tryCompare(menu, "visible", false)
        compare(host.calendars.calls.slice(-1), ["runMenu shared"])
    }

    // Its sign says why, to the pointer and to the keyboard.
    function test_a_calendar_that_is_closed_to_the_user() {
        const host = whole("fillWorkWeek")
        const row = part(host.pane, "calendarRow3")
        const tip = part(row, "calendarClosedTip")
        compare(part(row, "calendarClosed").glyph, "")
        host.calendars.setProperty(3, "closed", "No access to this calendar any more")
        compare(part(row, "calendarClosed").glyph, "warning")
        verify(!tip.visible)
        mouseMove(part(row, "calendarRowBody"), 60, 10)
        tryCompare(tip, "visible", true)
        compare(tip.text, "No access to this calendar any more")
        mouseMove(host, 600, 500)
        tryCompare(tip, "visible", false)
        host.pane.focusCalendars(Qt.TabFocusReason)
        for (let step = 0; step < 3; ++step)
            keyClick(Qt.Key_Down)
        tryCompare(tip, "visible", true)
        keyClick(Qt.Key_Down)
        tryCompare(tip, "visible", false)
    }

    // Calendars that come in take the place of the rows there were.
    function test_a_name_stays_open_while_calendars_come_in() {
        const host = whole("fillWorkWeek")
        host.pane.focusCalendars(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_F2)
        tryVerify(() => part(part(host.pane, "calendarRow2"), "renameInput").activeFocus)
        const { name, shape, colour } = host.calendars.get(2)
        host.calendars.remove(2)
        host.calendars.insert(2, host.calendars.calendar(name, shape, colour))
        tryVerify(() => {
            const row = findChild(host.pane, "calendarRow2")
            return row !== null && (findChild(row, "renameInput")?.activeFocus ?? false)
        })
        keyClick(Qt.Key_Escape)
        tryCompare(part(host.pane, "calendarList"), "activeFocus", true)
    }

    function test_deleting_a_calendar_asks_first() {
        const host = whole("fillWorkWeek")
        const question = part(host.pane, "calendarDeleteQuestion")
        const ask = () => {
            host.pane.focusCalendars(Qt.TabFocusReason)
            host.calendars.calls = []
            host.calendars.ask()
            tryCompare(question, "opened", true)
            verify(part(question, "confirmCancel").activeFocus)
        }
        ask()
        compare(part(question, "confirmTitle").text, "Delete “Team events”?")
        compare(part(question, "confirmMessage").text, "Its 214 events are deleted too. This can't be undone.")
        verify(part(question, "confirmDetails").text.startsWith("The next one is “Offsite”"))
        const remark = part(question, "confirmRemark")
        compare(remark.text, "If you share it with others, they lose it too.")
        for (const dark of [true, false]) {
            Session.dark = dark
            compare(remark.color, Theme.muted)
        }
        compare(part(question, "confirmAct").text, "Delete calendar")
        keyClick(Qt.Key_Escape)
        tryCompare(question, "visible", false)
        compare(host.calendars.calls, ["answer false"])
        tryCompare(part(host.pane, "calendarList"), "activeFocus", true)
        ask()
        keyClick(Qt.Key_Return)
        tryCompare(question, "visible", false)
        compare(host.calendars.calls, ["answer false"])
        ask()
        keyClick(Qt.Key_Tab)
        keyClick(Qt.Key_Return)
        tryCompare(question, "visible", false)
        compare(host.calendars.calls, ["answer true"])
    }

    // The question opens as it was asked for: with the ring only for the keyboard.
    function test_the_question_knows_how_it_was_asked_for_data(): var {
        return [{ tag: "keyboard", reason: Qt.TabFocusReason, ring: true }, { tag: "mouse", reason: Qt.MouseFocusReason, ring: false }]
    }
    function test_the_question_knows_how_it_was_asked_for(data: var) {
        const host = whole("fillWorkWeek")
        const question = part(host.pane, "calendarDeleteQuestion")
        host.pane.focusCalendars(data.reason)
        host.calendars.ask()
        tryCompare(question, "opened", true)
        const cancel = part(question, "confirmCancel")
        verify(cancel.activeFocus)
        compare(cancel.visualFocus, data.ring)
    }

    // What isn't at the server yet has the sign of that, and what the server didn't take another one.
    function test_the_signs_of_a_calendar_that_is_not_saved() {
        const host = whole("fillWorkWeek")
        const row = part(host.pane, "calendarRow2")
        const has = () => [part(row, "calendarWaits").known, part(row, "calendarFailed").known]
        compare(has(), [false, false])
        host.calendars.setProperty(2, "waits", true)
        compare(has(), [true, false])
        compare(part(row, "calendarName").tone, Label.Muted)
        host.calendars.setProperty(2, "waits", false)
        host.calendars.setProperty(2, "failed", true)
        compare(has(), [false, true])
        for (const dark of [true, false]) {
            Session.dark = dark
            compare(part(row, "calendarFailed").color, Theme.negative)
            verify(contrast(Theme.negative, Theme.window) >= 3)
        }
    }

    function test_an_account_that_waits_for_its_sign_in() {
        const host = whole("fillWorkWeek")
        const row = part(host.pane, "calendarRow5")
        verify(!part(row, "calendarSignIn").visible)
        host.calendars.setProperty(5, "needsSignIn", true)
        waitForRendering(host)
        verify(part(row, "calendarRowWarning").known)
        mouseClick(part(row, "calendarSignIn"))
        compare(host.calendars.calls, ["signInAgain 5"])
        compare(host.asked, ["sign in"])
    }

    // --- The quick look ---

    function look(host: var, name: string, title: string, day: int): var {
        host.details.show(name)
        grid(host)
        host.calendar.choose(rowOf(host, title, day))
        host.calendar.open(host.calendar.currentRow)
        const panel = part(host, "calendarLook")
        tryCompare(panel, "opened", true)
        return panel
    }

    function test_the_look_shows_what_the_core_offers_data(): var {
        return [
            { tag: "standUp", title: "Platform stand-up", day: 1 }, { tag: "invitation", title: "Q1 planning", day: 3 },
            { tag: "own", title: "Focus time", day: 4 }, { tag: "busy", title: "Design review", day: 1 },
            { tag: "cancelled", title: "Supplier call", day: 1 }, { tag: "review", title: "Design review", day: 1 },
            { tag: "proposed", title: "Q1 planning", day: 3 }, { tag: "untold", title: "Q1 planning", day: 3 },
            { tag: "holiday", title: "Focus time", day: 4 }
        ]
    }
    function test_the_look_shows_what_the_core_offers(data: var) {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        const panel = look(host, data.tag, data.title, data.day)
        compare(panel.name, host.details.spokenName)
        compare(part(panel, "lookTitle").text, host.details.title)
        compare(part(panel, "lookTitle").font.strikeout, host.details.struck)
        host.details.facts.forEach((fact, at) => compare(part(panel, "fact" + at).visible, true))
        verify(!findChild(panel, "fact" + host.details.facts.length))
        for (const action of host.details.actions)
            verify(part(panel, "action-" + action.id).visible, action.id)
        verify(panel.x >= 0 && panel.x + panel.width <= 1240)
        // It is beside its event, never over it.
        const event = boxOf(host, eventOf(host, data.title, data.day))
        verify(panel.x >= event.x + event.width || panel.x + panel.width <= event.x)
        if (host.details.actions.length > 0) {
            part(panel, "action-" + host.details.actions[0].id).clicked()
            verify(host.details.calls.includes("act " + host.details.actions[0].id))
        }
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        verify(host.details.calls.includes("close"))
        tryCompare(part(host, "calendarHours"), "activeFocus", true)
    }

    function test_what_can_only_be_read_is_copied() {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        const panel = look(host, "holiday", "Focus time", 4)
        const copy = part(panel, "tool-copy")
        compare(copy.text, "Copy to my calendar")
        compare(copy.Accessible.description, "Only for you: its people and files don't come along.")
        // It is the first there, so it has the keys, and its words are heard and seen.
        tryCompare(copy, "activeFocus", true)
        verify(!findChild(panel, "tool-delete"))
        copy.clicked()
        verify(host.details.calls.includes("act copy"))
        host.details.finished()
        tryCompare(panel, "visible", false)
    }

    function test_the_look_fits_a_narrow_window() {
        const host = make("fillWorkWeek", { width: 500, height: 560 })
        const panel = look(host, "invitation", "Q1 planning", 3)
        verify(panel.x >= 0 && panel.x + panel.width <= testCase.width)
        verify(panel.y >= 0 && panel.y + panel.height <= testCase.height)
        host.details.finished()
        tryCompare(panel, "visible", false)
    }

    function test_the_key_opens_the_window_from_the_look() {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        const panel = look(host, "own", "Focus time", 4)
        keyClick(Qt.Key_O, Qt.ControlModifier)
        verify(host.details.calls.includes("act window"))
        host.details.calls = []
        part(panel, "lookClose").forceActiveFocus(Qt.TabFocusReason)
        // Where it isn't offered the key does nothing.
        host.details.foot = []
        keyClick(Qt.Key_O, Qt.ControlModifier)
        compare(host.details.calls, [])
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
    }

    // The panel opens before the core has answered: the first button has the keys once it is there, unless they went elsewhere.
    function test_the_look_gives_the_keys_to_a_button_that_comes_later() {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        grid(host)
        host.calendar.choose(rowOf(host, "Q1 planning", 3))
        host.calendar.open(host.calendar.currentRow)
        const panel = part(host, "calendarLook")
        tryCompare(panel, "opened", true)
        tryCompare(part(panel, "lookClose"), "activeFocus", true)
        host.details.show("invitation")
        tryCompare(part(panel, "action-accept"), "activeFocus", true)
        part(panel, "action-decline").forceActiveFocus(Qt.TabFocusReason)
        host.details.show("invitation")
        verify(!part(panel, "action-accept").activeFocus)
        host.details.finished()
        tryCompare(panel, "visible", false)
    }
    // Enter opened the look, and its first button answers the organiser: a double Enter says nothing, also when the button comes later.
    function test_a_second_enter_accepts_nothing_data(): var {
        return [{ tag: "there at once", later: false }, { tag: "comes later", later: true }]
    }
    function test_a_second_enter_accepts_nothing(data: var) {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        grid(host)
        if (!data.later)
            host.details.show("invitation")
        host.calendar.choose(rowOf(host, "Q1 planning", 3))
        host.calendar.open(host.calendar.currentRow)
        const panel = part(host, "calendarLook")
        if (data.later) {
            tryCompare(part(panel, "lookClose"), "activeFocus", true)
            host.details.show("invitation")
        }
        const accept = part(panel, "action-accept")
        tryCompare(accept, "activeFocus", true)
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        wait(accept.hold.gap + 20)
        verify(!host.details.calls.includes("act accept"))
        verify(panel.visible)
        keyClick(Qt.Key_Return)
        tryVerify(() => host.details.calls.includes("act accept"))
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
    }
    // The core tells more of an event a moment after it is shown, and the buttons are made anew: the one with the keyboard keeps it, there
    // and in the foot, and an Enter does what it says.
    function test_the_keys_stay_on_their_button_when_more_is_told_data(): var {
        return [{ tag: "the first", button: "action-accept", call: "act accept" }, { tag: "another", button: "action-decline", call: "act decline" },
                { tag: "a link", button: "action-propose", call: "act propose" }, { tag: "in the foot", button: "tool-reply", call: "act reply" }]
    }
    function test_the_keys_stay_on_their_button_when_more_is_told(data: var) {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        const panel = look(host, "invitation", "Q1 planning", 3)
        const before = part(panel, data.button)
        before.forceActiveFocus(Qt.TabFocusReason)
        const more = one => Object.assign({ note: "They hear of it" }, one)
        host.details.actions = host.details.actions.map(more)
        host.details.foot = host.details.foot.map(more)
        const after = part(panel, data.button)
        verify(after !== before, "it was made anew")
        verify(after.activeFocus)
        verify(after.visualFocus)
        // The one that comes with the Enter that opened the panel still does nothing.
        wait(after.hold.gap + 20)
        host.details.calls = []
        keyClick(Qt.Key_Return)
        tryVerify(() => host.details.calls.includes(data.call))
    }
    // The one with the keyboard isn't offered any more: the first has it, and a press that was meant for the other does nothing.
    function test_the_keys_of_a_button_that_went_answer_nothing_data(): var {
        return [{ tag: "a button", list: "actions", button: "action-accept", next: "action-maybe" },
                { tag: "in the foot", list: "foot", button: "tool-reply", next: "tool-window" }]
    }
    function test_the_keys_of_a_button_that_went_answer_nothing(data: var) {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        const panel = look(host, "invitation", "Q1 planning", 3)
        part(panel, data.button).forceActiveFocus(Qt.TabFocusReason)
        host.details.calls = []
        host.details[data.list] = host.details[data.list].slice(1)
        verify(part(panel, data.next).activeFocus)
        keyClick(Qt.Key_Return)
        compare(host.details.calls, [])
    }
    // Delete was used last in the foot, and the next event is opened with a double Enter.
    function test_a_second_enter_deletes_nothing_after_delete_was_used() {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        let panel = look(host, "own", "Focus time", 4)
        host.details.actions = []
        const used = part(panel, "tool-delete")
        used.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => host.details.calls.includes("act delete"))
        host.details.finished()
        tryCompare(panel, "visible", false)

        panel = look(host, "own", "Focus time", 4)
        compare(part(panel, "lookFoot").stopId, "delete", "Tab still goes to the one used last")
        verify(part(panel, "tool-edit").visible)
        host.details.calls = []
        verify(!part(panel, "tool-delete").activeFocus)
        verify(part(panel, "lookClose").activeFocus)
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        tryCompare(panel, "visible", false)
        verify(!host.details.calls.includes("act delete"))
    }
    // The foot's first button has the keys where there is nothing else: it waits for a press of its own.
    function test_a_second_enter_edits_nothing() {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        grid(host)
        host.details.show("own")
        host.calendar.choose(rowOf(host, "Focus time", 4))
        host.calendar.open(host.calendar.currentRow)
        const panel = part(host, "calendarLook")
        const edit = part(panel, "tool-edit")
        tryCompare(edit, "activeFocus", true)
        keyClick(Qt.Key_Return)
        keyClick(Qt.Key_Space)
        wait(edit.hold.gap + 20)
        verify(!host.details.calls.some(call => call.startsWith("act")))
        keyClick(Qt.Key_Return)
        tryVerify(() => host.details.calls.includes("act edit"))
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
    }
    function test_a_second_enter_deletes_nothing() {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        grid(host)
        host.details.show("own")
        host.details.actions = []
        host.details.foot = host.details.foot.filter(one => one.id === "delete")
        compare(host.details.foot.length, 1)
        host.calendar.choose(rowOf(host, "Focus time", 4))
        host.calendar.open(host.calendar.currentRow)
        const panel = part(host, "calendarLook")
        tryCompare(panel, "opened", true)
        tryCompare(part(panel, "lookClose"), "activeFocus", true)
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        verify(!host.details.calls.includes("act delete"))
    }

    // --- The panels ---

    function test_a_date_is_typed() {
        const host = make("fillWorkWeek")
        grid(host)
        keyClick(Qt.Key_G, Qt.ControlModifier)
        const panel = part(host, "calendarDatePanel")
        tryCompare(panel, "opened", true)
        tryVerify(() => part(panel, "dateField").activeFocus)
        for (const key of "4 xyz")
            keyClick(key)
        compare(part(panel, "dateUnderstood").text, "No date matches “4 xyz”")
        verify(!part(panel, "dateGo").enabled)
        keyClick(Qt.Key_Return)
        verify(!host.date.calls.includes("go"))
        keyClick(Qt.Key_A, Qt.ControlModifier)
        for (const key of "4 jan")
            keyClick(key)
        compare(part(panel, "dateUnderstood").text, "Monday 4 January 2027")
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        verify(host.date.calls.includes("go"))
        tryCompare(part(host, "calendarHours"), "activeFocus", true)
    }

    function test_the_more_menu_opens_the_panels_data(): var {
        return [{ tag: "more-date", panel: "calendarDatePanel" }, { tag: "more-zone", panel: "calendarZonePanel" }]
    }
    function test_the_more_menu_opens_the_panels(data: var) {
        const host = make("fillWorkWeek")
        mouseClick(part(host, "calendarMoreButton"))
        const menu = part(host, "calendarMoreMenu")
        tryCompare(menu, "opened", true)
        mouseClick(part(menu, data.tag))
        const panel = part(host, data.panel)
        tryCompare(panel, "opened", true)
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
    }

    function test_an_event_goes_to_another_calendar() {
        const host = make("fillWorkWeek")
        grid(host)
        host.calendar.choose(rowOf(host, "Focus time", 4))
        keyClick(Qt.Key_V, Qt.ControlModifier | Qt.ShiftModifier)
        const panel = part(host, "calendarPicker")
        tryCompare(panel, "opened", true)
        tryVerify(() => part(panel, "targetField").activeFocus)
        keyClick(Qt.Key_X)
        compare(part(panel, "targetNone").text, "No calendar matches “x”.")
        keyClick(Qt.Key_Backspace)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        compare(host.target.calls, ["open", "choose Calendar"])
        tryCompare(part(host, "calendarHours"), "activeFocus", true)
    }

    function test_another_time_is_proposed_from_the_look() {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        const look = testCase.look(host, "invitation", "Q1 planning", 3)
        part(look, "action-propose").clicked()
        verify(host.details.calls.includes("act propose"))
        // The look closes first, and then the panel stands at the event.
        host.details.finished()
        host.meetingProposal.startAt("calendar", -1, "")
        const panel = part(host.screen, "calendarProposal")
        tryCompare(panel, "opened", true)
        tryCompare(look, "visible", false)
        compare(panel.name, "Propose a new time")
        compare(part(panel, "proposalSummary").text, "It is Thursday 17 December, 14:00–15:00 now")
        verify(!host.screen.eventAsked)
        tryVerify(() => part(panel, "dayGrid").activeFocus)
        keyClick(Qt.Key_Right)
        compare(part(panel, "proposalAvailability").text, "Conflicts with Platform stand-up")
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        verify(!host.meetingProposal.calls.includes("confirm"))
        tryCompare(part(host, "calendarHours"), "activeFocus", true)
    }

    function test_a_dropped_meeting_is_proposed_where_it_was_dropped() {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        grid(host)
        const panel = part(host.screen, "calendarProposal")
        // A message has it, or the window of an event.
        host.meetingProposal.startAt("", -1, "")
        host.meetingProposal.startAt("event-2", -1, "")
        verify(!panel.visible)
        host.meetingProposal.startAt("calendar", rowOf(host, "Q1 planning", 3), "2026-12-18")
        tryCompare(panel, "opened", true)
        compare(part(panel, "proposalSummary").text, "Friday 18 December, 14:00–15:00")
        // The pieces are made anew when it goes back to its place, and the panel stays.
        host.calendar.fillWorkWeek()
        waitForRendering(host)
        verify(panel.visible)
        tryVerify(() => part(panel, "dayGrid").activeFocus)
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        verify(host.meetingProposal.calls.includes("confirm"))
        // While the calendar isn't on the screen nothing opens over what is.
        host.screen.visible = false
        host.meetingProposal.startAt("calendar", -1, "")
        verify(!panel.visible)
    }

    // Something is dropped with `Enter`, which stays pressed, and the panel opens for it.
    function droppedWithEnter(host: var): var {
        grid(host)
        const row = rowOf(host, "Focus time", 4)
        host.calendar.choose(row)
        host.calendar.nudge("later")
        verify(host.calendar.dragging)
        keyPress(Qt.Key_Return)
        verify(host.calendar.calls.includes("drop"))
        host.meetingProposal.startAt("calendar", row, "2026-12-18")
        const panel = part(host.screen, "calendarProposal")
        tryCompare(panel, "opened", true)
        tryVerify(() => part(panel, "dayGrid").activeFocus)
        verify(host.meetingProposal.ready)
        return panel
    }
    function confirms(host: var): int {
        return host.meetingProposal.calls.filter(call => call === "confirm").length
    }

    function test_the_enter_that_dropped_a_meeting_proposes_nothing() {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        const panel = droppedWithEnter(host)
        // Held for long: an X server may pass its repeats off as presses.
        wait(panel.hold.gap + 20)
        keyPress(Qt.Key_Return)
        keyRelease(Qt.Key_Return)
        keyClick(Qt.Key_Return)
        compare(confirms(host), 0)
        verify(panel.visible)
        // One that is pressed anew.
        wait(panel.hold.gap + 20)
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        compare(confirms(host), 1)
    }

    // `Enter` dropped one's own meeting, and a question took its release. What the user proposes afterwards takes the first press.
    function test_a_later_proposal_takes_the_first_enter_data(): var {
        return [{ tag: "dragged with the pointer" }, { tag: "from the look" }, { tag: "from the page" }, { tag: "from the menu" }]
    }
    function test_a_later_proposal_takes_the_first_enter(data: var) {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        grid(host)
        host.calendar.choose(rowOf(host, "Focus time", 4))
        host.calendar.nudge("later")
        keyPress(Qt.Key_Return)
        verify(host.calendar.calls.includes("drop"))
        testCase.forceActiveFocus()
        keyRelease(Qt.Key_Return)
        verify(host.screen.droppedByEnter && host.screen.enterIsDown)
        switch (data.tag) {
        case "dragged with the pointer": {
            const old = boxOf(host, eventOf(host, "Workshop preparation", 2))
            mousePress(host, old.x + 20, old.y + 12)
            mouseMove(host, old.x + 20, old.y + 30)
            mouseMove(host, old.x + 20, old.y + 60)
            verify(host.calendar.dragging)
            mouseRelease(host, old.x + 20, old.y + 60)
            break
        }
        case "from the look": {
            const panel = look(host, "invitation", "Q1 planning", 3)
            mouseClick(part(panel, "action-propose"))
            verify(host.details.calls.includes("act propose"))
            host.details.finished()
            tryCompare(panel, "visible", false)
            break
        }
        case "from the page": {
            results(host)
            host.details.show("invitationInFull", true)
            const page = part(host.screen, "agendaEvent")
            tryCompare(page, "visible", true)
            waitForRendering(host)
            mouseClick(part(page, "tool-propose"))
            verify(host.details.calls.includes("act propose"))
            break
        }
        case "from the menu":
            part(host.screen, "calendarEventMenu").chosen("propose")
            verify(host.calendar.calls.includes("runMenu propose"))
            break
        }
        verify(!host.screen.droppedByEnter && !host.screen.enterIsDown)
        host.meetingProposal.startAt("calendar", -1, "2026-12-21")
        const panel = part(host.screen, "calendarProposal")
        tryCompare(panel, "opened", true)
        tryVerify(() => part(panel, "dayGrid").activeFocus)
        keyClick(Qt.Key_Return)
        compare(confirms(host), 1)
        tryCompare(panel, "visible", false)
    }

    function test_an_enter_right_after_the_drop_proposes_nothing() {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        const panel = droppedWithEnter(host)
        wait(panel.hold.gap + 20)
        keyRelease(Qt.Key_Return)
        keyClick(Qt.Key_Return)
        compare(confirms(host), 0)
        // Nor does it by the other ways there are.
        part(panel, "proposalConfirm").clicked()
        part(panel, "proposalNote").accepted()
        compare(confirms(host), 0)
        wait(panel.hold.gap + 20)
        keyClick(Qt.Key_Return)
        compare(confirms(host), 1)
        tryCompare(panel, "visible", false)
        // Opened by its button afterwards, the first one counts.
        host.meetingProposal.startAt("calendar", -1, "2026-12-21")
        tryCompare(panel, "opened", true)
        tryVerify(() => part(panel, "dayGrid").activeFocus)
        keyClick(Qt.Key_Return)
        compare(confirms(host), 1, "the stand-in counts anew")
        tryCompare(panel, "visible", false)
    }

    function test_another_time_is_proposed_beside_the_results() {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        results(host)
        host.details.show("invitationInFull", true)
        const page = part(host.screen, "agendaEvent")
        tryCompare(page, "visible", true)
        waitForRendering(host)
        host.details.calls = []
        mouseClick(part(page, "tool-propose"))
        compare(host.details.calls, ["act propose"])
        host.meetingProposal.startAt("calendar", -1, "")
        const panel = part(host.screen, "calendarProposal")
        tryCompare(panel, "opened", true)
        verify(host.screen.eventAsked)
        tryVerify(() => part(panel, "dayGrid").activeFocus)
        keyClick(Qt.Key_Right)
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        verify(host.meetingProposal.calls.includes("confirm"))
    }

    // --- Dragging, and its keys ---

    function last(host: var): string {
        return host.calendar.calls[host.calendar.calls.length - 1]
    }

    function test_an_event_is_dragged() {
        const host = make("fillWorkWeek")
        const row = rowOf(host, "Workshop preparation", 2)
        const event = eventOf(host, "Workshop preparation", 2)
        const old = boxOf(host, event)
        const day = part(host, "calendarDay3")
        mousePress(host, old.x + 20, old.y + 12)
        // Less than a drag is a press.
        mouseMove(host, old.x + 21, old.y + 13)
        verify(!host.calendar.dragging)
        mouseMove(host, old.x + 20, old.y + 30)
        verify(host.calendar.dragging)
        mouseMove(host, boxOf(host, day).x + 30, old.y + 12 - 96)
        verify(host.calendar.dragging)
        compare(host.calendar.get(row).held, "lifted")
        compare(event.opacity < 1 || event.parent.opacity < 1, true)
        const label = part(host, "calendarDragLabel")
        verify(label.visible)
        compare(part(label, "dragDay").text, "Thu 17 December,")
        compare(part(label, "dragTime").text, "12:00–13:30")
        // It is as strong as other words.
        compare(part(label, "dragTime").color, Theme.text)
        mouseRelease(host, boxOf(host, day).x + 30, old.y + 12 - 96)
        compare(last(host), "drop")
        verify(!label.visible)
        compare(host.calendar.get(row).day, 3)
        compare(host.calendar.get(row).from, 720)
    }

    function test_escape_puts_a_drag_back() {
        const host = make("fillWorkWeek")
        grid(host)
        const row = rowOf(host, "Focus time", 4)
        const old = boxOf(host, eventOf(host, "Focus time", 4))
        mousePress(host, old.x + 20, old.y + 12)
        mouseMove(host, old.x + 20, old.y + 40)
        mouseMove(host, old.x + 20, old.y + 60)
        verify(host.calendar.dragging)
        keyClick(Qt.Key_Escape)
        verify(!host.calendar.dragging)
        verify(!part(host, "calendarDragLabel").visible)
        mouseMove(host, old.x + 20, old.y + 100)
        mouseRelease(host, old.x + 20, old.y + 100)
        verify(!host.calendar.calls.includes("drop"))
        compare(host.calendar.get(row).from, 540)
    }

    function test_the_lower_edge_changes_the_end() {
        const host = make("fillWorkWeek")
        const row = rowOf(host, "Workshop preparation", 2)
        const old = boxOf(host, eventOf(host, "Workshop preparation", 2))
        mousePress(host, old.x + 40, old.y + old.height - 2)
        mouseMove(host, old.x + 40, old.y + old.height + 12)
        keyPress(Qt.Key_Shift)
        mouseMove(host, old.x + 40, old.y + old.height + 22, -1, Qt.LeftButton, Qt.ShiftModifier)
        keyRelease(Qt.Key_Shift)
        mouseRelease(host, old.x + 40, old.y + old.height + 22)
        verify(host.calendar.calls.some(call => call.startsWith("grab " + row) && call.endsWith("true")))
        verify(host.calendar.calls.some(call => call.startsWith("dragTo") && call.endsWith("true")))
        compare(host.calendar.get(row).from, 840)
        verify(host.calendar.get(row).until > 930)
    }

    function test_what_cannot_move_stays() {
        const host = make("fillWorkWeek")
        const row = rowOf(host, "Focus time", 4)
        host.calendar.setProperty(row, "movable", "")
        const old = boxOf(host, eventOf(host, "Focus time", 4))
        mousePress(host, old.x + 20, old.y + 12)
        mouseMove(host, old.x + 20, old.y + 40)
        mouseMove(host, old.x + 20, old.y + 60)
        verify(!host.calendar.dragging)
        mouseRelease(host, old.x + 20, old.y + 60)
        verify(!host.calendar.calls.includes("drop"))
    }

    function test_a_calendar_takes_an_event_data(): var {
        return [{ tag: "takes it", row: 2, call: "dropOnCalendar Team events", words: "Move to Team events" },
                { tag: "can only be read", row: 4, call: "putBack", words: "" }, { tag: "an account", row: 0, call: "putBack", words: "" }]
    }
    function test_a_calendar_takes_an_event(data: var) {
        const host = whole("fillWorkWeek")
        const old = boxOf(host, eventOf(host, "Focus time", 4))
        const to = boxOf(host, part(part(host.pane, "calendarRow" + data.row), "calendarRowBody"))
        mousePress(host, old.x + 20, old.y + 12)
        mouseMove(host, old.x + 20, old.y + 40)
        mouseMove(host, to.x + 60, to.y + 10)
        compare(part(host, "dragOnto").visible, data.words.length > 0)
        compare(host.pane.dropRow, data.words.length > 0 ? data.row : -1)
        if (data.words.length > 0)
            compare(part(host, "dragOnto").text, data.words)
        mouseRelease(host, to.x + 60, to.y + 10)
        compare(last(host), data.call)
        compare(host.pane.dropRow, -1)
    }

    function test_what_is_held_is_never_left_behind() {
        for (const fill of ["fillWorkWeek", "fillMonth"]) {
            const host = make(fill)
            const view = host.screen.view
            view.forceActiveFocus(Qt.TabFocusReason)
            const hold = () => {
                host.calendar.choose(0)
                keyClick(Qt.Key_Right, Qt.ControlModifier | Qt.ShiftModifier)
                verify(host.calendar.dragging)
                host.calendar.calls = []
            }
            // Tab waits like every other key, and the keys that end it still do.
            hold()
            keyClick(Qt.Key_Tab)
            keyClick(Qt.Key_Backtab, Qt.ShiftModifier)
            verify(view.activeFocus && host.calendar.dragging)
            keyClick(Qt.Key_Escape)
            verify(!host.calendar.dragging)
            compare(host.calendar.calls, ["putBack"])
            hold()
            keyClick(Qt.Key_Tab)
            keyClick(Qt.Key_Return)
            compare(host.calendar.calls, ["drop"])
            // The keyboard goes elsewhere in another way: it goes back.
            hold()
            part(host, "calendarToday").forceActiveFocus(Qt.OtherFocusReason)
            verify(!host.calendar.dragging)
            compare(host.calendar.calls, ["putBack"])
            // With nothing held, Tab goes on.
            view.forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Tab)
            verify(!view.activeFocus)
        }
    }

    function test_the_keys_for_something_new() {
        const host = make("fillWorkWeek")
        grid(host).forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_N, Qt.ControlModifier)
        keyClick(Qt.Key_Q, Qt.ControlModifier | Qt.ShiftModifier)
        compare(host.asked, ["new", "new meeting"])
    }

    function test_the_keys_move_an_event() {
        const host = make("fillWorkWeek")
        grid(host)
        const row = rowOf(host, "Focus time", 4)
        host.calendar.choose(row)
        host.calendar.calls = []
        for (const key of [Qt.Key_Down, Qt.Key_Up, Qt.Key_Left, Qt.Key_Right, Qt.Key_Left])
            keyClick(key, Qt.ControlModifier | Qt.ShiftModifier)
        keyClick(Qt.Key_Down, Qt.ShiftModifier)
        // The rest waits while something is held.
        for (const key of [Qt.Key_Delete, Qt.Key_F2, Qt.Key_A, Qt.Key_Down])
            keyClick(key)
        compare(host.calendar.calls, ["nudge later", "nudge earlier", "nudge day-before", "nudge day-after", "nudge day-before", "stretch 1"])
        keyClick(Qt.Key_Return)
        compare(last(host), "drop")
        compare(host.calendar.get(row).day, 3)
        keyClick(Qt.Key_Down, Qt.ControlModifier | Qt.ShiftModifier)
        keyClick(Qt.Key_Escape)
        compare(last(host), "putBack")
        compare(host.calendar.get(row).from, 540)
    }

    function test_a_month_keeps_the_time_of_a_drag() {
        const host = make("fillMonth")
        let row = 0
        while (host.calendar.get(row).title !== "Climbing")
            ++row
        const old = boxOf(host, part(host, "calendarEvent" + row))
        const time = host.calendar.get(row).timeText
        mousePress(host, old.x + 20, old.y + 8)
        mouseMove(host, old.x + 20, old.y + 26)
        mouseMove(host, old.x + 20 + host.width / 7, old.y + 8)
        compare(part(host, "dragTime").text, "")
        verify(!part(host, "dragDay").text.endsWith(","))
        mouseRelease(host, old.x + 20 + host.width / 7, old.y + 8)
        compare(last(host), "drop")
        compare(host.calendar.get(row).timeText, time)
    }

    function test_the_keyboard_stays_when_an_event_goes() {
        for (const fill of ["fillWorkWeek", "fillMonth"]) {
            const host = make(fill)
            const view = grid(host)
            host.calendar.remove(host.calendar.count - 1)
            host.calendar.remove(3)
            wait(0)
            verify(view.activeFocus, fill)
        }
    }

    // --- F2, Delete, the menus ---

    function test_a_title_is_typed_in_place() {
        const host = make("fillWorkWeek")
        const view = grid(host)
        const row = rowOf(host, "Hiring: next steps", 1)
        host.calendar.choose(row)
        keyClick(Qt.Key_F2)
        const input = part(host, "renameInput")
        tryCompare(input, "activeFocus", true)
        compare(input.selectedText, "Hiring: next steps")
        keyClick(Qt.Key_Delete)
        keyClick(Qt.Key_Return)
        compare(part(host, "renameProblemText").text, "Give the event a title.")
        verify(input.activeFocus)
        for (const key of "Hiring")
            keyClick(key)
        keyClick(Qt.Key_Return)
        compare(host.calendar.get(row).title, "Hiring")
        tryCompare(view, "activeFocus", true)
        keyClick(Qt.Key_F2)
        tryVerify(() => findChild(host, "renameInput")?.activeFocus)
        keyClick(Qt.Key_X)
        keyClick(Qt.Key_Escape)
        compare(last(host), "cancelTitle")
        compare(host.calendar.get(row).title, "Hiring")
        tryCompare(view, "activeFocus", true)
        verify(!host.calendar.calls.some(call => call.startsWith("deleteChosen") || call.startsWith("typeTitle")))
    }

    function test_delete_and_the_menu_belong_to_the_chosen_event() {
        const host = make("fillWorkWeek")
        const view = grid(host)
        const row = rowOf(host, "Focus time", 4)
        host.calendar.choose(row)
        keyClick(Qt.Key_Delete)
        compare(last(host), "deleteChosen")
        const menu = part(host, "calendarEventMenu")
        for (const [key, modifier] of [[Qt.Key_F10, Qt.ShiftModifier], [Qt.Key_Menu, Qt.NoModifier]]) {
            keyClick(key, modifier)
            tryCompare(menu, "opened", true)
            compare(last(host), "openMenu " + row)
            keyClick(Qt.Key_Escape)
            tryCompare(menu, "visible", false)
            tryCompare(view, "activeFocus", true)
        }
        mouseClick(eventOf(host, "Q1 planning", 3), 20, 10, Qt.RightButton)
        tryCompare(menu, "opened", true)
        compare(last(host), "openMenu " + rowOf(host, "Q1 planning", 3))
        mouseClick(part(menu, "menu-rename"))
        tryCompare(menu, "visible", false)
        compare(last(host), "runMenu rename")
        host.calendar.chooseFree(2, 780, 810)
        keyClick(Qt.Key_F10, Qt.ShiftModifier)
        tryCompare(menu, "opened", true)
        compare(last(host), "openMenu -1")
        verify(findChild(menu, "menu-new"))
        keyClick(Qt.Key_Escape)
        tryCompare(menu, "visible", false)
        // Without an event there is nothing to delete.
        host.calendar.calls = []
        keyClick(Qt.Key_Delete)
        keyClick(Qt.Key_F2)
        compare(host.calendar.calls, [])
    }

    // --- The agenda beside its event ---

    // As the calendar's fifth view has it: every event with its calendar's sign.
    function sign(agenda: var) {
        for (let row = 0; row < agenda.count; ++row) {
            if (!["event", "all-day"].includes(agenda.get(row).kind))
                continue
            const own = agenda.get(row).title.startsWith("One to one")
            agenda.setProperty(row, "shape", own ? "hexagon" : "square")
            agenda.setProperty(row, "colour", own ? "orange" : "blue")
        }
    }
    function agenda(narrow: bool): var {
        const host = make("fillWorkWeek", { width: narrow ? 500 : 990, height: 740 })
        host.screen.narrow = narrow
        host.agenda.fill()
        sign(host.agenda)
        host.calendar.view = "agenda"
        host.details.show("standUp", true)
        host.agenda.selectRow(4)
        waitForRendering(host)
        return host
    }

    function test_the_agenda_has_the_signs_of_its_calendars() {
        const host = agenda(false)
        const list = host.screen.eventPane.parent
        const bars = [], marks = []
        const walk = (item) => {
            if (item.objectName === "agendaBarEdge" && item.visible)
                bars.push(item)
            if (item.objectName === "agendaSign" && item.visible)
                marks.push(item)
            for (const child of item.children)
                walk(child)
        }
        walk(list)
        verify(bars.length > 0)
        verify(marks.length > bars.length)
    }

    function test_the_event_stands_beside_the_agenda() {
        const host = agenda(false)
        const event = part(host, "agendaEvent")
        verify(event.visible)
        verify(!part(event, "eventBack").visible)
        compare(part(event, "eventPageTitle").text, host.details.title)
        verify(host.screen.eventPane.x >= Theme.listPaneWidth)
        host.screen.focusBody(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => event.activeFocus)
    }

    function test_the_event_takes_the_narrow_agenda_s_place() {
        const host = agenda(true)
        const event = part(host, "agendaEvent")
        verify(!event.visible)
        host.screen.focusBody(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryVerify(() => event.visible && event.activeFocus)
        const back = part(event, "eventBack")
        compare(back.Accessible.name, "Back to Agenda")
        compare(part(event, "placeName").text, "Agenda")
        // Its buttons begin after the name.
        const first = part(event, "eventToolbar").stop
        verify(first.mapToItem(event, 0, 0).x >= back.x + back.width)
        mouseClick(back)
        tryCompare(event, "visible", false)
        verify(host.screen.body.visible && host.screen.body.activeFocus)
        // Another view, and the agenda begins with its list again.
        keyClick(Qt.Key_Return)
        tryVerify(() => event.visible)
        host.calendar.view = "month"
        verify(!host.screen.canGoBack)
        host.calendar.view = "agenda"
        verify(!event.visible && host.screen.list.visible)
    }

    function test_a_click_opens_the_event_in_a_narrow_window() {
        const host = agenda(true)
        const list = findChild(host.screen, "agendaControl").contentItem
        list.forceLayout()
        mouseClick(list.itemAtIndex(4))
        tryVerify(() => part(host, "agendaEvent").visible)
        // With room for both again, both are there.
        host.width = 990
        host.screen.narrow = false
        verify(host.screen.list.visible && part(host, "agendaEvent").visible && !host.screen.canGoBack)
    }

    // --- Getting narrow and wide while something is open (§3.44) ---

    function resize(host: var, width: int) {
        host.width = width
        host.screen.narrow = width < 740
        waitForRendering(host)
        wait(20)
    }

    function test_what_is_open_over_the_agenda_stays_in_every_width_data(): var {
        return [{ tag: "event, pointer", onEvent: true, byKeys: false }, { tag: "event, keys", onEvent: true, byKeys: true },
                { tag: "agenda", onEvent: false, byKeys: true }, { tag: "bar", onEvent: true, byKeys: true, bar: true }]
    }
    function test_what_is_open_over_the_agenda_stays_in_every_width(data: var) {
        const host = agenda(false)
        const event = part(host, "agendaEvent")
        const button = data.bar || !data.onEvent ? part(host, "calendarMoreButton") : part(event, "tool-more")
        const menu = part(host.screen, data.bar || !data.onEvent ? "calendarMoreMenu" : "calendarEventMenu")
        host.screen.focusBody(Qt.TabFocusReason)
        if (data.onEvent && data.byKeys)
            host.screen.eventPane.focusPage(Qt.TabFocusReason)
        if (data.byKeys) {
            button.forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Space)
        } else {
            mouseClick(button)
        }
        tryVerify(() => menu.opened)
        const at = testCase.Window.window.activeFocusItem
        for (const width of [500, 990, 500]) {
            resize(host, width)
            verify(menu.engaged && testCase.Window.window.activeFocusItem === at, width)
            compare(event.visible, width > 740 || data.onEvent)
            compare(host.screen.list.visible, width > 740 || !data.onEvent)
        }
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menu.visible)
        verify(testCase.Window.window.activeFocusItem.visible)
        compare(event.visible, data.onEvent)
    }

    // The views have a button of their own in a narrow window.
    function test_the_views_keep_the_keyboard_and_their_menu() {
        const host = make("fillWorkWeek", { width: 990, height: 740 })
        const group = part(host, "calendarViews"), button = part(host, "calendarViewButton")
        group.forceActiveFocus(Qt.TabFocusReason)
        resize(host, 500)
        verify(button.activeFocus)
        keyClick(Qt.Key_Space)
        const menu = part(host.screen, "calendarViewMenu")
        tryVerify(() => menu.opened)
        const at = testCase.Window.window.activeFocusItem
        resize(host, 990)
        verify(menu.engaged && testCase.Window.window.activeFocusItem === at)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !menu.visible)
        resize(host, 500)
        button.forceActiveFocus(Qt.TabFocusReason)
        resize(host, 990)
        verify(group.activeFocus && testCase.Window.window.activeFocusItem.visible)
    }

    // The "+2" it was opened at has another place, or there is room for all of them now.
    function test_the_list_of_a_day_stays_when_its_place_is_gone() {
        const host = make("fillMonth", { width: 990, height: 740 })
        let row = 0
        while (host.calendar.get(row).piece !== "more")
            ++row
        host.day.fill()
        host.screen.focusBody(Qt.TabFocusReason)
        host.calendar.dayListRequested(row)
        const list = part(host.screen, "calendarDayList")
        tryVerify(() => list.opened)
        const at = testCase.Window.window.activeFocusItem
        host.calendar.remove(row)
        resize(host, 500)
        verify(list.engaged && testCase.Window.window.activeFocusItem === at)
        keyClick(Qt.Key_Escape)
        tryVerify(() => !list.visible)
        verify(testCase.Window.window.activeFocusItem.visible)
    }

    // --- A contrast theme of Windows ---

    // Without their colours events are told apart by their shape, and what they mean by their frame.
    function test_a_contrast_theme_has_only_the_system_s_colours() {
        Session.contrastTheme = true
        const host = make("fillWorkWeek")
        const own = [Session.contrastWindow, Session.contrastWindowText, Session.contrastHighlight, Session.contrastHighlightText]
        const isOwn = (colour) => colour.a === 0 || own.some(one => Qt.colorEqual(one, colour))
        const form = (event) => {
            const ground = part(event, "eventGround")
            return [ground.border.width, findChild(event, "eventStripes") !== null, findChild(event, "eventDashes") !== null,
                    part(event, "eventTitle").font.strikeout, part(event, "eventMark").glyph].join()
        }
        const forms = {}
        for (let row = 0; row < host.calendar.count; ++row) {
            const item = host.calendar.get(row)
            if (item.piece !== "block")
                continue
            const event = eventOf(host, item.title, item.day)
            const ground = part(event, "eventGround")
            verify(isOwn(ground.color) && isOwn(ground.border.color), item.title)
            verify(isOwn(part(event, "eventTitle").color) && isOwn(part(event, "eventMark").color), item.title)
            const kind = item.meaning === "elsewhere" ? "free" : item.meaning === "away" ? "busy" : item.meaning
            const key = kind + " " + item.shape
            verify(forms[key] === undefined || forms[key] === form(event), key)
            forms[key] = form(event)
        }
        verify(Object.keys(forms).length > 3)
        compare(new Set(Object.values(forms)).size, Object.keys(forms).length)
        // The chosen one is Highlight, and all on it HighlightText.
        const row = rowOf(host, "Focus time", 4)
        host.calendar.choose(row)
        const event = eventOf(host, "Focus time", 4)
        verify(Qt.colorEqual(part(event, "eventGround").color, Session.contrastHighlight))
        for (const name of ["eventTitle", "eventMark", "eventBar"])
            verify(Qt.colorEqual(part(event, name).color, Session.contrastHighlightText), name)
    }

    // What is said by a ground or an overlay otherwise.
    function test_a_contrast_theme_shows_the_work_hours_and_the_keyboard() {
        const host = make("fillWorkWeek")
        const edge = part(host.screen, "workHoursEdge1")
        verify(!edge.visible)
        Session.contrastTheme = true
        verify(edge.visible)
        verify(Qt.colorEqual(edge.color, Session.contrastWindowText))
        const hours = part(host.screen, "workHours1")
        compare(edge.height, hours.height)
        compare(edge.width, Theme.contrastFrame)
        const swatches = createTemporaryObject(swatchesComponent, testCase)
        compare(swatches.background.border.width, 0)
        swatches.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => swatches.visualFocus)
        compare(swatches.background.border.width, Theme.borderWidth)
        verify(Qt.colorEqual(swatches.background.border.color, Session.contrastWindowText))
    }

    // --- What a new event and a question open at ---

    function test_a_new_event_has_a_panel() {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        const view = grid(host)
        const row = rowOf(host, "Focus time", 4)
        host.calendar.quickRequested(row)
        const panel = part(host, "calendarQuick")
        tryCompare(panel, "opened", true)
        const place = boxOf(host, eventOf(host, "Focus time", 4))
        verify(panel.x + panel.width <= place.x)
        const title = part(panel, "quickTitle")
        verify(title.activeFocus)
        for (const key of "Lunch with Sam fri 12:30-13:15")
            keyClick(key)
        compare(part(panel, "quickWhen").text, "Friday 18 December, 12:30–13:15")
        verify(part(panel, "quickRead").visible)
        keyClick(Qt.Key_Return)
        tryCompare(panel, "visible", false)
        // Saved, not thrown away.
        compare(host.quick.calls, ["save Lunch with Sam fri 12:30-13:15"])
        tryCompare(view, "activeFocus", true)
    }

    function test_a_new_event_can_be_left_or_goes_on() {
        const host = make("fillWorkWeek", { width: 1240, height: 740 })
        grid(host)
        const panel = part(host, "calendarQuick")
        host.calendar.quickRequested(rowOf(host, "Focus time", 4))
        tryCompare(panel, "opened", true)
        keyClick(Qt.Key_Escape)
        tryCompare(panel, "visible", false)
        compare(host.quick.calls, ["close"])
        host.quick.calls = []
        host.calendar.quickRequested(rowOf(host, "Focus time", 4))
        tryCompare(panel, "opened", true)
        keyClick(Qt.Key_Q, Qt.ControlModifier | Qt.ShiftModifier)
        tryCompare(panel, "visible", false)
        compare(host.quick.calls, ["moreOptions"])
        host.quick.calls = []
        host.quick.canSave = false
        host.calendar.quickRequested(rowOf(host, "Focus time", 4))
        tryCompare(panel, "opened", true)
        verify(!part(panel, "quickSave").enabled)
        keyClick(Qt.Key_Tab)
        compare(part(panel, "quickCalendar").activeFocus, true)
        keyClick(Qt.Key_Space)
        tryVerify(() => part(panel, "menu-1").visible)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(part(panel, "quickCalendar"), "text", "Personal · Calendar")
        compare(part(panel, "quickCalendar").Accessible.name, "Calendar: Personal · Calendar")
    }

    function test_which_ones_is_asked_at_the_event() {
        const host = make("fillWorkWeek")
        const view = grid(host)
        host.question.row = rowOf(host, "Design review", 1)
        host.question.show("moved")
        const menu = part(host, "calendarWhich")
        tryCompare(menu, "opened", true)
        compare(menu.parent, eventOf(host, "Design review", 1).parent)
        compare(menu.width, Theme.seriesMenuDragWidth)
        compare(part(menu, "menu-one").Accessible.name, "Only this one, Wednesday 16 December")
        verify(part(menu, "menu-one").activeFocus)
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(menu, "visible", false)
        compare(host.question.calls, ["choose later"])
        tryCompare(view, "activeFocus", true)
        host.question.calls = []
        host.question.show("which")
        tryCompare(menu, "opened", true)
        compare(menu.width, Theme.seriesMenuWidth)
        keyClick(Qt.Key_Escape)
        tryCompare(menu, "visible", false)
        compare(host.question.calls, ["back"])
    }

    // §3.30, Search: the results stand in the agenda's list, over any view.
    function results(host: var): var {
        host.search.find()
        const list = part(host, "calendarSearch")
        tryCompare(list, "visible", true)
        waitForRendering(host)
        host.search.calls = []
        return list
    }

    function test_the_results_of_a_search() {
        const host = make("fillWorkWeek")
        const list = results(host)
        verify(!grid(host).visible)
        compare(part(list, "calendarResultsTitle").text, "Results for “planning”")
        compare(part(list, "calendarResultsCount").text, "4")
        compare(list.width, part(host, "agendaLine").x)
        const rows = part(list, "calendarResults")
        // What was found has no day of its own: nothing is asked for it.
        compare(part(rows, "agendaDate").text, "")
        const coming = part(rows, "agendaRow0")
        compare(coming.kind, "part")
        compare(coming.Accessible.role, Accessible.Heading)
        compare(coming.Accessible.name, "Coming up")
        const found = part(part(rows, "agendaRow2"), "agendaFound")
        verify(found.visible)
        compare(found.marks, "0+8")
        verify(!part(part(rows, "agendaRow2"), "agendaTitle").visible)
        compare(part(rows, "agendaFoot").text, "Searched one year back and ahead, in every calendar that is on.")
        host.search.close()
        tryCompare(list, "visible", false)
        verify(grid(host).visible)
    }

    function test_the_keys_in_the_results() {
        const host = make("fillWorkWeek")
        const list = results(host)
        host.screen.focusBody(Qt.TabFocusReason)
        const control = part(list, "agendaControl")
        tryCompare(control, "activeFocus", true)
        keyClick(Qt.Key_Down)
        compare(host.search.currentRow, 2)
        // Headings of a part and of a day are passed over.
        keyClick(Qt.Key_Down)
        compare(host.search.currentRow, 4)
        keyClick(Qt.Key_End)
        compare(host.search.currentRow, 8)
        keyClick(Qt.Key_Home)
        compare(host.asked, [])
        keyClick(Qt.Key_Up)
        compare(host.asked, ["box"])
        compare(host.search.currentRow, 2)
        keyClick(Qt.Key_Escape)
        verify(host.search.calls.includes("close"))
        tryCompare(grid(host), "activeFocus", true)
    }

    function test_the_filters_of_the_results() {
        const host = make("fillWorkWeek")
        const list = results(host)
        const chip = part(list, "filter-calendar")
        const menu = part(list, "filterMenu")
        chip.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(menu, "opened", true)
        compare(host.search.calls, ["openFilter calendar"])
        keyClick(Qt.Key_Down)
        keyClick(Qt.Key_Return)
        tryCompare(menu, "visible", false)
        compare(host.search.calls, ["openFilter calendar", "chooseFilter calendar 1"])
        compare(chip.text, "Team events")
        verify(chip.active)
        keyClick(Qt.Key_Right)
        verify(part(list, "filter-date").activeFocus)
        mouseClick(chip)
        compare(host.search.filtersSet, [])
        host.search.choices.calendar[0] = []
        mouseClick(chip)
        tryCompare(menu, "opened", true)
        compare(part(menu.contentItem, "filterNothing").text, "No calendar")
        menu.close()
        tryCompare(menu, "visible", false)
    }

    function test_nothing_found() {
        const host = make("fillWorkWeek")
        host.search.findNothing()
        const list = part(host, "calendarSearch")
        tryCompare(list, "visible", true)
        verify(!part(list, "calendarResultsCount").visible || part(list, "calendarResultsCount").text === "")
        host.screen.focusBody(Qt.TabFocusReason)
        keyClick(Qt.Key_Escape)
        tryCompare(grid(host), "visible", true)
    }

    function test_the_results_in_a_narrow_window() {
        const host = make("fillWorkWeek", { width: 500, height: 740 })
        const list = results(host)
        compare(list.width, 500)
        host.screen.focusBody(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        host.details.show("standUp", true)
        keyClick(Qt.Key_Return)
        tryCompare(list, "visible", false)
        verify(host.screen.canGoBack)
        compare(part(host.screen.eventPane.item, "eventBack").Accessible.name, "Back to the results")
        // Another search begins with its list.
        host.search.close()
        host.search.find()
        tryCompare(list, "visible", true)
    }

    // Another search has another list: the event of the one before goes.
    function test_another_search_begins_with_its_list() {
        const host = make("fillWorkWeek", { width: 500, height: 740 })
        const list = results(host)
        host.screen.focusBody(Qt.TabFocusReason)
        keyClick(Qt.Key_Down)
        host.details.show("standUp", true)
        keyClick(Qt.Key_Return)
        tryVerify(() => host.screen.canGoBack)
        host.search.revealRequested(0)
        verify(!host.screen.canGoBack)
        verify(list.visible)
    }

    // The days ahead can be chosen too, unlike among mail.
    function test_events_between_two_dates() {
        const host = make("fillWorkWeek")
        const list = results(host)
        const menu = part(list, "filterMenu")
        const panel = part(list, "calendarFilters").datesPanel
        part(list, "filter-date").forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(menu, "opened", true)
        mouseClick(part(menu.contentItem, "betweenDates"))
        tryCompare(panel, "opened", true)
        compare(host.searchDates.calls, ["openForEvents"])
        mouseClick(part(panel.contentItem, "day-2026-12-22"))
        mouseClick(part(panel.contentItem, "day-2026-12-18"))
        compare(host.searchDates.firstText, "From 18 Dec")
        compare(host.searchDates.lastText, "To 22 Dec")
        mouseClick(part(panel.contentItem, "pickerAct"))
        tryCompare(panel, "visible", false)
    }
}
