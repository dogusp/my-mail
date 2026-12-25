import QtQml

// Tells a key that is held from one that is pressed: a button answers the first press alone, as what comes after it may have a button in the
// same place. An X server may pass a repeat off as a press of its own while the app is busy; one that comes among repeats is one of them.
QtObject {
    id: hold

    // No finger is that quick between two presses, and no key repeats that slowly.
    readonly property int gap: 250
    property double last: 0

    function repeats(event: var): bool {
        const now = Date.now()
        if (!event.isAutoRepeat && now - last > gap)
            return false
        last = now
        return true
    }

    // The button is about to get the keyboard without the user's doing: a press that was meant for what was there before is not its own.
    function rest() {
        last = Date.now()
    }
}
