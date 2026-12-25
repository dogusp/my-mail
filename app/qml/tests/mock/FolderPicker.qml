import QtQml.Models

// A stand-in for the core's `FolderPicker` (ARCHITECTURE §9.6) in the QML tests: the folders to
// move to or go to, found and marked as the core does it, over a small tree or `many(n)` folders.
ListModel {
    id: model

    property string page: "folders"
    property string title: "Move to a folder"
    property int markedRow: -1
    property string markedText
    property string emptyText
    property string createText: "New folder…"
    property bool createMarked: false
    property string createActionText: "Create and move"
    property string newName
    property string newPlace: "Work (top level)"
    property string problem

    signal finished()

    property var calls: []
    property string purpose
    property string query
    property var tree: [["Archive", "", 0], ["Clients", "", 0], ["Expense reports", "Clients", 1],
                        ["Projects", "", 0], ["Q3 reports", "Projects", 1], ["Q4 reports", "Projects", 1],
                        ["Travel", "", 0], ["Deleted Items", "", 0]]
    // An account's labels, after its folders: name and colour.
    property var labels: []
    property var recent: [["Projects", ""], ["Clients", ""], ["Q4 reports", "Projects"]]

    function record(call: string) {
        calls = calls.concat([call])
    }

    function row(heading: string, name: string, marks: string, parent: string, depth: int): var {
        const place = parent.length > 0 ? "in " + parent : ""
        return { heading: heading, name: name, marks: marks, place: place, depth: depth, label: false, colour: "",
                 spokenName: place.length > 0 ? name + ", " + place : name }
    }

    function fill() {
        const rows = []
        const wanted = query.toLowerCase()
        if (page === "inside" && wanted.length === 0)
            rows.push(row("", "Work (top level)", "", "", 0))
        if (wanted.length === 0) {
            if (page === "folders")
                recent.forEach(([name, parent], at) => rows.push(row(at === 0 ? "Recent" : "", name, "", parent, 0)))
            tree.forEach(([name, parent, depth], at) =>
                rows.push(row(at === 0 ? "Work" : "", name, "", "", depth)))
        } else {
            for (const [name, parent] of tree) {
                const found = name.toLowerCase().indexOf(wanted)
                if (found >= 0)
                    rows.push(row("", name, found + "+" + wanted.length, parent, 0))
            }
        }
        if (page === "folders")
            labels.filter(([name]) => name.toLowerCase().includes(wanted)).forEach(([name, colour], at) =>
                rows.push(Object.assign(row(at === 0 && wanted.length === 0 ? "Labels" : "", name, "", "", 0),
                                        { label: true, colour: colour })))
        clear()
        append(rows)
        emptyText = rows.length === 0 ? "No folder matches “" + query + "”." : ""
        createText = page === "inside" ? "" : query.length > 0 ? "Create “" + query + "”…" : "New folder…"
        createMarked = rows.length === 0 && page === "folders"
        mark(rows.length > 0 ? 0 : -1)
    }

    function mark(at: int) {
        markedRow = at
        markedText = at >= 0 ? get(at).spokenName : createMarked ? [emptyText, createText].join(" ").trim() : ""
    }

    function many(folders: int) {
        const all = []
        for (let at = 0; at < folders; ++at)
            all.push(["Folder " + at, "", at % 4])
        tree = all
    }

    function open(purpose: string) {
        record("open " + purpose)
        model.purpose = purpose
        title = purpose === "move" ? "Move to a folder" : "Go to a folder"
        createActionText = purpose === "move" ? "Create and move" : "Create"
        page = "folders"
        query = ""
        problem = ""
        fill()
    }
    function close() {
        record("close")
    }
    function search(text: string) {
        record("search " + text)
        query = text
        fill()
    }
    function moveMark(step: int) {
        const last = count - 1
        if (createMarked) {
            if (step < 0 && count > 0) {
                createMarked = false
                mark(last)
            }
        } else if (step > 0 && markedRow === last && createText.length > 0) {
            createMarked = true
            mark(-1)
        } else {
            mark(Math.max(0, Math.min(last, markedRow + step)))
        }
    }
    function choose(row: int) {
        record("choose " + row)
        if (page === "inside") {
            newPlace = get(row).name
            page = "create"
        } else {
            finished()
        }
    }
    function startCreate() {
        record("startCreate")
        newName = query
        problem = ""
        page = "create"
    }
    function choosePlace() {
        record("choosePlace")
        query = ""
        page = "inside"
        fill()
    }
    function create(name: string) {
        record("create " + name)
        problem = name.length === 0 ? "Give the folder a name."
                : name === "Clients" ? "There is already a folder called Clients here." : ""
        if (problem.length === 0)
            finished()
    }
    function back() {
        record("back")
        page = page === "inside" ? "create" : "folders"
        if (page === "folders") {
            query = ""
            fill()
        }
    }
}
