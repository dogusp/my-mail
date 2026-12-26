import QtQuick
import QtQuick.Templates as T
import MyMail

// The keyboard of a popup that closes. The fade is only to be looked at: the focus goes back to
// `returnFocusTo` as the popup begins to close, shown with the ring for `reason`, and from then
// on (`leaving`) the popup holds up neither keys nor shortcuts, so what is typed right after `Esc`
// arrives where it is meant.
QtObject {
    id: keeper

    required property T.Popup popup
    // What had the focus when it opened.
    property Item returnFocusTo: null
    // The popup that was in, when it was in one: a button can be gone by the time the popup above it closes, and the keyboard must not
    // fall behind a dialog that is still open.
    property Item home: null
    property bool hadOne: false
    onReturnFocusToChanged: {
        if (!returnFocusTo)
            return
        hadOne = true
        home = popupOf(returnFocusTo)
    }

    function popupOf(target: Item): Item {
        const overlay = target.T.Overlay.overlay
        for (let one = target; one; one = one.parent) {
            if (overlay && one.parent === overlay)
                return one
        }
        return null
    }
    property int reason: Qt.PopupFocusReason
    property bool leaving: false
    // One step back inside the popup, before `Esc` closes it: returns whether there was one.
    property var stepBack: null
    // It is open and has the keys: the shortcuts of the window wait.
    readonly property bool engaged: popup.visible && !leaving

    // Something else took the focus already: a panel that a line of a menu opened.
    function taken(window: var, target: Item): bool {
        const now = window ? window.activeFocusItem : null
        if (!now || now === target || now === window.contentItem)
            return false
        const own = popup.contentItem ? popup.contentItem.parent : null
        for (let item = now; item; item = item.parent) {
            if (item === own)
                return false
        }
        // A scope that the focus only falls back to.
        return !(own && isAbove(now, own))
    }

    // Gives `target` the focus as the popup opens. Opened once more, Qt has put the focus back there by itself, and its reason would stay:
    // the ring wouldn't show for the keyboard.
    function give(target: Item, why: int) {
        target.forceActiveFocus(why)
        const control = target as T.Control
        if (control && control.activeFocus)
            control.focusReason = why
    }

    // Something in the popup has the focus already, not only the popup itself.
    function isInside(): bool {
        const window = item ? item.Window.window : null
        const now = window ? window.activeFocusItem : null
        for (let one = now; one; one = one.parent) {
            if (one === item)
                return now !== item
        }
        return false
    }

    function isAbove(item: Item, below: Item): bool {
        for (let one = below.parent; one; one = one.parent) {
            if (one === item)
                return true
        }
        return false
    }

    // What had the focus, when it is not to be seen any more.
    property Item hidden: null
    // Where the focus is while the popup fades, and where Qt puts it at the end.
    property Item last: null
    property Item moved: null
    // The popup said that it is hidden: Qt has done that.
    property bool ended: false
    // Why `last` has it: that says whether the ring shows, and is another as soon as the focus is gone.
    property int lastReason: Qt.OtherFocusReason

    function noteReason() {
        const control = last as T.Control
        lastReason = control ? control.focusReason : reason
    }

    readonly property Connections moves: Connections {
        target: keeper?.leaving && keeper.popup.parent ? keeper.popup.parent.Window.window : null

        function onActiveFocusItemChanged() {
            // The popup, or the window, is being destroyed.
            if (!keeper)
                return
            const window = target as Window
            if (!window)
                return
            // Out of the window and not yet said to be hidden: this is Qt's own doing (see `onClosed`).
            const own = keeper.popup.contentItem ? keeper.popup.contentItem.parent : null
            if (own && own.parent) {
                keeper.last = window.activeFocusItem
                keeper.noteReason()
            } else if (!keeper.ended) {
                keeper.moved = window.activeFocusItem
            }
        }
    }

    // `from` had the focus and is not shown any more: the nearest scope above it that is shown takes it. The
    // scopes between them are hidden too, and the outermost must let go, or the focus would only fall back
    // through it to `from`.
    function leaveHidden(from: Item) {
        let outermost = null
        let scope = from
        while (scope && !(scope.visible && (scope.focus || scope as FocusScope))) {
            if (!scope.visible && scope.focus)
                outermost = scope
            scope = scope.parent
        }
        if (outermost)
            outermost.focus = false
        if (!scope)
            return
        // The content of a window is a scope, and the popup is in it: while the popup has its focus, asking
        // for it changes nothing.
        if (item && isAbove(scope, item))
            item.focus = false
        scope.forceActiveFocus(reason)
    }

    function giveBack() {
        const window = popup.parent ? popup.parent.Window.window : null
        const target = returnFocusTo
        const around = home
        // Out of the window, it is only waiting to be deleted.
        const isGone = hadOne && !target?.Window.window
        returnFocusTo = null
        home = null
        hadOne = false
        if (isGone && around?.visible && !taken(window, around)) {
            around.forceActiveFocus(reason)
            return
        }
        if (!target || taken(window, target))
            return
        // It may be gone meanwhile (a page the window no longer shows).
        if (!target.visible) {
            hidden = target
            leaveHidden(target)
            return
        }
        target.forceActiveFocus(reason)
        // Qt may have given the focus back already, with its own reason.
        const control = target as T.Control
        if (control)
            control.focusReason = reason
    }

    readonly property Connections reasons: Connections {
        target: keeper.last as T.Control

        function onFocusReasonChanged() {
            if (keeper?.last?.activeFocus)
                keeper.noteReason()
        }
    }

    // Qt takes the focus out of a popup that has it as it begins to close, by way of the window, and at the
    // end of the fade gives it to the window's content, behind any dialog that is open. It does neither for a
    // popup without the focus: so the focus goes back first, and the popup closes then. Every way of closing
    // that starts here or with a key comes this way (`close()` of the popups, `Esc`, a line of a menu).
    function leave() {
        if (!popup.visible || leaving)
            return
        begin()
        giveBack()
    }

    function close() {
        leave()
        // Qt's own ways: writing `visible` would break a binding that shows the popup.
        const dialog = popup as T.Dialog
        const menu = popup as T.Menu
        if (dialog)
            dialog.reject()
        else if (menu)
            menu.dismiss()
        else
            popup.visible = false
    }

    function begin() {
        leaving = true
        last = null
        moved = null
        ended = false
    }

    // `Esc` reaches the popup's own item last, after all that is in it.
    readonly property Item item: popup.contentItem ? popup.contentItem.parent : null
    readonly property Connections keys: Connections {
        target: keeper.item?.Keys ?? null

        function onEscapePressed(event) {
            if (!keeper.leaving && keeper.stepBack?.()) {
                event.accepted = true
                return
            }
            const closes = !keeper.leaving && (keeper.popup.closePolicy & T.Popup.CloseOnEscape)
            event.accepted = closes
            if (closes)
                keeper.close()
        }
    }

    readonly property Connections watch: Connections {
        target: keeper.popup

        // Opened again while it was fading.
        function onAboutToShow() {
            keeper.leaving = false
        }
        function onAboutToHide() {
            // A press outside: Qt closes it by itself.
            if (!keeper.leaving) {
                keeper.begin()
                keeper.giveBack()
            }
            keeper.popup.focus = true
        }
        // Open, it does not need to ask for the focus any more, and a popup that does not ask is not
        // robbed of it on the way out: `aboutToHide` comes while it is still inside.
        function onOpened() {
            keeper.popup.focus = false
        }
        function onVisibleChanged() {
            keeper.ended = !keeper.popup.visible
        }
        function onClosed() {
            keeper.leaving = false
            // At the end of the fade Qt gives the focus to what had it, seen or not.
            const hidden = keeper.hidden
            const window = keeper.popup.parent ? keeper.popup.parent.Window.window : null
            const now = window ? window.activeFocusItem : null
            if (now && !now.visible)
                keeper.leaveHidden(now)
            keeper.hidden = null
            // Or, from a menu in a dialog that was open before, to the window behind the dialog.
            const last = keeper.last
            if (!hidden && last && last.visible && keeper.moved && keeper.moved.activeFocus)
                last.forceActiveFocus(keeper.lastReason)
            keeper.last = null
            keeper.moved = null
        }
    }
}
