import QtQml.Models

// A stand-in for the core's `CalendarTarget` in the QML tests: the calendars an event can be moved to.
ListModel {
    id: model

    property int markedRow: -1
    property string markedText
    property string emptyText
    // The event's window it was asked for in; empty for the calendar.
    property string owner
    property var calls: []

    signal finished()

    function record(call: string) { calls = calls.concat([call]) }
    function open() {
        record("open")
        search("")
    }
    function search(text: string) {
        clear()
        const all = [["Work", "Team events", "diamond", "teal"], ["Personal", "Calendar", "hexagon", "orange"], ["", "Travel", "ring", "green"]]
        for (const [heading, name, shape, colour] of all) {
            if (name.toLowerCase().startsWith(text.toLowerCase()))
                append({ heading: heading, name: name, marks: text.length > 0 ? "0+" + text.length : "", shape: shape, colour: colour })
        }
        emptyText = count === 0 ? "No calendar matches “" + text + "”." : ""
        markedRow = -1
        if (count > 0)
            moveMark(1)
    }
    function moveMark(step: int) {
        markedRow = Math.max(0, Math.min(count - 1, markedRow + step))
        markedText = get(markedRow).name
    }
    function choose(row: int) {
        record("choose " + get(row).name)
        finished()
    }
}
