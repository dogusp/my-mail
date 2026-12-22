import QtQuick
import QtTest
import MyMail
import "mock" as Core

// The toast (DESIGN §3.8) and its host: look, width, timing, pausing, keys and the core's part.
TestCase {
    id: testCase

    name: "Toast"
    width: 1000
    height: 600
    visible: true
    when: windowShown

    Component {
        id: toastComponent

        Item {
            property alias toast: toast

            width: testCase.width
            height: testCase.height

            Toast {
                id: toast

                message: "Removed sam.lee@example.org from my-mail. Its mail stays on the server."
                actionText: "Undo"
                undoable: true
            }
        }
    }

    Component {
        id: hostComponent

        FocusScope {
            property alias toasts: toasts
            property alias host: host
            property alias field: field

            width: testCase.width
            height: testCase.height
            focus: true

            Core.Toasts {
                id: toasts
            }

            Button {
                id: field

                x: 10
                y: 10
                text: "Somewhere"
            }

            ToastHost {
                id: host

                toasts: toasts
            }
        }
    }

    function makeToast(properties) {
        const h = createTemporaryObject(toastComponent, testCase)
        verify(h)
        for (const key in properties || {})
            h.toast[key] = properties[key]
        return h.toast
    }

    function makeHost() {
        const h = createTemporaryObject(hostComponent, testCase)
        verify(h)
        h.forceActiveFocus()
        return h
    }

    function init() {
        mouseMove(testCase, 1, 1)
    }

    function cleanup() {
        Session.reset()
    }

    function test_look_and_place_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_look_and_place(data) {
        Session.dark = data.dark
        const toast = makeToast()
        toast.open()
        tryVerify(() => toast.opened)
        compare(toast.y + toast.height, testCase.height - Theme.toastBottom)
        compare(toast.x, Math.round((testCase.width - toast.width) / 2))
        compare(toast.leftPadding, Theme.toastPaddingLeft)
        compare(toast.rightPadding, Theme.toastPaddingRight)
        compare(toast.topPadding, Theme.toastPaddingTop)
        verify(toast.width >= Theme.toastMinWidth && toast.width <= Theme.toastMaxWidth)
        compare(toast.background.elevation, FloatingSurface.Popup)
        verify(Qt.colorEqual(toast.background.shape.color, Theme.raised))
        verify(Qt.colorEqual(toast.background.shape.border.color, Theme.borderStrong))
        compare(toast.actionButton.text, "Undo")
        verify(toast.actionButton.strong)
        compare(toast.actionButton.font.weight, Theme.weightSemiBold)
        compare(toast.actionButton.shortcut, "Ctrl+Z")
        compare(toast.dismissButton.text, "Dismiss")
        compare(toast.dismissButton.width, Theme.controlToastClose)
        compare(toast.dismissButton.iconSize, Theme.iconDismiss)
        verify(!findChild(toast.contentItem, "errorIcon").visible)
        const message = findChild(toast.contentItem, "toastMessage")
        compare(message.textStyle, Label.Base)
        verify(Qt.colorEqual(message.color, Theme.text))
        compare(message.lineCount, 1, "one line while it fits")
        compare(toast.contentItem.Accessible.role, Accessible.StatusBar)
        compare(toast.contentItem.Accessible.name, toast.message)
        verify(toast.z > 0, "above dialogs")
        verify(!toast.modal)
        verify(!toast.dismissButton.activeFocus && !toast.actionButton.activeFocus,
               "it never takes the focus by itself")
    }

    function test_width_data() {
        return [
            { tag: "short", message: "Sent", action: "", min: true },
            { tag: "long wraps", message: "Couldn't send “Thursday deploy notes and the plan for the next release of the whole platform”: the server said the message is too large to send as it is now", action: "Open draft", max: true }
        ]
    }

    function test_width(data) {
        const toast = makeToast({ message: data.message, actionText: data.action })
        toast.open()
        tryVerify(() => toast.opened)
        const message = findChild(toast.contentItem, "toastMessage")
        if (data.min)
            compare(toast.width, Theme.toastMinWidth)
        if (data.max) {
            compare(toast.width, Theme.toastMaxWidth)
            verify(message.lineCount > 1, "longer text wraps")
            compare(message.elide, Text.ElideNone, "and never truncates")
            verify(toast.dismissButton.x + toast.dismissButton.width <= toast.availableWidth + 1)
        }
    }

    function test_an_error_is_an_alert_and_stays() {
        const toast = makeToast({ message: "Couldn't send “Thursday deploy”: the server is offline",
                                  actionText: "Open draft", error: true })
        toast.open()
        tryVerify(() => toast.opened)
        verify(findChild(toast.contentItem, "errorIcon").visible)
        verify(Qt.colorEqual(findChild(toast.contentItem, "errorIcon").color, Theme.negative))
        compare(toast.contentItem.Accessible.role, Accessible.AlertMessage)
        verify(!toast.counting, "an error stays until it is dismissed")
    }

    function test_durations_data() {
        return [
            { tag: "with an action", action: "Undo", scale: 1.0, duration: 10000 },
            { tag: "without one", action: "", scale: 1.0, duration: 4000 },
            { tag: "with an action, large text", action: "Undo", scale: 1.5, duration: 15000 },
            { tag: "without one, large text", action: "", scale: 1.25, duration: 5000 },
            { tag: "small text keeps the base", action: "", scale: 0.9, duration: 4000 }
        ]
    }

    function test_durations(data) {
        Session.textScale = data.scale
        const toast = makeToast({ actionText: data.action })
        compare(toast.duration, data.duration)
    }

    function test_it_expires_after_its_time() {
        const toast = makeToast({ message: "Sent", actionText: "" })
        let expired = 0
        toast.expired.connect(() => expired++)
        toast.open()
        tryVerify(() => toast.counting)
        wait(Theme.toastInfoDuration - 500)
        compare(expired, 0)
        tryCompare(toast, "counting", false, 1500)
        compare(expired, 1)
    }

    function test_hover_pauses_and_restarts_from_full() {
        const toast = makeToast()
        let expired = 0
        toast.expired.connect(() => expired++)
        toast.open()
        tryVerify(() => toast.counting)
        const first = toast.countingSince
        verify(first > 0)
        wait(50)
        mouseMove(toast.contentItem, 5, 5)
        tryVerify(() => toast.hovered)
        verify(!toast.counting, "paused under the pointer")
        mouseMove(testCase, 1, 1)
        tryVerify(() => toast.counting)
        verify(toast.countingSince > first, "the time started again")
        compare(expired, 0)
    }

    function test_focus_pauses() {
        const toast = makeToast()
        toast.open()
        tryVerify(() => toast.counting)
        toast.actionButton.forceActiveFocus(Qt.TabFocusReason)
        verify(toast.holdsFocus)
        verify(!toast.counting, "never closes while it holds the focus")
        toast.dismissButton.forceActiveFocus(Qt.TabFocusReason)
        verify(!toast.counting)
        toast.dismissButton.focus = false
        tryVerify(() => toast.counting)
    }

    function test_the_window_state_counts() {
        const toast = makeToast()
        toast.open()
        tryVerify(() => toast.opened)
        compare(toast.windowActive, testCase.Window.window.active)
        compare(toast.paused, !testCase.Window.window.active)
    }

    function test_the_buttons_report() {
        const toast = makeToast()
        let acted = 0
        let dismissed = 0
        toast.actionTriggered.connect(() => acted++)
        toast.dismissed.connect(() => dismissed++)
        toast.open()
        tryVerify(() => toast.opened)
        mouseClick(toast.actionButton)
        mouseClick(toast.dismissButton)
        compare(acted, 1)
        compare(dismissed, 1)
        compare(toast.actionButton.focusPolicy, Qt.TabFocus, "a click leaves the focus")
    }

    // --- The host and the core's Toasts -------------------------------------------------------

    function test_the_host_shows_the_core_toast() {
        const h = makeHost()
        verify(!h.host.toast.visible)
        h.toasts.show("Removed sam.lee@example.org from my-mail. Its mail stays on the server.",
                      "Undo", false, true)
        tryVerify(() => h.host.toast.opened)
        compare(h.host.toast.message,
                "Removed sam.lee@example.org from my-mail. Its mail stays on the server.")
        mouseClick(h.host.toast.dismissButton)
        compare(h.toasts.calls, ["dismiss"])
        tryVerify(() => !h.host.toast.visible)
    }

    function test_a_newer_toast_replaces_and_restarts() {
        const h = makeHost()
        h.toasts.show("First", "Undo", false, true)
        tryVerify(() => h.host.toast.counting)
        const said = []
        h.host.toast.announced.connect(text => said.push(text))
        h.toasts.show("Second", "", false, false)
        compare(h.host.toast.message, "Second")
        compare(said, ["Second"], "the newer toast is announced")
        verify(h.host.toast.counting)
        compare(h.host.toast.duration, Theme.toastInfoDuration)
        verify(h.host.toast.visible, "one at a time: the same toast, new words")
    }

    function test_ctrl_z_runs_undo() {
        const h = makeHost()
        let undone = 0
        h.toasts.show("Removed sam.lee@example.org from my-mail.", "Undo", false, true,
                      () => undone++)
        tryVerify(() => h.host.toast.opened)
        keySequence("Ctrl+Z")
        compare(undone, 1)
        compare(h.toasts.calls, ["act"])
        tryVerify(() => !h.host.toast.visible)
        keySequence("Ctrl+Z")
        compare(h.toasts.calls, ["act"], "nothing to undo once it has gone")
    }

    function test_ctrl_z_is_only_for_an_undo() {
        const h = makeHost()
        h.toasts.show("Couldn't send", "Open draft", true, false)
        tryVerify(() => h.host.toast.opened)
        keySequence("Ctrl+Z")
        compare(h.toasts.calls, [])
    }

    function test_f6_moves_the_focus_in_and_back() {
        const h = makeHost()
        h.field.forceActiveFocus(Qt.TabFocusReason)
        h.toasts.show("Removed sam.lee@example.org from my-mail.", "Undo", false, true)
        tryVerify(() => h.host.toast.opened)
        verify(h.field.activeFocus, "showing does not take the focus")
        keyClick(Qt.Key_F6)
        verify(h.host.toast.actionButton.activeFocus)
        verify(h.host.toast.actionButton.visualFocus)
        verify(!h.host.toast.counting)
        keyClick(Qt.Key_Tab)
        verify(h.host.toast.dismissButton.activeFocus, "Tab goes action → Dismiss")
        keyClick(Qt.Key_F6)
        verify(h.field.activeFocus, "F6 again goes back")
        tryVerify(() => h.host.toast.counting)
    }

    function test_f6_without_an_action_reaches_dismiss() {
        const h = makeHost()
        h.field.forceActiveFocus(Qt.TabFocusReason)
        h.toasts.show("Sent", "", false, false)
        tryVerify(() => h.host.toast.opened)
        keyClick(Qt.Key_F6)
        verify(h.host.toast.dismissButton.activeFocus)
        keyClick(Qt.Key_Space)
        compare(h.toasts.calls, ["dismiss"])
        tryVerify(() => h.field.activeFocus, 1000, "the focus goes back when it goes away")
    }

    function test_expiry_reaches_the_core() {
        const h = makeHost()
        h.toasts.show("Sent", "", false, false)
        tryVerify(() => h.host.toast.counting)
        tryCompare(h.toasts, "calls", ["expire"], Theme.toastInfoDuration + 1000)
        tryVerify(() => !h.host.toast.visible)
    }

    function test_f6_does_nothing_without_a_toast() {
        const h = makeHost()
        h.field.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_F6)
        verify(h.field.activeFocus)
    }

    function test_what_became_of_a_message_data() {
        return [{ tag: "success", icon: "check", ink: Theme.positive },
                { tag: "offline", icon: "offline", ink: Theme.muted },
                { tag: "warning", icon: "warning", ink: Theme.warning }]
    }

    function test_what_became_of_a_message(data) {
        const toast = makeToast({ message: "Sent", actionText: "", undoable: false, kind: data.tag })
        toast.open()
        tryVerify(() => toast.opened)
        const icon = findChild(toast.contentItem, "errorIcon")
        compare(icon.glyph, data.icon)
        verify(Qt.colorEqual(icon.color, data.ink))
        // In the narrowest toast Dismiss stays at the edge.
        compare(toast.width, Theme.toastMinWidth)
        const button = toast.dismissButton
        compare(button.mapToItem(toast.contentItem, button.width, 0).x, toast.availableWidth)
    }

    function test_a_countdown_is_said_once_and_ends_with_the_core() {
        const toast = makeToast({ message: "Sending “Plan” in 10 s", held: true,
                                  spoken: "Sending in 10 seconds. Press Control Z to undo." })
        const said = []
        toast.announced.connect(words => said.push(words))
        toast.open()
        tryVerify(() => toast.opened)
        for (const left of [9, 8, 7])
            toast.message = "Sending “Plan” in " + left + " s"
        compare(said, ["Sending in 10 seconds. Press Control Z to undo."])
        compare(toast.contentItem.Accessible.name, said[0])
        verify(!toast.counting)
        // Then it is a toast like any other.
        toast.held = false
        tryVerify(() => toast.counting || toast.paused)
    }
}
