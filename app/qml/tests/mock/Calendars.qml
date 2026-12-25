import QtQml.Models

// A stand-in for the core's `Calendars` in the QML tests: the calendars of two accounts, as on the board.
ListModel {
    id: model

    property int editRow: -1
    property string editText
    property string editProblem
    property var menu: []
    property var swatches: [["blue", "Blue"], ["teal", "Teal"], ["purple", "Purple"], ["steel", "Steel"], ["orange", "Orange"],
                            ["cranberry", "Cranberry"], ["green", "Green"], ["red", "Red"]].map(([colour, name]) => ({ colour: colour, name: name }))
    property string swatch: "blue"
    property string questionTitle
    property string questionText
    property string questionDetails
    property string questionRemark
    property var calls: []
    property int menuRow: -1

    signal questionAsked()
    signal rowWanted(int row)

    function record(call: string) { calls = calls.concat([call]) }

    function account(name: string, provider: string, changes: var): var {
        return Object.assign({
            kind: "account", calendarId: "", name: name, provider: provider, shape: "", colour: "", shown: false, readOnly: false, expandable: true,
            expanded: true, needsSignIn: false, waits: false, failed: false, closed: "", spokenName: name + ", " + provider
        }, changes)
    }
    function calendar(name: string, shape: string, colour: string, changes: var): var {
        return Object.assign({
            kind: "calendar", calendarId: name, name: name, provider: "", shape: shape, colour: colour, shown: true, readOnly: false, expandable: false,
            expanded: false, needsSignIn: false, waits: false, failed: false, closed: "", spokenName: name + (changes?.readOnly ? ", can only be read" : "")
        }, changes)
    }
    function fill() {
        clear()
        append([
            account("Work", "Microsoft 365"), calendar("Calendar", "square", "blue"), calendar("Team events", "diamond", "teal"),
            calendar("Mara Lindqvist", "triangle", "purple", { shown: false }), calendar("Holidays in Germany", "ring", "steel", { readOnly: true }),
            account("Personal", "Outlook.com"), calendar("Calendar", "hexagon", "orange"), calendar("Birthdays", "cross", "cranberry", { readOnly: true })
        ])
        calls = []
    }
    function setShown(row: int, shown: bool) {
        record("setShown " + row + " " + shown)
        setProperty(row, "shown", shown)
    }
    function setExpanded(row: int, open: bool) {
        record("setExpanded " + row + " " + open)
        setProperty(row, "expanded", open)
    }
    function openMenu(row: int) {
        record("openMenu " + row)
        menuRow = row
        const line = (command, text, group, changes) => Object.assign({
            command: command, text: text, keys: "", icon: "", destructive: false, group: group, available: true
        }, changes)
        swatch = get(row).colour
        menu = get(row).kind === "account" ? [line("new", "New calendar…", "1"), ...(row === 0 ? [line("shared", "Open a shared calendar…", "1")] : [])]
             : [line("only", "Show only this one", "1"), line("colour", "", "2", { special: true }), line("default", "Use for new events", "3"),
                line("rename", "Rename…", "3", { keys: "F2" }),
                line("delete", "Delete calendar…", "3", row === 1 ? { reason: "Invitations arrive here, so it can't be deleted." }
                                                                  : { destructive: true })]
    }
    function runMenu(id: string, byKeyboard: bool) {
        record("runMenu " + id + (byKeyboard ? ", with the keyboard" : ""))
        if (id !== "new")
            return
        insert(menuRow + 1, calendar("New calendar", "", ""))
        rename(menuRow + 1)
    }
    function setColour(colour: string) {
        record("setColour " + colour)
        swatch = colour
        setProperty(menuRow, "colour", colour)
    }
    function rename(row: int) {
        record("rename " + row)
        editText = get(row).name
        editProblem = ""
        editRow = row
    }
    function acceptName(text: string) {
        record("acceptName " + text)
        editProblem = text === "Calendar" ? "There is already a calendar called Calendar here." : ""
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
    function answer(yes: bool) { record("answer " + yes) }
    function ask() {
        questionTitle = "Delete “Team events”?"
        questionText = "Its 214 events are deleted too. This can't be undone."
        questionDetails = "The next one is “Offsite”, Fri 18 December, 10:00.\nNew events go to Work · Calendar from then on."
        questionRemark = "If you share it with others, they lose it too."
        questionAsked()
    }
    function signInAgain(row: int) { record("signInAgain " + row) }
    function takes(row: int): bool {
        return get(row).kind === "calendar" && !get(row).readOnly
    }
    function idOf(row: int): string {
        return get(row).calendarId
    }
    function dropText(row: int): string {
        return "Move to " + get(row).name
    }
    function dropMarks(row: int): string {
        return "8+" + get(row).name.length
    }
}
