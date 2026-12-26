import QtQuick
import QtQuick.Templates as T

// Keeps the keyboard where it can be seen. A button that hides itself keeps it in Qt, and does the same once more with the next `Space`; one
// that is taken away leaves it nowhere. Here it goes on to the nearest stop in `place`: what stands where that one was, what comes next, or
// what came before. `left` says that there is none, for the owner to find another place (DESIGN §4.3).
//
// It comes last: whoever moves the keyboard at once, or with one `Qt.callLater`, has done so by then and it does nothing. A press that
// was meant for what is gone doesn't press what has the keyboard now (`takeKeys`).
QtObject {
    id: keeper

    // What it looks after; what is around it is no concern of its own.
    // None: it looks after nothing for now.
    required property Item place
    onPlaceChanged: {
        if (place)
            return
        held = false
        last = null
    }
    // Whether another stop in it will do. Where the owner has one place for all that goes, it is always told.
    property bool nearby: true

    signal left(int reason)

    readonly property Item focused: place?.Window.activeFocusItem ?? null

    // What in it has the keyboard, or had it last.
    property Item last: null
    property bool held: false
    // What that is in, from the inside out, and as which child: the way back when it is gone for good.
    property list<Item> homes
    property var places: []

    onFocusedChanged: {
        if (isIn(focused)) {
            last = focused
            held = true
            remember()
        } else if (held) {
            Qt.callLater(keeper.wait)
        }
    }

    readonly property Connections hiding: Connections {
        target: keeper.last

        function onVisibleChanged() {
            // The keeper can go with what it looks after.
            if (keeper?.held)
                Qt.callLater(keeper.wait)
        }
    }

    // All of it was put away for a moment, as while another message is read: what went meanwhile is looked at once it is back.
    readonly property Connections coming: Connections {
        target: keeper.place

        function onVisibleChanged() {
            if (keeper?.held && keeper.place.visible)
                Qt.callLater(keeper.wait)
        }
    }

    function isIn(item: Item): bool {
        for (let one = item?.parent ?? null; one; one = one.parent) {
            if (one === place)
                return true
        }
        return false
    }

    function isAround(item: Item): bool {
        for (let one = place; one; one = one.parent) {
            if (one === item)
                return true
        }
        return false
    }

    function remember() {
        const above = []
        const at = []
        for (let one = last; one !== place; one = one.parent) {
            const siblings = one.parent.children
            let index = 0
            while (index < siblings.length && siblings[index] !== one)
                ++index
            above.push(one.parent)
            at.push(index)
        }
        homes = above
        places = at
    }

    // One turn more than everybody else.
    function wait() {
        Qt.callLater(keeper.look)
    }

    function look() {
        if (!held || !place || isIn(focused) && focused.visible)
            return
        const gone = !last || !last.visible || !last.Window.window
        // It is nowhere, on something nobody sees, or fell back to what is around.
        const fell = !focused || !focused.visible || isAround(focused)
        if (!gone) {
            // The window is not in front, or the button is off for a moment: Qt gives it back.
            if (!fell)
                held = false
            return
        }
        if (fell && !place.parent?.visible)
            return
        const control = last as T.Control
        const reason = control?.activeFocus ? control.focusReason : Qt.TabFocusReason
        const next = fell && nearby && place.visible ? nearest() : null
        held = false
        last = null
        if (next?.takeKeys)
            next.takeKeys(reason)
        else if (next)
            next.forceActiveFocus(reason)
        else if (fell)
            left(reason)
    }

    function nearest(): var {
        let from = last?.Window.window ? last : null
        for (let step = 0; !from && step < homes.length; ++step) {
            const home = homes[step]
            if (!home?.visible || !home.Window.window)
                continue
            // All of a line may have been made anew: the same way down leads to what stands there now.
            let now = null
            for (let down = step; down >= 0; --down) {
                const within = now ?? home
                const next = within.children[Math.min(places[down], within.children.length - 1)] ?? null
                if (!next)
                    break
                now = next
                if (now.activeFocusOnTab && now.visible && now.enabled)
                    return now
            }
            from = now ?? home
        }
        if (!from)
            return null
        for (const forward of [true, false]) {
            const next = from.nextItemInFocusChain(forward)
            // Where there is no stop at all, Qt gives something that is none.
            if (next && next !== last && next.activeFocusOnTab && next.visible && next.enabled && isIn(next))
                return next
        }
        return null
    }
}
