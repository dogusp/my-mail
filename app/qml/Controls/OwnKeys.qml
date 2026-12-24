pragma Singleton

import QtQuick
import MyMail

// The keys a Mac has beside those every system has (DESIGN §4.7), for the places that handle keys themselves: its keyboards
// have no Menu key, and the key named "delete" there is what Qt calls Backspace. Elsewhere all of it is false.
QtObject {
    readonly property bool mac: Session.system === "macos"

    function enter(event: var): bool {
        return event.key === Qt.Key_Return || event.key === Qt.Key_Enter
    }

    // ⌃↩: the menu of what the keys are on.
    function opensMenu(event: var): bool {
        return mac && enter(event) && event.modifiers === Qt.MetaModifier
    }

    // ⌘↩: this one is chosen or not.
    function chooses(event: var): bool {
        return mac && enter(event) && event.modifiers === Qt.ControlModifier
    }

    // ⌫.
    function deletes(event: var): bool {
        return mac && event.key === Qt.Key_Backspace && event.modifiers === Qt.NoModifier
    }

    // ⌥⇧⌘V: without its formatting.
    function pastesPlain(event: var): bool {
        return mac && event.key === Qt.Key_V
            && event.modifiers === (Qt.ControlModifier | Qt.ShiftModifier | Qt.AltModifier)
    }
}
