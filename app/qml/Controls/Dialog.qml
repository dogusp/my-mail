import QtQuick
import QtQuick.Templates as T
import MyMail

// The modal dialog frame of DESIGN §3.9, shared by every dialog: `pane`, 1 px `borderStrong`,
// radius 12, `shadowDialog`, on `scrimTint` + `scrim`; a 52 px header with the title
// (`textHeading`) and a Close button. `preferredWidth` × `preferredHeight` is its size; in a
// smaller window it shrinks to the window less `dialogMargin` on every side (`dialogMarginNarrow` where there is one pane at
// a time, §3.44). It sits centred, 10 px above the middle. Inside a page of it (`backText`) the header has the arrow
// back and the name of what it leads to; `Esc` and `Alt+Left` go there too.
//
// Focus (DESIGN §4.3, §5): it traps `Tab` (the window behind is inert), gives focus to
// `initialFocusItem` when it opens, closes on `Esc`, and gives focus back to what had it when
// it opened. Opened from the keyboard (`openFromKeyboard()`), the focus it sets and returns is
// shown with the ring; opened with the pointer, it is not.
T.Dialog {
    id: control

    // The size it asks for; 0 takes the content's own size.
    property int preferredWidth: 0
    property int preferredHeight: 0
    // What gets the focus when it opens.
    property Item initialFocusItem: null
    // Its hold, when it is a button that sends, deletes, answers or confirms: the second press of the pair that opened this does nothing.
    property KeyHold initialHold: null
    // What had the focus when it opened, and gets it back on close.
    property alias returnFocusTo: focusKeeper.returnFocusTo
    // Whether the keyboard opened it (the focus it moves is then shown).
    property bool keyboardFocus: false
    // How it was last closed: from the keyboard (`Esc`) or with the pointer (Close).
    property bool closedFromKeyboard: true
    readonly property alias closeButton: closeButton
    readonly property alias backButton: backButton
    // What the arrow in the header goes back to; empty without one.
    property string backText

    // Back was asked for: with the keyboard, shown with the ring, or with the pointer.
    signal backRequested(int reason)

    function openFromKeyboard() {
        keyboardFocus = true
        open()
    }

    function openFromPointer() {
        keyboardFocus = false
        open()
    }

    // Gives the focus back first (PopupFocus.leave()).
    function close() {
        keeper.close()
    }

    parent: T.Overlay.overlay
    modal: !keeper.leaving
    focus: true
    closePolicy: keeper.leaving ? T.Popup.NoAutoClose : T.Popup.CloseOnEscape
    padding: 0
    spacing: 0

    // The room the window leaves it.
    readonly property bool narrow: parent ? parent.width < Theme.onePaneBelow : false
    readonly property int margin: narrow ? Theme.dialogMarginNarrow : Theme.dialogMargin
    readonly property int roomWidth: parent ? parent.width - 2 * margin : 0
    readonly property int roomHeight: parent ? parent.height - 2 * margin : 0

    width: Math.min(preferredWidth > 0 ? preferredWidth : implicitWidth, roomWidth)
    height: Math.min(preferredHeight > 0 ? preferredHeight : implicitHeight, roomHeight)
    x: parent ? Math.round((parent.width - width) / 2) : 0
    y: parent ? Math.max(margin,
                         Math.round((parent.height - height) / 2) - Theme.space10) : 0

    implicitWidth: Math.max(implicitBackgroundWidth + leftInset + rightInset,
                            implicitContentWidth + leftPadding + rightPadding,
                            implicitHeaderWidth)
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding
                             + (implicitHeaderHeight > 0 ? implicitHeaderHeight + spacing : 0))

    onAboutToShow: {
        const window = parent ? parent.Window : null
        returnFocusTo = window ? window.activeFocusItem : null
        closedFromKeyboard = true
        focusTaken = false
    }
    // As soon as the dialog has the focus itself, not at the end of the fade: a key pressed meanwhile would
    // be lost, or the focus taken back from where it had moved it.
    onActiveFocusChanged: {
        if (activeFocus && !opened && !keeper.leaving)
            takeFocus()
    }
    // Not a second time at the end of the fade: a menu opened from the dialog meanwhile has the keys then.
    property bool focusTaken: false
    onOpened: {
        if (!focusTaken && !keeper.isInside())
            takeFocus()
    }

    function takeFocus() {
        focusTaken = true
        initialHold?.rest()
        if (initialFocusItem)
            keeper.give(initialFocusItem, keyboardFocus ? Qt.TabFocusReason : Qt.PopupFocusReason)
    }
    // Whether it has the keys of the window; not while it fades away.
    readonly property bool engaged: keeper.engaged
    readonly property PopupFocus keeper: PopupFocus {
        id: focusKeeper

        popup: control
        stepBack: () => {
            if (control.backText.length === 0)
                return false
            control.backRequested(Qt.TabFocusReason)
            return true
        }
        reason: control.closedFromKeyboard && control.keyboardFocus ? Qt.TabFocusReason : Qt.PopupFocusReason
    }

    // A button of it that goes hands the keyboard on to what is next to it.
    readonly property KeyboardKeeper keyboardKeeper: KeyboardKeeper {
        // Not while it fades away: the keyboard is elsewhere by then.
        place: focusKeeper.leaving ? null : control.contentItem?.parent ?? null
    }

    Shortcut {
        sequence: "Alt+Left"
        enabled: control.engaged && control.backText.length > 0
        onActivated: control.backRequested(Qt.ShortcutFocusReason)
    }
    Shortcut {
        // The Mac's way back (DESIGN §4.7).
        sequence: "Ctrl+["
        enabled: OwnKeys.mac && control.engaged && control.backText.length > 0
        onActivated: control.backRequested(Qt.ShortcutFocusReason)
    }

    header: Rectangle {
        implicitHeight: Theme.dialogHeaderHeight
        implicitWidth: heading.implicitWidth + Theme.dialogHeaderPaddingLeft
                       + Theme.dialogHeaderPaddingRight + closeButton.implicitWidth
        color: Theme.none

        IconButton {
            id: backButton

            objectName: "dialogBack"
            anchors.left: parent.left
            anchors.leftMargin: Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            visible: control.backText.length > 0
            iconName: "chevron-left"
            text: "Back to " + control.backText
            shortcut: "Esc"
            onClicked: control.backRequested(visualFocus ? Qt.TabFocusReason : Qt.OtherFocusReason)
        }

        Label {
            id: heading

            objectName: "dialogTitle"
            anchors.left: backButton.visible ? backButton.right : parent.left
            anchors.leftMargin: backButton.visible ? Theme.space4 : Theme.dialogHeaderPaddingLeft
            anchors.right: closeButton.left
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Heading
            text: control.backText.length > 0 ? control.backText : control.title
            elide: Text.ElideRight
            Accessible.role: Accessible.Heading
        }

        IconButton {
            id: closeButton

            objectName: "dialogClose"
            anchors.right: parent.right
            anchors.rightMargin: Theme.dialogHeaderPaddingRight
            anchors.verticalCenter: parent.verticalCenter
            iconName: "window-close"
            iconSize: Theme.iconSm
            text: "Close"
            onClicked: {
                control.closedFromKeyboard = false
                control.close()
            }
        }

        // The line under the header.
        Rectangle {
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            height: Theme.borderWidth
            color: Theme.border
        }
    }

    background: FloatingSurface {
        elevation: FloatingSurface.Dialog
    }

    // The window behind dims toward its own ground, then darkens.
    T.Overlay.modal: Item {
        Rectangle {
            anchors.fill: parent
            color: Theme.scrimTint
        }
        Rectangle {
            anchors.fill: parent
            color: Theme.scrim
        }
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

    // Qt gives the dialog the Dialog role and its title as the accessible name.
}
