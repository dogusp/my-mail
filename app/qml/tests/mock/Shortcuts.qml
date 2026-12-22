import QtQml

// A stand-in for the core's `Shortcuts` (ARCHITECTURE §9.6) in the QML tests: the keys of every command,
// in the groups and columns of the approved board.
QtObject {
    id: sheet

    property var groups: all
    property string emptyText
    // "3 shortcuts" while something is searched for, else empty.
    property string countText
    property string paletteKeys: "Ctrl+K"

    property var calls: []
    readonly property var all: [
        group("Messages", 0, [["Archive", "Backspace"], ["Delete", "Delete"], ["Delete permanently", "Shift+Delete"],
            ["Move to…", "Ctrl+Shift+V"], ["Snooze…", "Ctrl+H"], ["Flag or clear the flag", "Insert"],
            ["Mark as read", "Ctrl+Q"], ["Mark as unread", "Ctrl+U"], ["Undo", "Ctrl+Z"]]),
        group("Writing", 0, [["New mail", "Ctrl+N"], ["Reply", "Ctrl+R"], ["Reply all", "Ctrl+Shift+R"], ["Forward", "Ctrl+F"]]),
        group("Go to", 1, [["Search", "Ctrl+E"], ["Inbox", "Ctrl+Shift+I"], ["Folder…", "Ctrl+Y"], ["Next message", "Ctrl+."],
            ["Previous message", "Ctrl+Shift+."], ["Focused or Other", "Ctrl+Tab"], ["Next pane", "F6"], ["Mail", "Ctrl+1"],
            ["Calendar", "Ctrl+2"]]),
        group("Folders", 1, [["New folder", "Ctrl+Shift+E"], ["Rename", "F2"]]),
        group("Selecting", 2, [["Add the next one", "Shift+Down"], ["This one on or off", "Ctrl+Space"], ["All", "Ctrl+A"],
            ["Open a conversation", "Right"], ["Menu", "Shift+F10"]]),
        group("Window", 2, [["Command palette", "Ctrl+K"], ["Folder list", "Ctrl+B"], ["Sync now", "F9"],
            ["Zoom in or out", "Ctrl++ / Ctrl+-"], ["Settings", "Ctrl+,"], ["This list", "?"]])
    ]

    function group(title: string, column: int, rows: var): var {
        return { title: title, column: column, rows: rows.map(([name, keys]) => ({ name: name, keys: keys, marks: "", note: "" })) }
    }

    function search(text: string) {
        calls = calls.concat(["search " + text])
        const wanted = text.toLowerCase()
        const found = []
        for (const one of all) {
            const rows = one.rows.filter(row => (row.name + " " + row.keys).toLowerCase().includes(wanted)
                                         || (wanted === "mark" && row.name.startsWith("Flag"))).map(row => {
                const at = row.name.toLowerCase().indexOf(wanted)
                return { name: row.name, keys: row.keys,
                         marks: at >= 0 && wanted.length > 0 ? at + "+" + wanted.length : "",
                         note: at < 0 && wanted === "mark" ? "also: mark" : "" }
            })
            if (rows.length > 0)
                found.push({ title: one.title, column: one.column, rows: rows })
        }
        groups = found
        const count = found.reduce((sum, one) => sum + one.rows.length, 0)
        countText = wanted.length === 0 || count === 0 ? "" : count === 1 ? "1 shortcut" : count + " shortcuts"
        emptyText = found.length === 0 ? "No shortcut matches “" + text + "”." : ""
    }
}
