import QtQml

// A stand-in for the core's `SearchDates` (ARCHITECTURE §9.10) in the QML tests: the two days to search
// between, on Tuesday 15 December 2026. Only days that are over, and today, can be chosen; among the events
// a year back and ahead.
QtObject {
    id: times

    property string end: "first"
    property string firstText: "From"
    property string lastText: "To"
    property bool ready: false
    property string monthTitle
    property var weekdays: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    property var days: []
    property string date
    property string dateSpoken
    property bool canGoBack: true
    property bool canGoForward: false

    signal finished()

    // For the search among the events.
    property bool amongEvents: false
    readonly property var until: amongEvents ? new Date(2027, 11, 15) : today
    property var first: null
    property var last: null
    property var calls: []
    readonly property var today: new Date(2026, 11, 15)
    property var month: new Date(2026, 11, 1)
    readonly property var monthNames: ["January", "February", "March", "April", "May", "June", "July", "August",
                                       "September", "October", "November", "December"]
    readonly property var dayNames: ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"]

    function record(call: string) {
        calls = calls.concat([call])
    }

    function iso(day: var): string {
        return day.getFullYear() + "-" + String(day.getMonth() + 1).padStart(2, "0") + "-"
               + String(day.getDate()).padStart(2, "0")
    }

    function parse(text: string): var {
        const [year, month, day] = text.split("-").map(Number)
        return new Date(year, month - 1, day)
    }

    function plus(day: var, days: int): var {
        return new Date(day.getFullYear(), day.getMonth(), day.getDate() + days)
    }

    function spokenDay(day: var): string {
        return dayNames[day.getDay()] + " " + day.getDate() + " " + monthNames[day.getMonth()]
    }

    function build() {
        monthTitle = monthNames[month.getMonth()] + " " + month.getFullYear()
        const lead = (month.getDay() + 6) % 7
        const first = plus(month, -lead)
        const cells = []
        const inMonth = new Date(month.getFullYear(), month.getMonth() + 1, 0).getDate()
        for (let at = 0; at < Math.ceil((lead + inMonth) / 7) * 7; ++at) {
            const day = plus(first, at)
            cells.push({ date: iso(day), label: String(day.getDate()), spoken: spokenDay(day),
                         today: iso(day) === iso(today), outside: day.getMonth() !== month.getMonth(),
                         available: day <= until })
        }
        days = cells
        canGoForward = new Date(month.getFullYear(), month.getMonth() + 1, 1) <= until
    }

    function pick(day: var) {
        date = iso(day)
        dateSpoken = spokenDay(day)
        month = new Date(day.getFullYear(), day.getMonth(), 1)
        build()
    }

    function short(day: var): string {
        return day.getDate() + " " + monthNames[day.getMonth()].slice(0, 3)
    }

    function open() {
        record("open")
        amongEvents = false
        begin()
    }
    function openForEvents() {
        record("openForEvents")
        amongEvents = true
        begin()
    }
    function begin() {
        first = null
        last = null
        firstText = "From"
        lastText = "To"
        ready = false
        end = "first"
        pick(today)
    }
    function setEnd(end: string) {
        record("setEnd " + end)
        times.end = end
    }
    function stepMonth(step: int) {
        record("stepMonth " + step)
        month = new Date(month.getFullYear(), month.getMonth() + step, 1)
        build()
    }
    function chooseDate(date: string) {
        record("chooseDate " + date)
        const day = parse(date)
        pick(day)
        if (end === "first") {
            first = day
            end = "last"
        } else {
            last = day
        }
        if (first && last && last < first)
            [first, last] = [last, first]
        firstText = first ? "From " + short(first) : "From"
        lastText = last ? "To " + short(last) : "To"
        ready = first !== null && last !== null
    }
    function moveDate(days: int) {
        const day = plus(parse(date), days)
        pick(day > until ? until : day)
    }
    function moveInWeek(toEnd: bool) {
        const day = parse(date)
        const at = (day.getDay() + 6) % 7
        moveDate(toEnd ? 6 - at : -at)
    }
    function moveMonth(step: int) {
        const day = parse(date)
        const end = new Date(day.getFullYear(), day.getMonth() + step + 1, 0).getDate()
        const moved = new Date(day.getFullYear(), day.getMonth() + step, Math.min(day.getDate(), end))
        pick(moved > until ? until : moved)
    }
    function takeDay() {
        record("takeDay")
        const wasLast = end === "last"
        chooseDate(date)
        if (wasLast && ready)
            finished()
    }
    function confirm() {
        record("confirm")
        if (ready)
            finished()
    }
}
