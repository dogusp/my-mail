import QtQml

// A stand-in for the core's `Actions` (ARCHITECTURE §9.6) in the QML tests: what is selected, the
// menus' lines, the question before something final, and the folder being named. What was asked of
// it is in `calls`; `select`, `ask` and the entry lists play the core.
QtObject {
    id: actions

    property int count: 0
    property bool selecting: false
    property bool everything: false
    property string selectedText
    property string selectAllText
    property string severalText
    property string severalNote
    property var severalActions: []
    property bool asking: false
    property string questionTitle
    property string questionText
    property string questionAction
    property int editRow: -1
    property string editText
    property string editProblem
    property string dragText
    property list<string> dragFiles
    property var notes: ({ junk: false, flag: "", snooze: "", labels: false, categories: [] })

    signal accountRequested(string command, string accountId)
    signal takenBack()

    property var calls: []
    property int total: 214
    property string place: "inbox"
    property bool withReply: true
    // Folder rows that take a drop, by row.
    property var takers: ({ 11: "Projects", 10: "Clients" })

    function record(call: string) {
        calls = calls.concat([call])
    }

    function entry(group: int, command: string, text: string, keys: string): var {
        return { group: group, command: command, text: text, keys: keys, destructive: false }
    }

    function forGood(group: int, command: string, text: string, keys: string): var {
        return { group: group, command: command, text: text, keys: keys, destructive: true }
    }

    function select(messages: int) {
        count = messages
        everything = messages === total
        selecting = messages > 0
        selectedText = messages + " selected"
        selectAllText = messages > 0 && messages < total ? "Select all " + total : ""
        severalText = messages + " messages selected"
        severalNote = "5 unread · all in Inbox"
        dragText = messages > 1 ? messages + " messages" : "Budget for the offsite"
        severalActions = [
            { command: "archive", text: "Archive", keys: "Backspace", icon: "archive" },
            { command: "delete", text: "Delete", keys: "Delete", icon: "delete" },
            { command: "move", text: "Move to…", keys: "Ctrl+Shift+V", icon: "move" },
            { command: "mark-read", text: "Mark as read", keys: "Ctrl+Q", icon: "mail" },
            { command: "toggle-flag", text: "Flag", keys: "Insert", icon: "flag" },
            { command: "snooze", text: "Snooze…", keys: "Ctrl+H", icon: "snooze" },
            { command: "categories", text: "Categories…", keys: "", icon: "tag" },
            { command: "junk", text: "Mark as junk", keys: "", icon: "block" }
        ]
    }

    function ask(title: string, text: string, action: string) {
        questionTitle = title
        questionText = text
        questionAction = action
        asking = true
    }

    function mainEntries(): var {
        const line = (group, command, text, keys, icon, available) =>
            Object.assign(entry(group, command, text, keys), { icon: icon, available: available })
        return [line(0, "sync-now", "Sync now", "F9", "retry", place !== "signed-out"),
                line(0, "command-palette", "Command palette…", "Ctrl+K", "command", true),
                line(1, "automatic-replies", "Automatic replies…", "", "away", true),
                line(1, "import-export", "Import and export…", "", "save", true),
                line(2, "open-settings", "Settings", "Ctrl+,", "settings", true),
                line(2, "shortcuts", "Keyboard shortcuts", "?", "keyboard", true),
                line(3, "new-version", "Check for a new version…", "", "new-version", true),
                line(3, "about", "About my-mail", "", "info", true)]
    }

    function messageEntries(): var {
        if (place === "deleted")
            return [entry(0, "move-to-inbox", "Move to Inbox", ""), entry(0, "move", "Move to…", "Ctrl+Shift+V"),
                    forGood(1, "delete", "Delete permanently…", "Delete")]
        if (place === "archive")
            return [entry(0, "move-to-inbox", "Move to Inbox", ""), entry(0, "delete", "Delete", "Delete"),
                    entry(0, "move", "Move to…", "Ctrl+Shift+V")]
        if (place === "junk")
            return [entry(0, "not-junk", "Not junk", ""), entry(0, "move", "Move to…", "Ctrl+Shift+V"),
                    forGood(1, "delete", "Delete permanently…", "Delete")]
        if (count > 1)
            return [entry(0, "archive", "Archive " + count + " messages", "Backspace"),
                    entry(0, "delete", "Delete " + count + " messages", "Delete"),
                    entry(0, "move", "Move to…", "Ctrl+Shift+V"), entry(0, "snooze", "Snooze…", "Ctrl+H"),
                    entry(1, "mark-read", "Mark as read", "Ctrl+Q"), entry(1, "mark-unread", "Mark as unread", "Ctrl+U"),
                    entry(1, "toggle-flag", "Flag", "Insert"), entry(1, "categories", "Categories…", "")]
        const answers = withReply ? [entry(0, "reply", "Reply", "Ctrl+R"), entry(0, "reply-all", "Reply all", "Ctrl+Shift+R"),
                                     entry(0, "forward", "Forward", "Ctrl+F")] : []
        return answers.concat([
            entry(1, "archive", "Archive", "Backspace"), entry(1, "delete", "Delete", "Delete"),
            entry(1, "move", "Move to…", "Ctrl+Shift+V"), entry(1, "snooze", "Snooze…", "Ctrl+H"),
            entry(2, "mark-unread", "Mark as unread", "Ctrl+U"), entry(2, "toggle-flag", "Flag", "Insert"),
            entry(2, "flag-date", "Flag with a date…", ""), entry(2, "categories", "Categories…", ""),
            entry(3, "move-to-other", "Move to Other", ""), entry(3, "junk", "Mark as junk", "")])
    }

    function moreEntries(): var {
        return [entry(0, "categories", "Categories…", ""), entry(0, "flag-date", "Flag with a date…", ""),
                entry(1, "move-to-other", "Move to Other", ""), entry(1, "junk", "Mark as junk", ""),
                entry(2, "block-pictures", "Block pictures from Aiko", ""), entry(2, "save-as", "Save as file…", ""),
                entry(2, "view-source", "View source", "")]
    }

    // An account (100), a favourite (101), All inboxes (0) and the empty space under the folders (-1) have
    // menus of their own (DESIGN §3.24).
    function folderEntries(row: int): var {
        const resting = (one) => Object.assign(one, { available: false })
        if (row === -1)
            return [entry(0, "new-folder", "New folder in Work…", "Ctrl+Shift+E"), entry(0, "add-account", "Add an account", "")]
        if (row === 0)
            return [entry(0, "open", "Open", "Enter"), entry(0, "mark-all-read", "Mark all as read", "")]
        if (row === 100)
            return [entry(0, "collapse", "Collapse", "Left"), entry(0, "mark-all-read", "Mark all as read", ""),
                    entry(0, "new-folder", "New folder…", "Ctrl+Shift+E"),
                    entry(1, "automatic-replies", "Automatic replies…", ""), entry(1, "sign-in-again", "Sign in again", ""),
                    resting(entry(2, "move-up", "Move up", "Alt+Up")), entry(2, "move-down", "Move down", "Alt+Down"),
                    entry(3, "account-settings", "Account settings…", "")]
        if (row === 101)
            return [entry(0, "open", "Open", "Enter"), entry(0, "mark-all-read", "Mark all as read", ""),
                    resting(entry(1, "move-up", "Move up", "Alt+Up")), entry(1, "move-down", "Move down", "Alt+Down"),
                    entry(2, "show-in-account", "Show in its account", ""), entry(2, "remove-favourite", "Remove from Favourites", "")]
        if (row === 8)
            return [entry(0, "open", "Open", "Enter"), entry(0, "mark-all-read", "Mark all as read", ""),
                    forGood(0, "empty-folder", "Empty Junk Email…", ""), entry(1, "add-favourite", "Add to Favourites", "")]
        return [entry(0, "open", "Open", "Enter"), entry(0, "new-folder-inside", "New folder inside", ""),
                entry(0, "rename-folder", "Rename", "F2"), entry(0, "delete-folder", "Delete folder", "Delete"),
                entry(1, "mark-all-read", "Mark all as read", ""), entry(1, "empty-folder", "Empty folder", ""),
                entry(2, "add-favourite", "Add to Favourites", "")]
    }

    function quickActions(row: int): var {
        return [{ command: "archive", text: "Archive", keys: "Backspace", icon: "archive", on: false },
                { command: "delete", text: "Delete", keys: "Delete", icon: "delete", on: false },
                { command: "toggle-flag", text: row === 3 ? "Clear flag" : "Flag", keys: "Insert", icon: "flag", on: row === 3 }]
    }

    function runOnRow(command: string, row: int) {
        record("runOnRow " + command + " " + row)
    }
    function runOnFolder(command: string, row: int) {
        record("runOnFolder " + command + " " + row)
    }
    function setSelecting(on: bool) {
        record("setSelecting " + on)
        selecting = on
        if (!on)
            select(0)
    }
    function toggleRow(row: int) {
        record("toggleRow " + row)
        select(count + 1)
    }
    function extendTo(row: int) {
        record("extendTo " + row)
    }
    function selectAll() {
        record("selectAll")
        select(total)
    }
    function clearSelection() {
        record("clearSelection")
        select(0)
    }
    function removeCategory(name: string) {
        record("removeCategory " + name)
    }
    function answer(yes: bool) {
        record("answer " + yes)
        asking = false
    }
    function acceptEdit(name: string) {
        record("acceptEdit " + name)
        if (name === "Clients")
            editProblem = "There is already a folder called Clients here."
        else
            editRow = -1
    }
    function cancelEdit() {
        record("cancelEdit")
        editRow = -1
    }
    function beginDrag() {
        record("beginDrag")
    }
    function endDrag(went: string) {
        record(("endDrag " + went).trim())
        dragFiles = []
    }
    function canDrop(row: int): bool {
        return takers[row] !== undefined
    }
    function dropText(row: int): string {
        return "Move to " + takers[row]
    }
    function dropMarks(row: int): string {
        return "8+" + takers[row].length
    }
    function dropOn(row: int) {
        record("dropOn " + row)
    }
}
