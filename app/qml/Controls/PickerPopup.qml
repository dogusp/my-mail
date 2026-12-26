import QtQuick
import QtQuick.Templates as T
import MyMail

// A small panel that asks for one thing (DESIGN §3.13): `raised`, 1 px `borderStrong`, radius 8,
// `shadowPopup`. It opens under the control it belongs to (`openUnder`), centred on it and kept
// inside the window, or at the top of the window when that control is not on screen.
//
// Focus: `initialFocusItem` gets it on opening; `Esc`, a press outside or `close()` gives it back
// to what had it before, shown when the keyboard opened the panel. Tab stays inside.
T.Dialog {
    id: control

    property Item initialFocusItem: null
    // Its hold, when it is a button that sends, deletes, answers or confirms: the second press of the pair that opened this does nothing.
    property KeyHold initialHold: null
    property alias returnFocusTo: focusKeeper.returnFocusTo
    // Whether the keyboard opened it.
    property bool openedFromKeyboard: false
    // What it asks for, for screen readers.
    required property string name

    // Opens it under `anchor`; `fromKeyboard` shows the focus it moves.
    function openUnder(anchor: Item, fromKeyboard: bool) {
        const usable = anchor && anchor.visible && anchor.Window.window
        remember(usable ? anchor.Window.window : null)
        openedFromKeyboard = fromKeyboard
        if (usable) {
            parent = anchor
            x = Qt.binding(() => parent ? Math.round((parent.width - width) / 2) : 0)
            y = Qt.binding(() => parent ? parent.height + Theme.space6 : 0)
        } else {
            openOnTop(fromKeyboard)
            return
        }
        open()
    }

    // Opens it where `openUnder` would, but in `area`: `anchor` may go while it is open (a row whose place changes), and Qt closes
    // what belongs to an item that goes.
    function openWithin(area: Item, anchor: Item, fromKeyboard: bool) {
        openUnder(anchor, fromKeyboard)
        if (parent !== anchor || area === anchor)
            return
        const at = anchor.mapToItem(area, anchor.width / 2, anchor.height)
        parent = area
        x = Qt.binding(() => Math.round(at.x - width / 2))
        y = at.y + Theme.space6
    }

    // Opens it at the top of the window, centred (the palette's place).
    function openOnTop(fromKeyboard: bool) {
        openedFromKeyboard = fromKeyboard
        parent = Qt.binding(() => T.Overlay.overlay)
        x = Qt.binding(() => parent ? Math.round((parent.width - width) / 2) : 0)
        y = Theme.paletteTop
        remember(parent ? parent.Window.window : null)
        open()
    }

    // The focus as it was: opening another panel from a menu that is closing keeps the menu's.
    function remember(window: var) {
        if (!returnFocusTo && window)
            returnFocusTo = window.activeFocusItem
    }

    function takeFocus() {
        initialHold?.rest()
        if (initialFocusItem)
            keeper.give(initialFocusItem, openedFromKeyboard ? Qt.TabFocusReason : Qt.PopupFocusReason)
    }

    // Something of the panel has it already, the item it began with or one it was moved to.
    function focusIsInside(): bool {
        const window = contentItem.Window.window
        for (let item = window ? window.activeFocusItem : null; item; item = item.parent) {
            if (item === contentItem)
                return true
        }
        return false
    }

    // Gives the focus back first (PopupFocus.leave()).
    function close() {
        keeper.close()
    }

    title: name
    padding: Theme.menuPadding
    margins: Theme.space6
    focus: true
    modal: false
    closePolicy: keeper.leaving ? T.Popup.NoAutoClose : T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutside

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)

    background: FloatingSurface {
        elevation: FloatingSurface.Popup
    }

    // As soon as the popup has the focus itself, not at the end of the fade: what is typed meanwhile
    // would be lost.
    onActiveFocusChanged: {
        if (activeFocus && !opened)
            takeFocus()
    }
    onOpened: {
        if (!focusIsInside())
            takeFocus()
    }
    // Whether it has the keys of the window; not while it fades away.
    readonly property bool engaged: keeper.engaged
    readonly property PopupFocus keeper: PopupFocus {
        id: focusKeeper

        popup: control
        reason: control.openedFromKeyboard ? Qt.TabFocusReason : Qt.PopupFocusReason
    }

    // A button of it that goes hands the keyboard on to what is next to it.
    readonly property KeyboardKeeper keyboardKeeper: KeyboardKeeper {
        // Not while it fades away: the keyboard is elsewhere by then.
        place: focusKeeper.leaving ? null : control.contentItem?.parent ?? null
    }

    enter: Transition {
        NumberAnimation {
            property: "opacity"
            from: 0
            to: 1
            duration: Theme.fadeNormal
            easing.type: Theme.easeIn
        }
    }
    exit: Transition {
        NumberAnimation {
            property: "opacity"
            from: 1
            to: 0
            duration: Theme.fadeNormal
            easing.type: Theme.easeOut
        }
    }
}
