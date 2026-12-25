import QtQml.Models

// A stand-in for the core's `CalendarView` in the QML tests: the week of Tuesday 15 December 2026 at 09:48, as on the board, with
// made-up events. The real object is written with the calendar's hub; what it needs is in the plan for both of them.
ListModel {
    id: model

    property string state: "loading"
    property string pageTitle
    property string pageNote
    property string pageAction
    property string view: "work-week"
    property string titleText: "14–18 December 2026"
    property string weekText: "Week 51"
    property var days: []
    property var weeks: []
    property var hours: []
    property var secondHours: []
    property string zoneHere
    property string zoneThere
    property int workFrom: 480
    property int workUntil: 1020
    property int hourHeight: 48
    property bool canGrow: true
    property bool canShrink: false
    property bool weekNumbers: true
    property int lanes: 0
    property int nowDay: -1
    property int nowMinute: 588
    property string nowText: "09:48"
    property string emptyText
    property int currentRow: -1
    property int cursorDay: -1
    property int cursorFrom: 0
    property int cursorUntil: 0
    property string cursorSpoken
    property string widestTime: "00:00"
    property bool marks: false
    property bool dragging: false
    property string dragDayText
    property string dragTimeText
    property int editRow: -1
    property string editText
    property string editProblem
    property var menu: []
    property var bars: []

    function signInBar() {
        bars = [{ id: "sign-in-work", icon: "warning", text: "Sign in again to keep the calendars of Work up to date. This is as of 08:30.",
                  actions: [{ id: "sign-in", text: "Sign in", kind: "secondary" }] }]
    }
    function seriesBars() {
        bars = [{ id: "often", icon: "info", text: "3 series aren't shown in full, because they repeat very often.",
                  actions: [{ id: "which", text: "Show which", kind: "secondary", opens: true }] },
                { id: "split", icon: "warning", text: "“Design review” was changed by somebody else while the series was split.",
                  actions: [{ id: "what", text: "Show what", kind: "secondary" }, { id: "dismiss", text: "Dismiss", kind: "link" }] }]
    }
    function barActed(bar: string, action: string) {
        record("barActed " + bar + " " + action)
        if (action === "which")
            menu = ["Backup check", "Water the plants", "Ping"].map((text, at) => ({ command: "series-" + at, text: text, keys: "", destructive: false, group: "1" }))
        else if (action !== "what")
            bars = bars.filter(one => one.id !== bar)
    }

    property var calls: []

    signal keyMoved()
    signal revealRequested(int minute, bool atThird)
    signal announcement(string text)
    signal dayListRequested(int row)
    signal lookRequested(int row)
    signal targetRequested()
    signal accountWanted()
    signal quickRequested(int row)

    function record(call: string) {
        calls = calls.concat([call])
    }

    function setShown(shown: bool) { record("setShown " + shown) }
    function setRoom(days: int, columns: int, lines: int, narrow: bool) {
        record(["setRoom", days, columns, lines, narrow].join(" "))
    }
    function showView(view: string) { record("showView " + view) }
    function go(step: int) { record("go " + step) }
    function goBy(what: string, step: int) { record("goBy " + what + " " + step) }
    function goToday() { record("goToday") }
    function tallerHours(step: int) { record("tallerHours " + step) }
    function setWeekNumbers(on: bool) { record("setWeekNumbers " + on) }
    function move(direction: string, screen: int) { record("move " + direction) }
    function stretch(step: int) { record("stretch " + step) }
    function open(row: int) {
        record("open " + row)
        if (["block", "bar", "line"].includes(pieceAt(row)))
            lookRequested(row)
    }
    function openWindow(row: int) { record("openWindow " + row) }
    function openChosen() { record("openChosen") }
    function pressTime(day: int, minute: int) { record("pressTime " + day + " " + minute) }
    function pullTime(day: int, minute: int) { record("pullTime " + day + " " + minute) }
    function releaseTime() { record("releaseTime") }
    function letGoTime() { record("letGoTime") }
    function pressDay(day: int) { record("pressDay " + day) }
    function openDay(day: int) { record("openDay " + day) }
    function newEvent() { record("newEvent") }
    function newMeeting() { record("newMeeting") }
    function typeTitle(text: string): bool {
        const begins = /^[A-Za-z0-9]$/.test(text)
        if (begins)
            record("typeTitle " + text)
        return begins
    }
    function pageActed() { record("pageActed") }
    function chooseDay(day: int) {
        record("chooseDay " + day)
        cursorDay = day
    }
    function rename() {
        record("rename")
        editText = get(currentRow).title
        editProblem = ""
        editRow = currentRow
    }
    function acceptTitle(text: string) {
        record("acceptTitle " + text)
        editProblem = text.length === 0 ? "Give the event a title." : ""
        if (editProblem.length === 0) {
            setProperty(editRow, "title", text)
            editRow = -1
        }
    }
    function cancelTitle() {
        record("cancelTitle")
        editProblem = ""
        editRow = -1
    }
    function deleteChosen() { record("deleteChosen") }
    function moveToCalendar() {
        record("moveToCalendar")
        targetRequested()
    }
    function openMenu(row: int) {
        record("openMenu " + row)
        const line = (command, text, group, changes) => Object.assign({
            command: command, text: text, keys: "", icon: "", destructive: false, group: group, available: true
        }, changes)
        menu = row < 0 ? [line("new", "New event", "1", { keys: "Ctrl+N" }), line("new-meeting", "New meeting", "1", { keys: "Ctrl+Shift+Q" })]
             : [line("open", "Open", "1", { keys: "Ctrl+O" }), line("edit", "Edit", "1"), line("rename", "Rename", "1", { keys: "F2" }),
                line("move", "Move to a calendar…", "2", { keys: "Ctrl+Shift+V" }), line("delete", "Delete", "3", { keys: "Del", destructive: true })]
    }
    function runMenu(id: string) { record("runMenu " + id) }

    // --- Dragging: as the core does it, without its rules ---

    property int heldRow: -1
    property int grabbedAt: 0
    property bool heldEnd: false

    function grab(row: int, day: int, minute: int, atEnd: bool) {
        record(["grab", row, day, minute, atEnd].join(" "))
        lift(row, atEnd)
        grabbedAt = minute
    }
    function lift(row: int, atEnd: bool) {
        const old = get(row)
        if (old.movable.length === 0)
            return
        heldRow = row
        heldEnd = atEnd
        setProperty(row, "held", "lifted")
        const copy = {}
        for (const role of Object.keys(item({})))
            copy[role] = old[role]
        append(Object.assign(copy, { held: "new", column: 0, columns: 1, wide: 1, crowded: false, current: false }))
        dragging = true
        say()
    }
    function dragTo(day: int, minute: int, fine: bool) {
        record(["dragTo", day, minute, fine].join(" "))
        const step = fine ? 5 : 15
        const old = get(heldRow)
        const by = Math.round((minute - grabbedAt) / step) * step
        if (heldEnd)
            place(old.day, old.from, Math.max(old.from + step, old.until + by))
        else
            place(day, Math.max(0, old.from + by), Math.max(0, old.from + by) + old.until - old.from)
    }
    function place(day: int, from: int, until: int) {
        const at = count - 1
        if (view === "month")
            setProperty(at, "week", Math.floor(day / 7))
        setProperty(at, "day", view === "month" ? day % 7 : day)
        setProperty(at, "from", from)
        setProperty(at, "until", until)
        setProperty(at, "topMinute", from)
        setProperty(at, "bottomMinute", Math.max(until, from + 30))
        if (view === "month")
            return say()
        setProperty(at, "timeText", clock(from))
        setProperty(at, "rangeText", clock(from) + "–" + clock(until))
        say()
    }
    function say() {
        const held = get(count - 1)
        const day = days[held.week * 7 + held.day]
        dragDayText = day.weekday + " " + day.number + " December"
        dragTimeText = view === "month" || held.piece === "bar" ? "" : held.rangeText
        announcement(dragDayText + ", " + dragTimeText)
    }
    function putDown() {
        remove(count - 1)
        setProperty(heldRow, "held", "")
        heldRow = -1
        dragging = false
    }
    function drop() {
        record("drop")
        const at = get(count - 1)
        const changed = { day: at.day, week: at.week, from: at.from, until: at.until, topMinute: at.topMinute, bottomMinute: at.bottomMinute,
                          timeText: at.timeText, rangeText: at.rangeText }
        const row = heldRow
        putDown()
        for (const role of Object.keys(changed))
            setProperty(row, role, changed[role])
    }
    function putBack() {
        record("putBack")
        if (dragging)
            putDown()
    }
    function dropOnCalendar(id: string) {
        record("dropOnCalendar " + id)
        putDown()
    }
    function nudge(what: string) {
        record("nudge " + what)
        if (!dragging)
            lift(currentRow, false)
        const held = get(count - 1)
        const minutes = { earlier: -15, later: 15 }[what] ?? 0
        place(held.day + ({ "day-before": -1, "day-after": 1 }[what] ?? 0), held.from + minutes, held.until + minutes)
    }
    function pieceAt(row: int): string {
        return row >= 0 && row < rowCount() ? get(row).piece : ""
    }
    function topAt(row: int): int {
        return get(row).topMinute
    }
    function bottomAt(row: int): int {
        return get(row).bottomMinute
    }

    // --- What the tests choose ---

    // The keys come to an event, as the core says it: every piece of it is chosen.
    function choose(row: int) {
        const key = row >= 0 ? get(row).eventKey : ""
        for (let at = 0; at < count; ++at)
            setProperty(at, "current", at === row || key.length > 0 && get(at).eventKey === key)
        currentRow = row
        cursorDay = -1
        keyMoved()
    }
    function chooseFree(day: int, from: int, until: int) {
        choose(-1)
        cursorFrom = from
        cursorUntil = until
        cursorSpoken = (days[day].spoken.split(",")[0]) + ", " + clock(from) + ". Free. Enter for a new event."
        cursorDay = day
        keyMoved()
    }

    function clock(minute: int): string {
        return String(Math.floor(minute / 60)).padStart(2, "0") + ":" + String(minute % 60).padStart(2, "0")
    }

    function item(changes: var): var {
        const row = Object.assign({
            piece: "block", eventKey: "", week: 0, day: 0, days: 1, lane: 0, topMinute: 0, bottomMinute: 0, from: 0, until: 0, column: 0,
            wide: 1, columns: 1, crowded: false, fromEarlier: false, goesOn: false, title: "", timeText: "", rangeText: "", placeText: "",
            shape: "square", colour: "blue", meaning: "busy", over: false, signs: "", current: false, moreText: "", held: "", movable: "move"
        }, changes)
        row.eventKey = row.eventKey || row.title + row.day + row.from
        const words = {
            maybe: "Maybe.", "not-answered": "Not answered.", free: "Free.", elsewhere: "Working elsewhere.", away: "Away.",
            cancelled: "Cancelled.", draft: "Draft, only on this computer."
        }
        row.spokenName = changes.spokenName
            ?? [row.over ? "Over." : "", words[row.meaning] ?? "", row.title + ".",
                (days[row.week * 7 + row.day]?.spoken ?? "").split(",")[0]
                    + (row.rangeText ? ", " + row.rangeText.replace("–", " to ") : ", all day") + ".",
                row.placeText ? row.placeText + "." : "", row.signs.includes("retry") ? "Repeats." : "", "Work, Calendar."]
                .filter(part => part.length > 0).join(" ")
        return row
    }
    function block(day: int, from: int, until: int, title: string, changes: var): var {
        return item(Object.assign({
            day: day, topMinute: from, bottomMinute: Math.max(until, from + 30), from: from, until: until, title: title,
            timeText: clock(from), rangeText: clock(from) + "–" + clock(until)
        }, changes))
    }
    function bar(day: int, count: int, lane: int, title: string, changes: var): var {
        return item(Object.assign({ piece: "bar", day: day, days: count, lane: lane, title: title }, changes))
    }

    function makeDays(first: int, count: int, today: int) {
        const names = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
        const long = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
        const made = []
        for (let at = 0; at < count; ++at) {
            // 14 December 2026 is a Monday; 0 is 30 November.
            const date = first + at
            const month = date < 1 ? "November" : date > 31 ? "January" : "December"
            const number = date < 1 ? date + 30 : date > 31 ? date - 31 : date
            const weekday = ((date - 14) % 7 + 7) % 7
            const isToday = date === today
            made.push({
                key: month + number, number: String(number), weekday: names[weekday],
                label: date === 0 || date === 32 || date === 1 ? number + " " + month.slice(0, 3) : String(number),
                today: isToday, work: weekday < 5, outside: date < 1 || date > 31,
                spoken: long[weekday] + " " + number + " " + month + (isToday ? ", today" : "") + ", 5 events, 1 all day.",
                clockFrom: 0, clockUntil: 0, clockText: ""
            })
        }
        days = made
    }
    function makeHours() {
        hours = Array.from({ length: 24 }, (_, hour) => clock(hour * 60))
    }

    function fillWorkWeek() {
        clear()
        view = "work-week"
        makeDays(14, 5, 15)
        makeHours()
        weeks = []
        lanes = 2
        nowDay = 1
        const again = { signs: "retry" }
        append([
            bar(0, 5, 0, "Release week 2.4", {}),
            bar(2, 1, 1, "Sam Lee is away", { signs: "away", meaning: "away" }),
            bar(4, 1, 1, "Jonas's birthday", { shape: "cross", colour: "cranberry" }),
            block(0, 600, 615, "Platform stand-up", Object.assign({ over: true }, again)),
            block(0, 660, 720, "Release checklist", { over: true, placeText: "Room 2" }),
            block(0, 840, 900, "Support handover", { over: true, placeText: "Online", shape: "diamond", colour: "teal" }),
            block(0, 1080, 1140, "Climbing", { over: true, shape: "hexagon", colour: "orange" }),
            block(1, 540, 565, "Priya and Alex", { over: true }),
            block(1, 600, 615, "Platform stand-up", again),
            block(1, 690, 720, "Hiring: next steps", {}),
            block(1, 780, 840, "Design review", { columns: 2, signs: "retry", placeText: "Room 4 and online" }),
            block(1, 810, 840, "Supplier call", { column: 1, columns: 2 }),
            block(1, 1050, 1095, "Dentist", { shape: "hexagon", colour: "orange" }),
            block(2, 570, 600, "Budget check", {}),
            block(2, 600, 615, "Platform stand-up", again),
            block(2, 660, 720, "Lena on call", { meaning: "free", shape: "diamond", colour: "teal" }),
            block(2, 840, 930, "Workshop preparation", { placeText: "Room 1" }),
            block(3, 600, 615, "Platform stand-up", again),
            block(3, 840, 900, "Q1 planning", { meaning: "not-answered", placeText: "Room 4 and online" }),
            block(3, 930, 990, "Budget for the offsite", { meaning: "maybe", placeText: "Sam Lee" }),
            block(4, 540, 600, "Focus time", { signs: "lock" }),
            block(4, 600, 615, "Platform stand-up", again),
            block(4, 780, 870, "Lunch with the new team", { placeText: "Canteen" }),
            block(4, 960, 1020, "Pick up the car", { shape: "hexagon", colour: "orange" })
        ])
        state = "ready"
        revealRequested(nowMinute, true)
    }

    // Everything at the same time, short and long, and what an event can mean.
    function fillCrowd() {
        fillWorkWeek()
        clear()
        lanes = 4
        append([
            bar(0, 5, 0, "Release week 2.4", { fromEarlier: true, goesOn: true }),
            bar(0, 2, 1, "Fair", { shape: "ring", colour: "steel" }),
            bar(0, 1, 2, "Lin on holiday", { meaning: "away", signs: "away" }),
            item({ piece: "more-bars", day: 0, lane: 3, moreText: "2 more", spokenName: "2 more all day. Monday 14 December." }),
            block(0, 555, 675, "Design review of the new pages", { crowded: true, columns: 2 }),
            block(0, 570, 660, "Demo day", { crowded: true, column: 1, columns: 2, shape: "diamond", colour: "teal" }),
            item({ piece: "more", day: 0, topMinute: 570, bottomMinute: 690, moreText: "+2", spokenName: "2 more at 09:30. Monday 14 December." }),
            block(0, 720, 780, "Alone again", {}),
            block(1, 480, 540, "Design review", { placeText: "Room 4" }),
            block(1, 540, 600, "Maybe there", { meaning: "maybe", placeText: "Room 4" }),
            block(1, 600, 660, "Q1 planning", { meaning: "not-answered", placeText: "Room 4" }),
            block(1, 660, 720, "Lena on call", { meaning: "free", placeText: "Online" }),
            block(1, 720, 780, "From home", { meaning: "elsewhere" }),
            block(1, 780, 840, "Doctor", { meaning: "away", signs: "away", placeText: "Berlin" }),
            block(2, 480, 540, "Focus time", { signs: "lock" }),
            block(2, 540, 600, "Team lunch", { signs: "retry", placeText: "Canteen" }),
            block(2, 600, 660, "Design review", { over: true, placeText: "Room 4" }),
            block(2, 660, 720, "Supplier call", { meaning: "cancelled", placeText: "Online" }),
            block(2, 720, 780, "Site visit", { signs: "error", placeText: "Dresden" }),
            block(2, 780, 840, "Reading group", { signs: "offline" }),
            block(2, 840, 900, "An idea", { meaning: "draft", signs: "pencil" }),
            block(3, 570, 580, "Quick check with Mara", {}),
            block(3, 795, 885, "Workshop preparation: agenda and rooms", { placeText: "Room 1" }),
            block(4, 0, 90, "Night shift", { fromEarlier: true }),
            block(4, 1380, 1440, "Release", { goesOn: true, shape: "triangle", colour: "purple" })
        ])
    }

    function fillDay() {
        fillWorkWeek()
        const wanted = []
        for (let at = 0; at < count; ++at) {
            const row = get(at)
            if (row.piece === "bar" ? row.day === 0 && row.days === 5 : row.day === 1)
                wanted.push(Object.assign({}, item({}), {
                    piece: row.piece, topMinute: row.topMinute, bottomMinute: row.bottomMinute, from: row.from, until: row.until, column: row.column,
                    columns: row.columns, title: row.title, timeText: row.timeText, rangeText: row.rangeText,
                    placeText: row.placeText, shape: row.shape, colour: row.colour, meaning: row.meaning, over: row.over,
                    signs: row.signs, eventKey: row.eventKey, spokenName: row.spokenName, goesOn: row.piece === "bar"
                }))
        }
        clear()
        view = "day"
        titleText = "Tuesday 15 December 2026"
        makeDays(15, 1, 15)
        lanes = 1
        nowDay = 0
        zoneHere = "Berlin"
        zoneThere = "New York"
        secondHours = Array.from({ length: 24 }, (_, hour) => clock((hour + 18) % 24 * 60))
        append(wanted)
    }

    function fillMonth(narrow: bool) {
        clear()
        view = "month"
        titleText = narrow ? "December" : "December 2026"
        weekText = ""
        makeDays(0, 35, 15)
        weeks = ["49", "50", "51", "52", "53"]
        marks = narrow
        nowDay = -1
        lanes = 0
        // The Monday of the first week is 30 November.
        const line = (week, day, lane, time, title, changes) => item(Object.assign({
            piece: narrow ? "mark" : "line", week: week, day: day, lane: narrow ? 0 : lane, column: lane, timeText: time, title: title
        }, changes))
        append([
            item({ piece: narrow ? "mark-bar" : "bar", week: 2, day: 0, days: 5, title: "Release week 2.4" }),
            line(0, 1, 0, "10:00", "Platform stand-up", { over: true }),
            line(1, 2, 0, "10:00", "Platform stand-up", { over: true }),
            line(1, 2, 1, "17:30", "Dentist", { over: true, shape: "hexagon", colour: "orange" }),
            line(2, 1, narrow ? 0 : 1, "10:00", "Platform stand-up", narrow ? { lane: 1 } : {}),
            line(2, 1, narrow ? 1 : 2, "11:30", "Hiring: next steps", narrow ? { lane: 1, shape: "diamond", colour: "teal" } : {}),
            line(3, 4, 0, "18:00", "Climbing", { shape: "hexagon", colour: "orange" }),
            item({ piece: "more", week: 2, day: 1, lane: narrow ? 1 : 3, column: 4, moreText: narrow ? "+2" : "+3 more",
                   spokenName: "3 more. Tuesday 15 December." })
        ])
        if (narrow)
            append([line(2, 1, 2, "13:00", "Design review", { lane: 1 }),
                    line(2, 1, 3, "17:30", "Dentist", { lane: 1, shape: "hexagon", colour: "orange" })])
        state = "ready"
    }

    function fillNothing() {
        fillWorkWeek()
        clear()
        lanes = 0
        emptyText = "Nothing this week. Click a time to add something, or press Enter there."
    }
    function fillLoading() {
        fillWorkWeek()
        clear()
        lanes = 0
        state = "loading"
    }
    function page(kind: string) {
        fillLoading()
        state = kind
        const [title, note, action] = {
            offline: ["Your calendar isn't on this computer yet", "It loads when you're back online.", "Try again"],
            none: ["None of your accounts has a calendar",
                   "Mail works as before. A calendar comes with a Microsoft 365, Outlook.com or Google account, or from a CalDAV server.",
                   "Add a calendar account"]
        }[kind]
        pageTitle = title
        pageNote = note
        pageAction = action
    }
    // Sunday 28 March 2027 in Berlin.
    function fillClocksForward() {
        fillWorkWeek()
        clear()
        const changed = days.slice()
        changed[4] = Object.assign({}, changed[4], {
            clockFrom: 120, clockUntil: 180, clockText: "Clocks go forward",
            spoken: changed[4].spoken + " Clocks go forward at 02:00."
        })
        days = changed
    }
}
