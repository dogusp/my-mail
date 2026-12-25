import QtQml.Models

// A stand-in for the core's `ContactGroups` ("Groups…") in the QML tests.
ListModel {
    id: model

    property string page: "list"
    property int markedRow: -1
    property string markedText
    property string emptyText
    property string createText: "New group"
    property string newName
    property string problem
    property string createActionText: "Create and add"
    property var calls: []

    signal finished()

    function record(call: string) { calls = calls.concat([call]) }
    function fill() {
        clear()
        const row = (kind, name, box, note) => ({ kind: kind, name: name, box: box, note: note, marks: "", spokenName: name })
        append([row("account", "Work", "off", ""), row("group", "Board", "off", ""), row("group", "Platform team", "on", ""),
                row("account", "Personal", "off", ""), row("group", "Family", "some", ""),
                row("group", "Rowing club", "on", "The group goes with the last person in it.")])
        markedRow = 1
        page = "list"
        calls = []
    }
    function search(text: string) {
        const before = calls
        fill()
        calls = before
        record("search " + text)
        for (let at = count - 1; at >= 0; --at) {
            if (text.length > 0 && !get(at).name.toLowerCase().includes(text.toLowerCase()))
                remove(at)
        }
        markedRow = 0
    }
    function moveMark(step: int) {
        record("moveMark " + step)
        let at = markedRow
        do {
            at = Math.max(0, Math.min(count, at + step))
        } while (at > 0 && at < count && get(at).kind === "account")
        markedRow = at
        markedText = at < count ? get(at).name : createText
    }
    function toggle(row: int) {
        record("toggle " + row)
        setProperty(row, "box", get(row).box === "on" ? "off" : "on")
    }
    function startCreate() {
        record("startCreate")
        page = "create"
    }
    function back() {
        record("back")
        page = "list"
    }
    function create(name: string) {
        record("create " + name)
        problem = name.length === 0 ? "Give the group a name." : ""
        if (problem.length === 0)
            finished()
    }
    function close() { record("close") }
}
