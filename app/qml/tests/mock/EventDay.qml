import QtQml

// A stand-in for the core's `EventDay` (ARCHITECTURE §9.14) in the QML tests: the first or the last day of an event, or the last of a
// series, on Tuesday 15 December 2026. Only today and days to come can be chosen.
QtObject {
    id: times

    property string formId
    property string end: "start"
    property string monthTitle
    property var weekdays: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    property var days: []
    property string date
    property string dateSpoken
    property bool canGoBack: false
    property bool canGoForward: true

    signal finished()

    readonly property var chosen: ({ "start": "2026-12-16", "end": "2026-12-16", "until": "2027-03-31" })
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
                         available: day >= today })
        }
        days = cells
        canGoBack = month > today
    }

    function pick(day: var) {
        date = iso(day)
        dateSpoken = spokenDay(day)
        month = new Date(day.getFullYear(), day.getMonth(), 1)
        build()
    }

    function open() {
        record("open")
        pick(parse(chosen[end]))
    }
    function stepMonth(step: int) {
        record("stepMonth " + step)
        month = new Date(month.getFullYear(), month.getMonth() + step, 1)
        build()
    }
    function chooseDate(date: string) {
        record("chooseDate " + date)
        pick(parse(date))
        finished()
    }
    function moveDate(days: int) {
        const day = plus(parse(date), days)
        pick(day < today ? today : day)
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
        pick(moved < today ? today : moved)
    }
    function takeDay() {
        record("takeDay " + date)
        finished()
    }
}
