import QtQuick
import QtQuick.Templates as T
import MyMail

// A menu (DESIGN §3.10, the menu style for the whole app): `raised`, 1 px `borderStrong`,
// radius 8, `shadowPopup`, padding 6, rows 1 px apart, at least `menuWidth` wide (longer labels
// widen it). `Up`/`Down` move, `Enter` runs, `Esc` closes, and a letter jumps to the next item
// starting with it. Focus returns to where it was when the menu closes.
T.Menu {
    id: control

    implicitWidth: Math.max(Theme.menuWidth, implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)

    padding: Theme.menuPadding
    margins: 0
    overlap: 0
    focus: true
    closePolicy: T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutside

    delegate: MenuItem {}

    contentItem: ListView {
        // As wide as the widest item (at least `menuWidth`, see above).
        implicitWidth: {
            let widest = 0
            for (let index = 0; index < control.count; ++index) {
                const item = control.itemAt(index)
                if (item)
                    widest = Math.max(widest, item.implicitWidth)
            }
            return widest
        }
        implicitHeight: contentHeight
        model: control.contentModel
        interactive: Window.window ? contentHeight + control.topPadding + control.bottomPadding
                                     > Window.window.height : false
        clip: true
        spacing: Theme.menuGap
        currentIndex: control.currentIndex
        keyNavigationEnabled: false

    }

    background: FloatingSurface {
        implicitWidth: Theme.menuWidth
        elevation: FloatingSurface.Popup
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

    // Opened from the keyboard, the first enabled item has the (shown) focus, so the arrows,
    // Enter and first letters work at once; opened with the pointer, nothing is highlighted.
    function openFromKeyboard() {
        focusFirstItem = true
        open()
    }

    // Set by openFromKeyboard() until the menu is open (the popup sets its own focus first).
    property bool focusFirstItem: false

    onOpened: {
        if (!focusFirstItem)
            return
        focusFirstItem = false
        for (let index = 0; index < count; ++index) {
            const item = itemAt(index) as T.MenuItem
            if (item && item.enabled) {
                // Setting the index focuses the item with Qt.OtherFocusReason; the keyboard
                // moved it, so the focus shows.
                currentIndex = index
                item.forceActiveFocus(Qt.TabFocusReason)
                item.focusReason = Qt.TabFocusReason
                return
            }
        }
    }
    // What had the focus when it opened gets it back when it closes, shown when the keyboard
    // opened the menu.
    property Item returnFocusTo: null
    property bool openedFromKeyboard: false

    onAboutToShow: {
        const window = parent ? parent.Window.window : null
        returnFocusTo = window ? window.activeFocusItem : null
        openedFromKeyboard = focusFirstItem
    }
    onClosed: {
        focusFirstItem = false
        const target = returnFocusTo
        returnFocusTo = null
        if (!target)
            return
        const reason = openedFromKeyboard ? Qt.TabFocusReason : Qt.PopupFocusReason
        target.forceActiveFocus(reason)
        const focused = target as T.Control
        if (focused)
            focused.focusReason = reason
    }

    // First letters jump (DESIGN §4.1, menus only): to the next enabled item after the current
    // one whose text starts with the letter typed. The items pass the letters here.
    function jumpTo(letter: string): bool {
        const wanted = letter.toLocaleLowerCase()
        for (let step = 1; step <= count; ++step) {
            const index = (currentIndex + step + count) % count
            const item = itemAt(index) as T.MenuItem
            if (item && item.enabled && item.text.toLocaleLowerCase().startsWith(wanted)) {
                // Setting the index focuses the item with Qt.OtherFocusReason; the keyboard
                // moved it, so the focus shows.
                currentIndex = index
                item.forceActiveFocus(Qt.TabFocusReason)
                item.focusReason = Qt.TabFocusReason
                return true
            }
        }
        return false
    }

    // Qt gives the menu the PopupMenu role.
}
