import QtQml
import QtQuick

// Two things that stand beside each other, and in a narrow window one after the other (DESIGN §3.44): a list and
// what is chosen in it. It draws nothing: a view shows its first part while `firstShown`, its second while
// `secondShown`, and its arrow, `Esc` and `Alt+Left` call `back()` while `canGoBack`.
//
// The keyboard goes with it: to the second part when that is opened, and back to what it was opened from. When the
// window gets narrow, the part that has the keyboard stays, or had it before a menu, a card or a dialog over them took
// it; when it gets wide again, both are there. The part that stays is not hidden for a moment either.
QtObject {
    id: steps

    // There is room for one of them only.
    property bool narrow: false
    // The second part, and what both are in: where the keyboard is in it counts, and nothing outside.
    property Item secondPart: null
    property Item area: null
    // The second part is what is open for another reason: something over it was opened with the pointer.
    property bool onSecond: false
    readonly property alias opened: state.opened
    readonly property bool firstShown: !state.single || !state.opened
    readonly property bool secondShown: !state.single || state.opened
    readonly property bool canGoBack: state.single && state.opened

    // The keyboard goes to the second part, or to the first when what led away from it is gone.
    signal secondEntered(int reason)
    signal firstEntered(int reason)

    // The second part stands there; the keyboard stays where it is.
    function show() {
        state.opened = narrow
        state.last = true
        state.from = null
    }

    // The second part, with the keyboard. `from` is what led there, or null.
    function open(from: Item, reason: int) {
        state.opened = narrow
        state.last = true
        state.from = from
        secondEntered(reason)
    }

    // One step back; false when the first part is there already.
    function back(reason: int): bool {
        if (!canGoBack)
            return false
        const from = state.from
        state.last = false
        state.opened = false
        state.from = null
        if (from && from.visible && from.enabled)
            from.forceActiveFocus(reason)
        else
            firstEntered(reason)
        return true
    }

    // As it begins: the first part. The keyboard stays where it is.
    function reset() {
        state.last = false
        state.opened = false
        state.from = null
    }

    onNarrowChanged: layOut()
    Component.onCompleted: layOut()

    // In this order: between the two steps both parts are there.
    function layOut() {
        if (narrow === state.single)
            return
        state.from = null
        if (narrow)
            state.opened = onSecond || state.last
        state.single = narrow
        if (!narrow)
            state.opened = false
    }

    readonly property Item focusItem: area ? area.Window.activeFocusItem : null
    onFocusItemChanged: {
        let second = false
        for (let at = focusItem; at; at = at.parent) {
            if (at === secondPart)
                second = true
            if (at === area) {
                state.last = second
                return
            }
        }
    }

    readonly property QtObject kept: QtObject {
        id: state

        // They stand one after the other.
        property bool single: false
        property bool opened: false
        // The keyboard was in the second part last.
        property bool last: false
        property Item from: null
    }
}
