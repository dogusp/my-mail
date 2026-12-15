import QtQuick
import QtQuick.Templates as T
import MyMail

// A toast (DESIGN §3.8): bottom centre of the window, `toastBottom` from its edge, above
// everything including an open dialog and its scrim. `raised`, 1 px `borderStrong`, radius 8,
// `shadowPopup`; padding 10 10 10 16 and 16 between the message (14 `text`), the action (a 600
// text button) and Dismiss (28, a 10 px ×). Errors put a 16 px `negative` icon first.
//
// It closes itself after `duration` (`toastDuration` with an action, `toastInfoDuration`
// without, both × `textScale` above 1) and says so with `expired()`. The timer waits while the
// pointer is over it, while it holds the keyboard focus and while the window is inactive, and
// starts again from the full duration afterwards. An error stays until it is dismissed.
// It never takes the focus when it shows: `F6` brings the focus in (see ToastHost).
T.Popup {
    id: control

    property string message
    property string actionText
    property bool error: false
    // Its action is an undo: the button shows the Ctrl+Z hint.
    property bool undoable: false
    // Bump to restart the timer for a new toast with the same words.
    property int serial: 0

    readonly property bool hasAction: actionText.length > 0
    readonly property int duration: Math.round((hasAction ? Theme.toastDuration : Theme.toastInfoDuration)
                                               * Math.max(1, Theme.textScale))
    readonly property bool hovered: hover.hovered
    readonly property bool holdsFocus: action.activeFocus || dismiss.activeFocus
    readonly property bool windowActive: parent && parent.Window.window ? parent.Window.window.active : false
    readonly property bool paused: hovered || holdsFocus || !windowActive
    readonly property bool counting: timer.running
    // When the time last started from the full duration (ms since the epoch), 0 before.
    property real countingSince: 0
    readonly property alias actionButton: action
    readonly property alias dismissButton: dismiss

    signal actionTriggered()
    signal dismissed()
    signal expired()
    // The toast's words went to screen readers.
    signal announced(string text)

    parent: T.Overlay.overlay
    // Above dialogs and their scrim.
    z: 1000
    modal: false
    focus: false
    closePolicy: T.Popup.NoAutoClose

    readonly property int roomWidth: parent ? parent.width - 2 * Theme.dialogMargin : Theme.toastMaxWidth
    width: Math.max(Theme.toastMinWidth, Math.min(Theme.toastMaxWidth, roomWidth,
                                                  implicitContentWidth + leftPadding + rightPadding))
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)
    x: parent ? Math.round((parent.width - width) / 2) : 0
    y: parent ? parent.height - height - Theme.toastBottom : 0

    topPadding: Theme.toastPaddingTop
    rightPadding: Theme.toastPaddingRight
    bottomPadding: Theme.toastPaddingBottom
    leftPadding: Theme.toastPaddingLeft

    // A newer toast replacing the one showing restarts the time and is announced like a new one.
    onSerialChanged: {
        restart()
        if (opened)
            announce()
    }
    onPausedChanged: restart()
    onOpened: {
        restart()
        announce()
    }
    onClosed: timer.stop()

    function announce() {
        contentItem.Accessible.announce(message, error ? Accessible.Assertive : Accessible.Polite)
        announced(message)
    }

    function restart() {
        timer.stop()
        if (opened && !error && !paused) {
            timer.start()
            countingSince = Date.now()
        }
    }

    Timer {
        id: timer

        interval: control.duration
        onTriggered: control.expired()
    }

    contentItem: Item {
        implicitWidth: row.implicitWidth
        implicitHeight: row.implicitHeight

        // A status region (polite); an error is an alert (assertive).
        Accessible.role: control.error ? Accessible.AlertMessage : Accessible.StatusBar
        Accessible.name: control.message

        HoverHandler {
            id: hover
        }

        Row {
            id: row

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            spacing: Theme.toastGap

            Icon {
                objectName: "errorIcon"
                anchors.verticalCenter: parent.verticalCenter
                glyph: control.error ? "error" : ""
                color: Theme.negative
            }

            Label {
                id: messageLabel

                objectName: "toastMessage"
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Base
                text: control.message
                wrapMode: Text.Wrap
                // One line while it fits, otherwise it wraps: it never truncates.
                width: Math.min(implicitWidth, Theme.toastMaxWidth - control.leftPadding - control.rightPadding
                                - (control.error ? Theme.icon + row.spacing : 0)
                                - (control.hasAction ? action.implicitWidth + row.spacing : 0)
                                - dismiss.implicitWidth - row.spacing)
            }

            TextButton {
                id: action

                objectName: "toastAction"
                anchors.verticalCenter: parent.verticalCenter
                visible: control.hasAction
                text: control.actionText
                strong: true
                shortcut: control.undoable ? "Ctrl+Z" : ""
                onClicked: control.actionTriggered()
            }

            IconButton {
                id: dismiss

                objectName: "toastDismiss"
                anchors.verticalCenter: parent.verticalCenter
                implicitWidth: Theme.controlToastClose
                implicitHeight: Theme.controlToastClose
                iconName: "window-close"
                iconSize: Theme.iconDismiss
                text: "Dismiss"
                onClicked: control.dismissed()
            }
        }
    }

    background: FloatingSurface {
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

}
