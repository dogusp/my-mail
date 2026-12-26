import QtQuick
import MyMail

// Shows the core's toast (`Toasts`, ARCHITECTURE §9.2; DESIGN §3.8) and reports what became of
// it: its action, Dismiss, or its time running out. One at a time: a newer toast replaces the one
// showing and restarts its time.
//
// Keys: Ctrl+Z runs the toast's Undo while it shows, on the screens and dialogs that have no undo of
// their own (on the main screen it is the command `undo`, which knows the toast); F6 moves the focus into the
// toast (its action, else Dismiss) and, pressed again there, back to where it came from. When
// the toast goes while it holds the focus, the focus goes back there too.
Item {
    id: host

    required property var toasts
    readonly property alias toast: shownToast
    // Whether F6 is the main window's, which goes round its panes and this toast (DESIGN §4.1);
    // on the screens without panes the toast answers it itself.
    property bool inPaneCycle: false
    // Where the focus was before F6 brought it into the shownToast.
    property Item returnFocusTo: null

    function focusToast() {
        if (!shownToast.opened)
            return false
        const window = host.Window.window
        returnFocusTo = window ? window.activeFocusItem : null
        const target = shownToast.hasAction ? shownToast.actionButton : shownToast.dismissButton
        target.forceActiveFocus(Qt.TabFocusReason)
        return true
    }

    function leaveToast() {
        const target = returnFocusTo
        returnFocusTo = null
        if (target)
            target.forceActiveFocus(Qt.TabFocusReason)
    }

    Toast {
        id: shownToast

        objectName: "toast"
        message: host.toasts.message
        actionText: host.toasts.actionText
        secondActionText: host.toasts.secondActionText
        error: host.toasts.error
        undoable: host.toasts.undoable
        kind: host.toasts.kind
        spoken: host.toasts.spoken
        held: host.toasts.held
        serial: host.toasts.serial
        visible: host.toasts.showing

        onActionTriggered: host.toasts.act()
        onSecondActionTriggered: {
            const hadFocus = secondActionButton.activeFocus
            host.toasts.actSecond()
            // It can go alone: what is left keeps the keyboard.
            if (hadFocus && host.toasts.showing)
                actionButton.forceActiveFocus(Qt.TabFocusReason)
        }
        onDismissed: host.toasts.dismiss()
        onExpired: host.toasts.expire()
        onAboutToHide: {
            if (holdsFocus)
                host.leaveToast()
        }

        Shortcut {
            sequence: "F6"
            enabled: shownToast.holdsFocus && !host.inPaneCycle
            context: Qt.ApplicationShortcut
            onActivated: host.leaveToast()
        }
    }

    Shortcut {
        sequence: "Ctrl+Z"
        enabled: host.toasts.showing && host.toasts.undoable && !host.inPaneCycle
        context: Qt.ApplicationShortcut
        onActivated: host.toasts.act()
    }

    Shortcut {
        sequence: "F6"
        enabled: shownToast.opened && !shownToast.holdsFocus && !host.inPaneCycle
        context: Qt.ApplicationShortcut
        onActivated: host.focusToast()
    }
}
