import QtQml.Models

// A stand-in for the core's `CalendarDay` in the QML tests: what Tuesday 15 December 2026 has.
ListModel {
    property string title: "Tuesday 15 December"
    property int currentRow: -1

    property var calls: []

    signal finished()

    function record(call: string) {
        calls = calls.concat([call])
    }
    function move(step: int) {
        record("move " + step)
        choose(Math.max(0, Math.min(rowCount() - 1, currentRow + step)))
    }
    function open(row: int) {
        record("open " + row)
        finished()
    }
    function openDay() {
        record("openDay")
        finished()
    }
    function close() {
        record("close")
    }

    function choose(row: int) {
        for (let at = 0; at < count; ++at)
            setProperty(at, "current", at === row)
        currentRow = row
    }
    function fill(count: int) {
        clear()
        const row = (piece, time, title, changes) => Object.assign({
            piece: piece, eventKey: title, title: title, timeText: time, rangeText: "", placeText: "", shape: "square",
            colour: "blue", meaning: "busy", over: false, signs: "", current: false, fromEarlier: false, goesOn: false,
            spokenName: title + ", " + (time || "all day")
        }, changes)
        append([row("bar", "", "Release week 2.4", {}), row("line", "09:00", "Priya and Alex", { over: true }),
                row("line", "10:00", "Platform stand-up", {}), row("line", "17:30", "Dentist", { shape: "hexagon", colour: "orange" })])
        for (let at = 4; at < count; ++at)
            append(row("line", "18:00", "Meeting " + at, {}))
        choose(0)
    }
}
