import QtQml.Models

// A stand-in for the core's `GroupPeople` in the QML tests: "Add people…", and who is in a group's chip.
ListModel {
    id: model

    property string title: "Add people…"
    property bool canSearch: true
    property bool boxes: true
    property int markedRow: -1
    property string markedText
    property string emptyText
    property string actText
    property string backText: "Cancel"
    property var calls: []

    signal finished()

    function record(call: string) { calls = calls.concat([call]) }
    function fill() {
        clear()
        append([["Oskar Falk", "oskar.falk@example.net", "OF"], ["Sam Lee", "sam.lee@example.org", "SL"], ["Mateo Ortiz", "mateo.ortiz@example.net", "MO"]].map(
            ([name, second, initials]) => ({
                contactKey: name, name: name, secondLine: second, initials: initials, box: "off", marks: "", secondMarks: "", spokenName: name + ", " + second
            })))
        markedRow = 0
        calls = []
    }
    function search(text: string) {
        record("search " + text)
        emptyText = text === "zz" ? "No contact matches “zz”" : ""
        if (emptyText.length > 0)
            clear()
    }
    function moveMark(step: int) {
        record("moveMark " + step)
        markedRow = Math.max(0, Math.min(count - 1, markedRow + step))
        markedText = get(markedRow).name
    }
    function toggle(row: int) {
        record("toggle " + row)
        if (row < 0)
            return
        setProperty(row, "box", get(row).box === "on" ? "off" : "on")
        let on = 0
        for (let at = 0; at < count; ++at)
            on += get(at).box === "on" ? 1 : 0
        actText = on === 0 ? "" : on === 1 ? "Add 1 person" : "Add " + on + " people"
    }
    function act() {
        record("act")
        finished()
    }
    function close() { record("close") }
}
