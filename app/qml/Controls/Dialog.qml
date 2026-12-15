import QtQuick
import QtQuick.Templates as T
import MyMail

// The modal dialog frame of DESIGN §3.9, shared by every dialog: `pane`, 1 px `borderStrong`,
// radius 12, `shadowDialog`, on `scrimTint` + `scrim`; a 52 px header with the title
// (`textHeading`) and a Close button. `preferredWidth` × `preferredHeight` is its size; in a
// smaller window it shrinks to the window less `dialogMargin` on every side. It sits centred,
// 10 px above the middle.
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
    // What had the focus when it opened, and gets it back on close.
    property Item returnFocusTo: null
    // Whether the keyboard opened it (the focus it moves is then shown).
    property bool keyboardFocus: false
    // How it was last closed: from the keyboard (`Esc`) or with the pointer (Close).
    property bool closedFromKeyboard: true
    readonly property alias closeButton: closeButton

    function openFromKeyboard() {
        keyboardFocus = true
        open()
    }

    function openFromPointer() {
        keyboardFocus = false
        open()
    }

    parent: T.Overlay.overlay
    modal: true
    focus: true
    closePolicy: T.Popup.CloseOnEscape
    padding: 0
    spacing: 0

    // The room the window leaves it.
    readonly property int roomWidth: parent ? parent.width - 2 * Theme.dialogMargin : 0
    readonly property int roomHeight: parent ? parent.height - 2 * Theme.dialogMargin : 0

    width: Math.min(preferredWidth > 0 ? preferredWidth : implicitWidth, roomWidth)
    height: Math.min(preferredHeight > 0 ? preferredHeight : implicitHeight, roomHeight)
    x: parent ? Math.round((parent.width - width) / 2) : 0
    y: parent ? Math.max(Theme.dialogMargin,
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
    }
    onOpened: {
        if (initialFocusItem)
            initialFocusItem.forceActiveFocus(keyboardFocus ? Qt.TabFocusReason : Qt.PopupFocusReason)
    }
    onClosed: {
        const reason = closedFromKeyboard && keyboardFocus ? Qt.TabFocusReason : Qt.PopupFocusReason
        // What had the focus may be gone meanwhile (a page the window no longer shows): the
        // window's content takes it then, so Tab starts from the window again.
        if (returnFocusTo && !returnFocusTo.visible) {
            // The content is a focus scope and would hand the focus back to the hidden item.
            returnFocusTo.focus = false
            const window = parent ? parent.Window.window : null
            returnFocusTo = window ? window.contentItem : null
        }
        if (returnFocusTo) {
            returnFocusTo.forceActiveFocus(reason)
            // Qt may have given the focus back already, with its own reason.
            const control = returnFocusTo as T.Control
            if (control)
                control.focusReason = reason
        }
        returnFocusTo = null
    }

    header: Rectangle {
        implicitHeight: Theme.dialogHeaderHeight
        implicitWidth: heading.implicitWidth + Theme.dialogHeaderPaddingLeft
                       + Theme.dialogHeaderPaddingRight + closeButton.implicitWidth
        color: Theme.none

        Label {
            id: heading

            objectName: "dialogTitle"
            anchors.left: parent.left
            anchors.leftMargin: Theme.dialogHeaderPaddingLeft
            anchors.right: closeButton.left
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Heading
            text: control.title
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
