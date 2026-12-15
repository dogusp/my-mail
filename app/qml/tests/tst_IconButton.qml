import QtQuick
import QtTest
import MyMail

TestCase {
    id: testCase

    name: "IconButton"
    width: 400
    height: 200
    visible: true
    when: windowShown

    Component {
        id: buttonComponent

        IconButton {
            x: 100
            y: 40
            text: "Close"
            iconName: "window-close"
        }
    }

    Component {
        id: spyComponent

        SignalSpy {
            signalName: "clicked"
        }
    }

    function makeButton(properties) {
        const button = createTemporaryObject(buttonComponent, testCase, properties || {})
        verify(button, "the button is created")
        return button
    }

    function clickSpy(button) {
        const spy = createTemporaryObject(spyComponent, testCase, { target: button })
        verify(spy.valid)
        return spy
    }

    function init() {
        mouseMove(testCase, testCase.width - 1, testCase.height - 1)
    }

    function cleanup() {
        Session.reset()
    }

    function test_square_control_size() {
        const button = makeButton()
        compare(button.width, Theme.control)
        compare(button.height, Theme.control)
        compare(button.background.radius, Theme.radiusControl)
    }

    function test_icon_loads_at_its_size() {
        const button = makeButton({ iconSize: Theme.iconSm })
        const icon = findChild(button, "icon")
        verify(icon)
        compare(icon.width, Theme.iconSm)
        verify(String(icon.source).endsWith("/resources/icons/window-close.svg"))
        tryCompare(icon, "status", Image.Ready)
        // Centred in the button.
        compare(icon.mapToItem(button, 0, 0).x, (Theme.control - Theme.iconSm) / 2)
    }

    function test_idle_icon_is_muted_and_turns_text_under_the_pointer_data() {
        return [{ tag: "dark", theme: "dark" }, { tag: "light", theme: "light" }]
    }

    function test_idle_icon_is_muted_and_turns_text_under_the_pointer(data) {
        Session.dark = data.theme === "dark"
        const button = makeButton()
        const icon = findChild(button, "icon")
        verify(Qt.colorEqual(icon.color, Theme.muted))
        compare(button.background.color.a, 0, "transparent at rest")

        mouseMove(button, button.width / 2, button.height / 2)
        tryVerify(() => button.hovered)
        verify(Qt.colorEqual(icon.color, Theme.text))
        tryVerify(() => Qt.colorEqual(button.background.color, Theme.hover))

        mousePress(button)
        tryVerify(() => Qt.colorEqual(button.background.color, Theme.press))
        mouseRelease(button)
    }

    function test_the_close_button_has_no_red_hover() {
        const button = makeButton()
        mouseMove(button, button.width / 2, button.height / 2)
        tryVerify(() => Qt.colorEqual(button.background.color, Theme.hover))
        verify(!Qt.colorEqual(button.background.color, Theme.negative))
    }

    function test_click_and_keys_press_it() {
        const button = makeButton()
        const spy = clickSpy(button)
        mouseClick(button)
        compare(spy.count, 1)
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        compare(spy.count, 2)
        keyClick(Qt.Key_Return)
        tryCompare(spy, "count", 3)
        keyClick(Qt.Key_Enter)
        tryCompare(spy, "count", 4)
    }

    function test_keyboard_focus_shows_the_ring_and_a_bright_icon() {
        const button = makeButton()
        const ring = findChild(button, "focusRing")
        const icon = findChild(button, "icon")
        verify(!ring.visible)
        button.forceActiveFocus(Qt.TabFocusReason)
        verify(ring.visible)
        verify(Qt.colorEqual(icon.color, Theme.text))
    }

    function test_tooltip_names_the_action_after_the_delay_on_hover() {
        const button = makeButton()
        const tip = findChild(button, "toolTip")
        verify(tip)
        compare(tip.text, "Close")
        compare(tip.delay, Theme.tooltipDelay)
        mouseMove(button, button.width / 2, button.height / 2)
        verify(!tip.opened, "not at once")
        wait(Theme.tooltipDelay / 2)
        verify(!tip.visible, "not at half the delay")
        tryCompare(tip, "opened", true, 3000)
        // Below the button.
        verify(tip.y >= button.height)
        mouseMove(testCase, testCase.width - 1, testCase.height - 1)
        tryCompare(tip, "visible", false, 3000)
    }

    function test_tooltip_also_shows_on_keyboard_focus_and_escape_dismisses_it() {
        const button = makeButton()
        const tip = findChild(button, "toolTip")
        button.forceActiveFocus(Qt.TabFocusReason)
        tryCompare(tip, "opened", true, 3000)
        keyClick(Qt.Key_Escape)
        tryCompare(tip, "visible", false, 3000)
        verify(button.activeFocus, "Esc dismisses the tooltip, not the focus")
        wait(Theme.tooltipDelay + 200)
        verify(!tip.visible, "it stays dismissed while the focus stays")

        // Leaving and coming back shows it again.
        button.focus = false
        button.forceActiveFocus(Qt.TabFocusReason)
        tryCompare(tip, "opened", true, 3000)
    }

    Component {
        id: escapeCatcherComponent

        FocusScope {
            property int escapes: 0
            property alias button: inner

            width: 200
            height: 100
            Keys.onEscapePressed: escapes++

            IconButton {
                id: inner

                text: ""
                iconName: "mail"
            }
        }
    }

    function test_escape_passes_on_when_no_tooltip_shows() {
        const scope = createTemporaryObject(escapeCatcherComponent, testCase)
        scope.forceActiveFocus()
        scope.button.forceActiveFocus(Qt.TabFocusReason)
        verify(!findChild(scope.button, "toolTip").visible, "no text, no tooltip")
        keyClick(Qt.Key_Escape)
        compare(scope.escapes, 1)
    }

    function test_tooltip_and_description_carry_the_shortcut() {
        const button = makeButton({ text: "Hide the folder list", iconName: "mail", shortcut: "Ctrl+B" })
        compare(button.toolTipText, "Hide the folder list (Ctrl+B)")
        compare(findChild(button, "toolTip").text, "Hide the folder list (Ctrl+B)")
        compare(button.Accessible.description, "Shortcut: Ctrl+B")
    }

    function test_accessible_name_is_the_action() {
        const button = makeButton()
        compare(button.Accessible.role, Accessible.Button)
        compare(button.Accessible.name, "Close")
        compare(button.Accessible.description, "")
        verify(button.Accessible.focusable)
    }

    function test_disabled_does_nothing() {
        const button = makeButton({ enabled: false })
        const spy = clickSpy(button)
        compare(button.opacity, 1, "disabled is drawn with tokens, not by fading")
        mouseClick(button)
        keyClick(Qt.Key_Space)
        wait(150)
        compare(spy.count, 0)
        verify(!button.activeFocus)
    }

    // DESIGN §2.1, disabled controls: no fill, no border, `faint` icon.
    function test_disabled_looks_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_disabled_looks(data) {
        Session.dark = data.dark
        const button = makeButton({ enabled: false })
        verify(Qt.colorEqual(findChild(button, "icon").color, Theme.faint))
        compare(button.background.color.a, 0)
        compare(button.background.border.width, 0)
        button.enabled = true
        verify(Qt.colorEqual(findChild(button, "icon").color, Theme.muted))
    }

    // Toolbar and window buttons never take the focus from a click; Tab reaches them.
    function test_a_click_acts_without_taking_the_focus() {
        const button = makeButton()
        const spy = clickSpy(button)
        compare(button.focusPolicy, Qt.TabFocus)
        mouseClick(button)
        compare(spy.count, 1)
        verify(!button.activeFocus)
        verify(!findChild(button, "focusRing").visible)
    }

    Component {
        id: tripleComponent

        Row {
            x: 20
            y: 20
            spacing: 2

            property alias first: first
            property alias middle: middle
            property alias last: last

            IconButton {
                id: first

                text: "Reply"
                iconName: "mail"
            }

            IconButton {
                id: middle

                text: "Archive"
                iconName: "mail"
                enabled: false
            }

            IconButton {
                id: last

                text: "Delete"
                iconName: "mail"
            }
        }
    }

    function test_tab_skips_a_disabled_button() {
        const row = createTemporaryObject(tripleComponent, testCase)
        row.first.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        verify(row.last.activeFocus, "the disabled button is skipped")
        keyClick(Qt.Key_Backtab)
        verify(row.first.activeFocus, "and skipped going back")
    }

    Component {
        id: keyCatcherComponent

        FocusScope {
            property int returns: 0
            property alias button: caught

            width: 200
            height: 100
            Keys.onReturnPressed: returns++
            Keys.onEnterPressed: returns++

            IconButton {
                id: caught

                text: "Archive"
                iconName: "mail"
            }
        }
    }

    function test_the_default_icon_size() {
        const button = makeButton()
        compare(button.iconSize, Theme.icon)
        compare(findChild(button, "icon").width, Theme.icon)
    }

    function test_return_and_enter_stop_at_the_button() {
        const scope = createTemporaryObject(keyCatcherComponent, testCase)
        const spy = clickSpy(scope.button)
        scope.forceActiveFocus()
        scope.button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Return)
        tryCompare(spy, "count", 1)
        keyClick(Qt.Key_Enter)
        tryCompare(spy, "count", 2)
        compare(scope.returns, 0, "the keys do not reach the parent")
    }

    function test_name_and_tooltip_follow_the_text_and_shortcut() {
        const button = makeButton({ text: "Hide the folder list", shortcut: "Ctrl+B" })
        button.text = "Show the folder list"
        compare(button.Accessible.name, "Show the folder list")
        compare(findChild(button, "toolTip").text, "Show the folder list (Ctrl+B)")
        button.shortcut = ""
        compare(button.toolTipText, "Show the folder list")
        compare(button.Accessible.description, "")
    }

    function test_a_disabled_button_shows_no_tooltip_or_hover() {
        const button = makeButton({ enabled: false })
        const tip = findChild(button, "toolTip")
        mouseMove(button, button.width / 2, button.height / 2)
        wait(Theme.tooltipDelay + 200)
        verify(!button.hovered)
        verify(!tip.visible)
        compare(button.background.color.a, 0)
        verify(Qt.colorEqual(findChild(button, "icon").color, Theme.faint), "the icon stays faint")
    }

    function test_a_tooltip_dismissed_on_hover_comes_back_after_leaving() {
        const button = makeButton()
        const tip = findChild(button, "toolTip")
        mouseMove(button, button.width / 2, button.height / 2)
        tryCompare(tip, "opened", true, 3000)
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Escape)
        tryCompare(tip, "visible", false, 3000)
        verify(button.toolTipDismissed)

        // Still hovered and focused: it stays away. Both gone, then back: it shows again.
        button.focus = false
        verify(button.toolTipDismissed, "the pointer is still there")
        mouseMove(testCase, testCase.width - 1, testCase.height - 1)
        tryVerify(() => !button.toolTipDismissed)
        mouseMove(button, button.width / 2, button.height / 2)
        tryCompare(tip, "opened", true, 3000)
    }
}
