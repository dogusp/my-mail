import QtQml

// A stand-in for the core's `TimeChoices` (ARCHITECTURE §9.6) in the QML tests: when to snooze to or to
// flag for, on Tuesday 15 December 2026 as on the boards.
QtObject {
    id: times

    property string kind: "snooze"
    property string page: "choices"
    property var choices: []
    property bool canClear: false
    property string clearKeys: "Insert"
    property string monthTitle
    property var weekdays: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    property var days: []
    property string date
    property string dateSpoken
    property bool canGoBack: false
    property bool canGoForward: true
    property var usualTimes: ["08:00", "13:00", "18:00"]
    property string time: "08:00"
    property string timeProblem
    property string summary
    property bool ready: true

    signal finished()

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
        sum()
    }

    function sum() {
        ready = timeProblem.length === 0
        summary = kind === "flag" ? "Due " + spokenDay(parse(date)) : spokenDay(parse(date)) + ", " + time
    }

    function open(kind: string) {
        record("open " + kind)
        times.kind = kind
        page = "choices"
        choices = kind === "snooze"
            ? [{ id: "later-today", text: "Later today", when: "13:00" }, { id: "tomorrow", text: "Tomorrow", when: "Wed 08:00" },
               { id: "weekend", text: "This weekend", when: "Sat 08:00" }, { id: "next-week", text: "Next week", when: "Mon 08:00" }]
            : [{ id: "today", text: "Today", when: "Tue 15 Dec" }, { id: "tomorrow", text: "Tomorrow", when: "Wed 16 Dec" },
               { id: "this-week", text: "This week", when: "Fri 18 Dec" }, { id: "next-week", text: "Next week", when: "Mon 21 Dec" }]
    }
    function choose(id: string) {
        record("choose " + id)
        finished()
    }
    function startDate() {
        record("startDate")
        page = "date"
        timeProblem = ""
        time = "08:00"
        pick(kind === "snooze" ? new Date(2026, 11, 22) : new Date(2026, 11, 18))
    }
    function back() {
        record("back")
        page = "choices"
    }
    function stepMonth(step: int) {
        record("stepMonth " + step)
        month = new Date(month.getFullYear(), month.getMonth() + step, 1)
        build()
    }
    function chooseDate(date: string) {
        record("chooseDate " + date)
        pick(parse(date))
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
        const last = new Date(day.getFullYear(), day.getMonth() + step + 1, 0).getDate()
        const moved = new Date(day.getFullYear(), day.getMonth() + step, Math.min(day.getDate(), last))
        pick(moved < today ? today : moved)
    }
    function setTime(text: string) {
        record("setTime " + text)
        const read = /^([01]?\d|2[0-3])(?::?([0-5]\d))?$/.exec(text.trim())
        timeProblem = read ? "" : "Type a time like 08:00."
        if (read)
            time = read[1].padStart(2, "0") + ":" + (read[2] ?? "00")
        sum()
    }
    function confirm() {
        record("confirm")
        if (ready)
            finished()
    }
}
