import QtQml.Models

// A stand-in for the core's `ContactsPane` in the QML tests: the contacts of two accounts, as on the board.
ListModel {
    id: model

    property int editRow: -1
    property string editText
    property string editProblem
    property var menu: []
    property var calls: []

    function record(call: string) { calls = calls.concat([call]) }

    function place(kind: string, name: string, count: string, changes: var): var {
        return Object.assign({
            kind: kind, name: name, provider: "", count: count, icon: kind === "group" ? "people" : kind === "directory" ? "search" : "", current: false,
            expandable: kind === "account", expanded: kind === "account", sign: "", isLoading: false, readOnly: false, needsSignIn: false,
            spokenName: kind === "group" ? "Group, " + name + ", " + count + " people" : name + (count.length > 0 ? ", " + count : "")
        }, changes)
    }
    function fill() {
        clear()
        append([
            place("all", "All contacts", "214", { current: true }), place("favourites", "Favourites", "6"), place("unsaved", "Written to, not saved", "38"),
            place("account", "Work", "", { provider: "Microsoft 365" }), place("contacts", "Contacts", "132"), place("group", "Board", "7"),
            place("group", "Platform team", "11"), place("directory", "Example Ltd", ""),
            place("account", "Personal", "", { provider: "Google" }), place("contacts", "Contacts", "82"), place("group", "Family", "9"),
            place("group", "Rowing club", "24")
        ])
        calls = []
    }
    function choose(row: int) {
        record("choose " + row)
        for (let at = 0; at < count; ++at)
            setProperty(at, "current", at === row)
    }
    function setExpanded(row: int, open: bool) {
        record("setExpanded " + row + " " + open)
        setProperty(row, "expanded", open)
    }
    function openMenu(row: int) {
        record("openMenu " + row)
        const line = (command, text, changes) => Object.assign({
            command: command, text: text, keys: "", icon: "", destructive: false, group: "1", available: true
        }, changes)
        menu = get(row).kind === "group" ? [line("rename", "Rename", { keys: "F2" }),
                                            line("delete-group", "Delete the group", { keys: "Delete", destructive: true })] : []
    }
    function runMenu(command: string) { record("runMenu " + command) }
    function rename(row: int) {
        record("rename " + row)
        if (get(row).kind !== "group")
            return
        editText = get(row).name
        editProblem = ""
        editRow = row
    }
    function acceptName(text: string) {
        record("acceptName " + text)
        editProblem = text === "Board" ? "There is already a group called Board here." : ""
        if (editProblem.length === 0) {
            setProperty(editRow, "name", text)
            editRow = -1
        }
    }
    function cancelName() {
        record("cancelName")
        editProblem = ""
        editRow = -1
    }
    function deleteRow(row: int) { record("deleteRow " + row) }
    function signInAgain(row: int) { record("signInAgain " + row) }
    function newContact() { record("newContact") }
}
