import QtQml

// A stand-in for the core's `MeetingProposal` (ARCHITECTURE §9.6) in the QML tests: another time for the
// meeting of the board, Thursday 17 December 2026 from 14:00 to 15:00, on Tuesday the 15th. The calendar has
// Platform stand-up on Friday at 14:00.
QtObject {
    id: times

    property string monthTitle
    property var weekdays: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    property var days: []
    property string date
    property string dateSpoken
    property bool canGoBack: false
    property bool canGoForward: true
    property var usualTimes: ["08:00", "13:00", "18:00"]
    property string time: "14:00"
    property string timeProblem
    property string summary
    property bool ready: false
    property string availability
    property string availabilityText
    property string answer: "tentative"
    property string note
    // Where it was asked for, and at which piece of the calendar.
    property string owner
    property int row: -1

    signal requested()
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
        const day = parse(date)
        const own = date === "2026-12-17" && time === "14:00"
        const until = String(Number(time.slice(0, 2)) + 1).padStart(2, "0") + time.slice(2)
        const when = spokenDay(day) + ", " + time + "–" + until
        ready = timeProblem.length === 0 && !own
        summary = own ? "It is " + when + " now" : when
        const taken = date === "2026-12-18" && time === "14:00"
        availability = !ready ? "" : taken ? "conflict" : "free"
        availabilityText = !ready ? "" : taken ? "Conflicts with Platform stand-up" : "You are free then"
    }

    // What `Reading.proposeTime` does.
    function start() {
        calls = []
        timeProblem = ""
        time = "14:00"
        answer = "tentative"
        note = ""
        pick(new Date(2026, 11, 17))
    }

    // What `EventDetails` and `CalendarQuestion` do: `place` is `calendar` or an event's window. Dropped on a day, it starts there.
    function startAt(place: string, piece: int, day: string) {
        start()
        if (day.length > 0)
            pick(parse(day))
        owner = place
        row = piece
        requested()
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
    function setAnswer(answer: string) {
        record("setAnswer " + answer)
        times.answer = answer
    }
    function setNote(note: string) {
        record("setNote " + note)
        times.note = note
    }
    function confirm() {
        record("confirm")
        if (ready)
            finished()
    }

    Component.onCompleted: start()
}
