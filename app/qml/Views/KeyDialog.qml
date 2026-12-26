pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The steps for one's own key (DESIGN §3.41), one at a time in the same frame: 404 × 440, padding 24, no header. Which one is
// open is the core's (`KeyPage`, ARCHITECTURE §9.18): the dialog opens with a step and closes when there is none. Esc and Cancel
// close it; what the core works on then goes on, and Settings shows what became of it.
Dialog {
    id: dialog

    required property var keys

    // "Show it": the notice about damaged files in Settings → Encryption.
    signal damagedRequested()

    readonly property string step: keys.step
    readonly property KeyStep shown: steps.item as KeyStep

    // The keyboard goes to the step's first field or button, with the ring if it is the keyboard that is used.
    function focusStep() {
        const item = dialog.shown?.firstItem ?? null
        if (item && dialog.visible)
            item.forceActiveFocus(dialog.keyboardFocus ? Qt.TabFocusReason : Qt.PopupFocusReason)
    }

    // The step that was opened last, and its number. A new one can come while the last fades away, of the same kind too: the end of
    // that fade must not close it.
    property int seen: 0
    property string seenStep

    function follow() {
        const isSame = step === seenStep
        seen = keys.turns
        seenStep = step
        if (step.length === 0) {
            close()
            return
        }
        const holder = parent?.Window.activeFocusItem ?? null
        const keyboard = holder !== null && holder.visualFocus === true
        // One that comes while the last fades away opens it again.
        if (visible && !keeper.leaving) {
            if (isSame)
                return
            keyboardFocus = keyboardFocus || keyboard
            contentItem.Accessible.announce(keys.title)
            Qt.callLater(focusStep)
        } else if (keyboard) {
            openFromKeyboard()
        } else {
            openFromPointer()
        }
    }

    title: keys.title
    header: null
    preferredWidth: Theme.keyDialogWidth
    preferredHeight: Math.max(Theme.keyDialogHeight, Theme.scaled(Theme.keyDialogHeight))
    padding: Theme.space24
    bottomPadding: Theme.space22
    initialFocusItem: shown?.firstItem ?? null

    onStepChanged: Qt.callLater(follow)
    Component.onCompleted: if (step.length > 0) Qt.callLater(follow)
    Connections {
        target: dialog.keys

        function onTurnsChanged() {
            Qt.callLater(dialog.follow)
        }
    }
    onClosed: {
        if (step.length > 0 && keys.turns === seen)
            keys.close()
        if (showsDamaged) {
            showsDamaged = false
            damagedRequested()
        }
    }
    // Asked for by the step that closes now.
    property bool showsDamaged: false
    // With its window, too.
    Component.onDestruction: if (step.length > 0) keys.close()

    contentItem: Item {
        implicitWidth: Theme.keyDialogWidth - 2 * Theme.space24
        implicitHeight: Theme.keyDialogHeight - Theme.space24 - Theme.space22

        Loader {
            id: steps

            anchors.fill: parent
            focus: true
            sourceComponent: {
                switch (dialog.step) {
                case "limits": return limits
                case "start": return start
                case "passphrase": return passphrase
                case "backup": return backup
                case "file": return file
                case "ready": return ready
                case "manage": return manage
                case "remove": return remove
                case "remove-anyway": return removeAnyway
                case "blocked": return blocked
                case "damaged": return damaged
                case "unlock": return unlock
                default: return null
                }
            }
        }

        // The same step asks for something else now: a file wants its password, or can't be used.
        Connections {
            target: dialog.step === "file" ? dialog.keys : null

            function onNeedsPasswordChanged() {
                Qt.callLater(dialog.focusStep)
            }
            function onProblemChanged() {
                Qt.callLater(dialog.focusStep)
            }
        }

        Connections {
            target: dialog.step === "unlock" ? null : dialog.keys

            function onProblemChanged() {
                if (dialog.keys.problem.length > 0)
                    steps.Accessible.announce(dialog.keys.problem)
            }
        }
    }

    Component {
        id: limits
        KeyLimits { keys: dialog.keys; onCancelled: dialog.close() }
    }
    Component {
        id: start
        KeyStart { keys: dialog.keys; onCancelled: dialog.close() }
    }
    Component {
        id: passphrase
        KeyWords { keys: dialog.keys; onCancelled: dialog.close() }
    }
    Component {
        id: backup
        KeyWords { keys: dialog.keys; onCancelled: dialog.close() }
    }
    Component {
        id: file
        KeyFile { keys: dialog.keys; onCancelled: dialog.close() }
    }
    Component {
        id: ready
        KeyReady { keys: dialog.keys; onCancelled: dialog.close() }
    }
    Component {
        id: manage
        KeyManage { keys: dialog.keys; onCancelled: dialog.close() }
    }
    Component {
        id: remove
        KeyRemove { keys: dialog.keys; onCancelled: dialog.close() }
    }
    Component {
        id: removeAnyway
        KeyRemoveAnyway { keys: dialog.keys; onCancelled: dialog.close() }
    }
    Component {
        id: blocked
        KeyBlocked {
            keys: dialog.keys
            onCancelled: dialog.close()
            onShown: {
                dialog.showsDamaged = true
                dialog.close()
            }
        }
    }
    Component {
        id: damaged
        KeyDamaged { keys: dialog.keys; onCancelled: dialog.close() }
    }
    Component {
        id: unlock
        KeyUnlock { keys: dialog.keys; onCancelled: dialog.close() }
    }
}
