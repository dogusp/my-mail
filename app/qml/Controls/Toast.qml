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
// What has the keyboard focus is never under it (WCAG 2.4.11): where it would be, the toast stands
// right above it instead, or right below when there is no room above (see `keepClear`).
// It never takes the focus when it shows: `F6` brings the focus in (see ToastHost).
T.Popup {
    id: control

    property string message
    property string actionText
    // Another action before it ("Always for this sender"), in the text button's own weight; only
    // beside `actionText`.
    property string secondActionText
    property bool error: false
    // What it is about, as an icon before the words: "success", "offline", "warning", "info", "clock"; empty for none.
    // An error has its own.
    property string kind
    // What screen readers hear instead of the words, once: a countdown changes its words each second.
    property string spoken
    // The core takes it away itself (a countdown): it has no time of its own.
    property bool held: false
    // Its action is an undo: the button shows the Ctrl+Z hint.
    property bool undoable: false
    // Bump to restart the timer for a new toast with the same words.
    property int serial: 0

    readonly property bool hasAction: actionText.length > 0
    readonly property bool hasSecondAction: hasAction && secondActionText.length > 0
    readonly property int duration: Math.round((hasAction ? Theme.toastDuration : Theme.toastInfoDuration)
                                               * Math.max(1, Theme.textScale))
    readonly property bool hovered: hover.hovered
    readonly property bool holdsFocus: action.activeFocus || secondAction.activeFocus || dismiss.activeFocus
    readonly property bool windowActive: parent && parent.Window.window ? parent.Window.window.active : false
    readonly property bool paused: hovered || holdsFocus || !windowActive
    readonly property bool counting: timer.running
    // When the time last started from the full duration (ms since the epoch), 0 before.
    property real countingSince: 0
    readonly property alias actionButton: action
    readonly property alias secondActionButton: secondAction
    readonly property alias dismissButton: dismiss

    signal actionTriggered()
    signal secondActionTriggered()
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

    readonly property int margin: parent && parent.width < Theme.onePaneBelow ? Theme.dialogMarginNarrow : Theme.dialogMargin
    readonly property int roomWidth: parent ? parent.width - 2 * margin : Theme.toastMaxWidth
    width: Math.max(Theme.toastMinWidth, Math.min(Theme.toastMaxWidth, roomWidth,
                                                  implicitContentWidth + leftPadding + rightPadding))
    implicitHeight: Math.max(implicitBackgroundHeight + topInset + bottomInset,
                             implicitContentHeight + topPadding + bottomPadding)
    x: parent ? Math.round((parent.width - width) / 2) : 0
    readonly property int usualY: parent ? parent.height - height - Theme.toastBottom : 0
    // Where it stands instead, clear of what has the focus; -1 at its usual place. Never outside the window,
    // whatever size that gets meanwhile.
    property int asideY: -1
    y: asideY < 0 || !parent ? usualY : Math.max(0, Math.min(asideY, parent.height - height))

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
    onHeldChanged: restart()
    onOpened: {
        restart()
        announce()
    }
    onClosed: timer.stop()

    // The part of the item with the focus that must be seen, in the window: the current row of a list (its control
    // has the focus, DESIGN §4), the line of the cursor in a longer text, else the whole item. Null when it is so
    // high that more than half of it is seen around the toast.
    function focusedPlace(item: var): var {
        const list = item.contentItem?.itemAtIndex ? item.contentItem : item
        const row = !list.itemAtIndex ? null : item.focusRow !== undefined ? list.itemAtIndex(item.focusRow) : list.currentItem
        if (row)
            return row.mapToItem(parent, 0, 0, row.width, row.height)
        if (item.textDocument && item.cursorRectangle !== undefined)
            return item.mapToItem(parent, item.cursorRectangle)
        return item.height >= 2 * height ? null : item.mapToItem(parent, 0, 0, item.width, item.height)
    }

    // Stands clear of what has the focus.
    function keepClear() {
        // While the focus is in the toast, it stays where it is.
        if (!parent || holdsFocus)
            return
        const item = parent.Window.window?.activeFocusItem ?? null
        const place = item ? focusedPlace(item) : null
        const gap = Theme.space12
        const apart = !place || place.x - gap >= x + width || place.x + place.width + gap <= x
                    || place.y - gap >= usualY + height || place.y + place.height + gap <= usualY
        if (apart) {
            asideY = -1
            return
        }
        const above = Math.floor(place.y - gap - height)
        const below = Math.ceil(place.y + place.height + gap)
        asideY = above >= 0 ? above : below + height <= parent.height ? below : -1
    }

    // The focus moves, pages scroll and windows change their size: looked at with each picture the window
    // draws while the toast shows, and only then.
    Connections {
        target: control.parent ? control.parent.Window.window : null
        enabled: control.visible

        function onAfterAnimating() {
            control.keepClear()
        }
    }

    function announce() {
        const words = spoken.length > 0 ? spoken : message
        contentItem.Accessible.announce(words, error ? Accessible.Assertive : Accessible.Polite)
        announced(words)
    }

    function restart() {
        timer.stop()
        if (opened && !error && !held && !paused) {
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
        Accessible.name: control.spoken.length > 0 ? control.spoken : control.message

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
                glyph: control.error ? "error"
                     : ({ "success": "check", "offline": "offline", "warning": "warning",
                              "info": "info", "clock": "clock" })[control.kind] ?? ""
                color: control.error ? Theme.negative
                     : control.kind === "success" ? Theme.positive
                     : control.kind === "warning" ? Theme.warning : Theme.muted
            }

            Label {
                id: messageLabel

                objectName: "toastMessage"
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Base
                text: control.message
                wrapMode: Text.Wrap
                // Digits of one width, so a countdown does not move what is after it.
                font.features: { "tnum": 1 }
                // The room the icon, the actions and Dismiss leave it.
                readonly property real others: control.leftPadding + control.rightPadding
                                + (control.error || control.kind.length > 0 ? Theme.icon + row.spacing : 0)
                                + (control.hasAction ? action.implicitWidth + row.spacing : 0)
                                + (control.hasSecondAction ? secondAction.implicitWidth + Theme.space4 : 0)
                                + dismiss.implicitWidth + row.spacing
                // One line while it fits, otherwise it wraps: it never truncates. In the narrowest toast
                // it takes what is left over, which keeps the actions at the far edge.
                width: Math.max(Theme.toastMinWidth - others,
                                Math.min(implicitWidth, Math.min(Theme.toastMaxWidth, control.roomWidth) - others))
            }

            // The two actions belong together: closer to each other than to the words.
            Row {
                anchors.verticalCenter: parent.verticalCenter
                visible: control.hasAction
                spacing: Theme.space4

                TextButton {
                    id: secondAction

                    objectName: "toastSecondAction"
                    visible: control.hasSecondAction
                    text: control.secondActionText
                    onClicked: control.secondActionTriggered()
                }

                TextButton {
                    id: action

                    objectName: "toastAction"
                    visible: control.hasAction
                    text: control.actionText
                    strong: true
                    shortcut: control.undoable ? "Ctrl+Z" : ""
                    onClicked: control.actionTriggered()
                }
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
