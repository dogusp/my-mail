import QtQml
import QtQml.Models

// A stand-in for the core's `RepliesTimes` (ARCHITECTURE §9.13) in the QML tests: the half hours of a day, and
// any other time that is typed.
ListModel {
    id: model

    property int markedRow: -1
    property string markedText
    property string value: "17:00"
    property string problem

    signal finished()

    property var calls: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function mark(row: int) {
        markedRow = row
        value = get(row).time
        markedText = value
    }

    function open(end: string) {
        record("open " + end)
        problem = ""
        mark(end === "from" ? 34 : 16)
    }
    function moveMark(step: int) {
        mark(Math.max(0, Math.min(count - 1, markedRow + step)))
    }
    function type(text: string) {
        record("type " + text)
        const found = /^(\d{1,2}):?(\d{2})?$/.exec(text)
        const good = found !== null && Number(found[1]) < 24
        problem = good ? "" : "Type a time like 08:00."
        if (good)
            value = found[1].padStart(2, "0") + ":" + (found[2] ?? "00")
    }
    function choose(row: int) {
        record("choose " + get(row).time)
        finished()
    }
    function take() {
        record("take " + value)
        if (problem.length === 0)
            finished()
    }

    Component.onCompleted: {
        for (let half = 0; half < 48; ++half)
            append({ time: String(Math.floor(half / 2)).padStart(2, "0") + (half % 2 ? ":30" : ":00") })
    }
}
