import QtQml.Models

// A stand-in for the core's `CommandPalette` (ARCHITECTURE §9.6) in the QML tests: the states of the
// approved boards by what is typed ("acc", "trash", "xyz", "re", "dark"), several messages selected,
// and snooze's second step.
ListModel {
    id: model

    property string placeholder: "Type a command or a folder…"
    property string chip
    property bool canGoBack: false
    property string step
    property string query
    property int markedRow: -1
    property string markedText
    property string emptyText
    property string enterText: "run"

    signal finished()
    signal settingRequested(string setting)

    property var calls: []
    property int selected: 1

    function record(call: string) {
        calls = calls.concat([call])
    }

    function line(icon: string, name: string, marks: string, detail: string, keys: string): var {
        return { heading: "", icon: icon, name: name, marks: marks, detail: detail, keys: keys, available: true,
                 spokenName: detail.length > 0 ? name + ", " + detail : name }
    }

    function later(icon: string, name: string, marks: string, why: string, keys: string): var {
        const one = line(icon, name, marks, why, keys)
        one.available = false
        return one
    }

    function headed(heading: string, one: var): var {
        one.heading = heading
        return one
    }

    function show(rows: var) {
        clear()
        append(rows)
        mark(rows.length > 0 ? 0 : -1)
    }

    function mark(at: int) {
        markedRow = at
        markedText = at >= 0 ? get(at).spokenName : ""
    }

    function answer(): var {
        if (step === "snooze")
            return [line("snooze", "Later today", "", "13:00", ""), line("snooze", "Tomorrow", "", "Wed 08:00", ""),
                    line("snooze", "This weekend", "", "Sat 08:00", ""), line("snooze", "Next week", "", "Mon 08:00", ""),
                    line("calendar", "Choose a date and time…", "", "", "")]
        switch (query) {
        case "":
            return [headed("Recent", line("move", "Move to Projects", "", "This message", "")),
                    line("folder", "Go to Q4 reports", "", "Folder in Projects", ""),
                    line("mail", "Mark all as read", "", "Inbox", ""),
                    headed("For this message", line("archive", "Archive", "", "", "Backspace")),
                    line("delete", "Delete", "", "", "Delete"), line("move", "Move to…", "", "", "Ctrl+Shift+V"),
                    line("snooze", "Snooze…", "", "", "Ctrl+H"), line("flag", "Flag", "", "", "Insert")]
        case "acc":
            return [line("calendar", "Accept the invitation", "0+3", "This message", ""),
                    line("settings", "Settings: Accounts", "10+3", "Settings", "Ctrl+,"),
                    line("person", "Add an account", "7+3", "Command", ""),
                    line("folder", "Go to Accounting", "6+3", "Folder in Work", ""),
                    line("move", "Move to Accounting", "8+3", "This message", ""),
                    line("person", "Go to Personal", "", "Account", ""),
                    line("appearance", "Settings: accent colour", "10+3", "Appearance", "")]
        case "trash":
            return [line("delete", "Delete", "", "also: trash", "Delete"),
                    line("folder", "Go to Deleted Items", "", "Folder in Work", ""),
                    line("folder", "Go to Deleted Items", "", "Folder in Personal", ""),
                    line("delete", "Empty Deleted Items…", "", "Work", "")]
        case "re":
            return [line("mail", "Mark all as read", "12+2", "Inbox", ""),
                    line("folder", "Go to Q4 reports", "9+2", "Folder in Projects", ""),
                    line("retry", "Sync now", "", "also: refresh", "F9"),
                    later("reply", "Reply", "", "Select a message first", "Ctrl+R"),
                    later("reply-all", "Reply all", "", "Select a message first", "Ctrl+Shift+R"),
                    later("pencil", "Rename folder", "", "Inbox keeps its name", "F2"),
                    later("undo", "Undo", "", "Nothing to undo yet", "Ctrl+Z")]
        case "dark":
            return [line("appearance", "Use the dark theme", "8+4", "now: System", ""),
                    line("appearance", "Use the light theme", "", "also: dark, theme", ""),
                    line("settings", "Settings: Appearance", "", "Settings", "")]
        case "pro":
            return [line("move", "Move to Projects", "8+3", "Work", ""), line("move", "Move to Proposals", "8+3", "in Clients", ""),
                    line("folder", "Go to Projects", "6+3", "Folder in Work", ""),
                    line("folder", "Go to Proposals", "6+3", "Folder in Clients", "")]
        default:
            return [line("search", "Search mail for “" + query + "”", "", "", "Ctrl+E")]
        }
    }

    function fill() {
        const known = ["", "acc", "trash", "re", "dark", "pro"].includes(query)
        chip = step === "snooze" ? "Snooze" : selected > 1 ? selected + " messages" : ""
        canGoBack = step.length > 0
        placeholder = step === "snooze" ? "Until when?" : "Type a command or a folder…"
        emptyText = known || step.length > 0 ? "" : "No command matches “" + query + "”"
        enterText = step.length > 0 ? step : known ? "run" : "search"
        show(answer())
    }

    function open() {
        record("open")
        query = ""
        step = ""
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
        const direction = step < 0 ? -1 : 1
        let at = Math.max(0, Math.min(count - 1, markedRow + step))
        while (at >= 0 && at < count && !get(at).available)
            at -= direction
        if (at >= 0 && at < count)
            mark(at)
    }
    function run(row: int) {
        record("run " + row)
        if (get(row).name === "Snooze…") {
            query = ""
            step = "snooze"
            fill()
        } else {
            finished()
        }
    }
    function back() {
        record("back")
        step = ""
        fill()
    }
}
