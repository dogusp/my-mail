import QtQuick
import QtQuick.Templates as T
import MyMail

// A menu (DESIGN §3.10, the menu style for the whole app): `raised`, 1 px `borderStrong`,
// radius 8, `shadowPopup`, padding 6, rows 1 px apart, at least `menuWidth` wide (longer labels
// widen it). `Up`/`Down` move, `Home`/`End` go to the ends, `Enter` runs, `Esc` closes, and a letter jumps to the next item
// starting with it. Focus returns to where it was when the menu closes.
T.Menu {
    id: control

    // What it is a menu of, for screen readers.
    required property string name
    // The key that opened it closes it again, besides Esc (`F10` of the main menu).
    property int closeKey: 0

    implicitWidth: Math.max(Theme.menuWidth, implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)

    padding: Theme.menuPadding
    margins: Theme.space6
    overlap: 0
    focus: true
    closePolicy: keeper.leaving ? T.Popup.NoAutoClose : T.Popup.CloseOnEscape | T.Popup.CloseOnPressOutside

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
        // A long menu goes to its next line at once (DESIGN §2.8 has no movement for it).
        highlightMoveDuration: 0
        interactive: Window.window ? contentHeight + control.topPadding + control.bottomPadding
                                     > Window.window.height : false
        clip: true
        spacing: Theme.menuGap
        currentIndex: control.currentIndex
        keyNavigationEnabled: false
        // Until an item is chosen it has the keys; then they come up to it from the item.
        focus: true

        HoverHandler {
            onPointChanged: {
                const at = point.scenePosition
                if (!hovered)
                    return
                if (control.rested !== null && (control.rested.x !== at.x || control.rested.y !== at.y))
                    control.keysLead = false
                control.rested = at
            }
        }

        Keys.onPressed: (event) => {
            control.keysLead = true
            // A key that comes while the menu still fades in counts from the first item too.
            control.startAtFirst()
            event.accepted = control.goWithKey(event.key, event.modifiers)
        }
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

    // Gives the focus back first (PopupFocus.leave()).
    function close() {
        keeper.close()
    }

    // Opened from the keyboard, the first enabled item has the (shown) focus, so the arrows,
    // Enter and first letters work at once; opened with the pointer, nothing is highlighted.
    function openFromKeyboard() {
        focusFirstItem = true
        open()
    }

    // With the keys the pointer rests wherever it was, perhaps where the menu opens or its lines scroll by. It
    // takes the line from the keys only when it moves; Qt alone would give it the one that comes to lie under it.
    property bool keysLead: false
    property var rested: null

    // Set by openFromKeyboard() until the menu is open (the popup sets its own focus first).
    property bool focusFirstItem: false

    onOpened: startAtFirst()

    function startAtFirst() {
        if (!focusFirstItem)
            return
        focusFirstItem = false
        goTo(-1, 1)
    }

    // To the next item after `from` that can be chosen, `step` by `step`, round the ends.
    function goTo(from: int, step: int) {
        for (let tried = 0, index = from; tried < count; ++tried) {
            index = (index + step + count) % count
            const item = itemAt(index) as T.MenuItem
            if (item && item.visible && item.enabled) {
                focusItem(index, item)
                return
            }
        }
    }

    function focusItem(index: int, item: T.MenuItem) {
        // Setting the index focuses the item with Qt.OtherFocusReason; the keyboard moved it, so the
        // focus shows.
        currentIndex = index
        item.forceActiveFocus(Qt.TabFocusReason)
        item.focusReason = Qt.TabFocusReason
    }

    // Up and Down are Qt's. Home and End go to the ends, Tab and Shift+Tab to the next and the one before:
    // the focus stays in the menu.
    function goWithKey(key: int, modifiers: int): bool {
        const plain = modifiers === Qt.NoModifier || modifiers === Qt.KeypadModifier
        if (key === Qt.Key_Home && plain)
            goTo(-1, 1)
        else if (key === Qt.Key_End && plain)
            goTo(count, -1)
        else if (key === Qt.Key_Tab && plain)
            goTo(currentIndex, 1)
        else if (key === Qt.Key_Backtab)
            goTo(currentIndex < 0 ? count : currentIndex, -1)
        else if (closeKey !== 0 && key === closeKey && plain)
            close()
        else
            return false
        return true
    }
    // What had the focus when it opened gets it back when it closes, shown when the keyboard
    // opened the menu.
    property alias returnFocusTo: focusKeeper.returnFocusTo
    property bool openedFromKeyboard: false

    onAboutToShow: {
        const window = parent ? parent.Window.window : null
        returnFocusTo = window ? window.activeFocusItem : null
        openedFromKeyboard = keysLead = focusFirstItem
        rested = null
    }
    onClosed: focusFirstItem = false

    // Whether it has the keys of the window; not while it fades away.
    readonly property bool engaged: keeper.engaged
    readonly property PopupFocus keeper: PopupFocus {
        id: focusKeeper

        popup: control
        reason: control.openedFromKeyboard ? Qt.TabFocusReason : Qt.PopupFocusReason
    }

    // First letters jump (DESIGN §4.1, menus only): to the next enabled item after the current
    // one whose text starts with the letter typed. The items pass the letters here.
    function jumpTo(letter: string): bool {
        const wanted = letter.toLocaleLowerCase()
        for (let step = 1; step <= count; ++step) {
            const index = (currentIndex + step + count) % count
            const item = itemAt(index) as T.MenuItem
            if (item && item.enabled && item.text.toLocaleLowerCase().startsWith(wanted)) {
                focusItem(index, item)
                return true
            }
        }
        return false
    }

    // Qt gives the menu the PopupMenu role.
    readonly property PopupName spokenName: PopupName {
        popup: control
        name: control.name
    }
}
