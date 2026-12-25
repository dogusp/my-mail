import QtQml
import QtQml.Models

// A stand-in for the core's `Commands` (ARCHITECTURE §9.3) in the QML tests: one row for each key
// of each command that exists, as in M2. Like the core, `run` does what is the core's on its own
// objects (recorded in `calls`) and hands what is the window's back with `requested`.
ListModel {
    id: model

    property list<string> available: []
    property var calls: []
    // The commands whose effect is in the window.
    readonly property var windowCommands: ["toggle-folders", "main-menu", "automatic-replies", "import-export", "new-version", "about", "next-pane", "previous-pane", "open-settings",
                                           "show-mail", "show-calendar", "show-contacts", "new-event", "new-contact", "search"]

    signal requested(string commandId)

    function keysOf(commandId: string): string {
        for (let row = 0; row < count; ++row) {
            if (get(row).commandId === commandId)
                return get(row).keys
        }
        return ""
    }

    function run(commandId: string) {
        calls = calls.concat([commandId])
        if (available.includes(commandId) && windowCommands.includes(commandId))
            requested(commandId)
    }

    function fill() {
        clear()
        const all = [["toggle-folders", "Ctrl+B"], ["toggle-reading-pane", "Ctrl+Shift+B"], ["main-menu", "F10"], ["next-pane", "F6"], ["previous-pane", "Shift+F6"],
                     ["sync-now", "F9"], ["sync-now", "F5"], ["next-tab", "Ctrl+Tab"],
                     ["previous-tab", "Ctrl+Shift+Tab"], ["go-to-inbox", "Ctrl+Shift+I"],
                     ["next-message", "Ctrl+."], ["previous-message", "Ctrl+Shift+."],
                     ["open-settings", "Ctrl+,"], ["show-mail", "Ctrl+1"], ["show-calendar", "Ctrl+2"], ["show-contacts", "Ctrl+3"],
                     ["new-event", "Ctrl+Shift+A"], ["new-contact", "Ctrl+Shift+C"],
                     ["search", "Ctrl+E"], ["search", "F3"], ["zoom-in", "Ctrl++"],
                     ["zoom-in", "Ctrl+="], ["zoom-out", "Ctrl+-"], ["zoom-reset", "Ctrl+0"]]
        const names = []
        for (const [commandId, keys] of all) {
            append({ commandId: commandId, keys: keys, ready: true })
            if (!names.includes(commandId))
                names.push(commandId)
        }
        available = names
        calls = []
    }

    Component.onCompleted: fill()
}
