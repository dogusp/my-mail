import QtQml.Models

// A stand-in for the core's `ChipPeople` (ARCHITECTURE §9.7): who is in the chip of a group, to be seen or to be left out.
ListModel {
    id: model

    property string draftId: "1"
    readonly property bool canSearch: false
    property string title: "The 2 people in Platform team"
    property bool boxes: false
    property int markedRow: 0
    property string markedText
    readonly property string emptyText: ""
    property string actText
    property string backText: "Cancel"

    property var calls: []

    signal finished()

    function record(call: string) { calls = calls.concat([call]) }

    function fill(leaves: bool) {
        clear()
        boxes = leaves
        title = leaves ? "Who in Platform team gets it" : "The 2 people in Platform team"
        for (const [name, address, initials] of [["Oskar Falk", "oskar.falk@example.net", "OF"], ["Sam Lee", "sam.lee@example.org", "SL"]])
            append({ name: name, secondLine: address, initials: initials, box: "on", marks: "", secondMarks: "",
                     spokenName: name + ", " + address + (leaves ? ", gets it" : "") })
        markedRow = 0
        markedText = get(0).spokenName
        actText = ""
        calls = []
    }

    function search(text: string) { record("search " + text) }

    function moveMark(step: int) {
        record("moveMark " + step)
        markedRow = Math.max(0, Math.min(count - 1, markedRow + step))
        markedText = get(markedRow).spokenName
    }

    function toggle(row: int) {
        record("toggle " + row)
        if (row < 0 || !boxes)
            return
        setProperty(row, "box", get(row).box === "on" ? "off" : "on")
        let out = 0
        for (let at = 0; at < count; ++at)
            out += get(at).box === "on" ? 0 : 1
        actText = out === 0 || out === count ? "" : "Leave 1 person out"
    }

    function act() {
        record("act")
        finished()
    }

    function close() { record("close") }
}
