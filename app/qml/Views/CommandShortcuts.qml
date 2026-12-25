pragma ComponentBehavior: Bound

import QtQuick
import QtQml.Models

// The window's shortcuts, from the core's command list (ARCHITECTURE §9.1, §9.3): one Shortcut for
// each key the core gives a command, enabled while the command can run. A key's meaning is
// decided once, in Rust; this only hears it.
Instantiator {
    id: shortcuts

    required property var commands
    property bool listening: true
    // Keys that mean something else where the keyboard is now.
    property list<string> taken: []

    // The key of a command was pressed.
    signal used(string commandId)

    model: commands
    delegate: Shortcut {
        required property string commandId
        required property string keys
        required property bool ready

        sequences: [keys]
        enabled: ready && shortcuts.listening && !shortcuts.taken.includes(keys)
        onActivated: {
            shortcuts.used(commandId)
            shortcuts.commands.run(commandId)
        }
    }
}
