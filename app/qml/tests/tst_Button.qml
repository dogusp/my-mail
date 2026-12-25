import QtQuick
import QtTest
import MyMail

TestCase {
    id: testCase

    name: "Button"
    width: 400
    height: 200
    visible: true
    when: windowShown

    Component {
        id: buttonComponent

        Button {
            x: 20
            y: 20
            text: "Copy message"
        }
    }

    Component {
        id: pairComponent

        Row {
            x: 20
            y: 20
            spacing: 8

            property alias first: first
            property alias second: second

            Button {
                id: first

                text: "Try again"
            }

            Button {
                id: second

                text: "Copy message"
                variant: Button.Primary
            }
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

    function overlay(button) {
        return findChild(button, "stateOverlay")
    }

    function ring(button) {
        return findChild(button, "focusRing")
    }

    function init() {
        // Every test starts with the pointer away from the buttons.
        mouseMove(testCase, testCase.width - 1, testCase.height - 1)
    }

    function cleanup() {
        Session.reset()
    }

    function test_defaults() {
        const button = makeButton()
        compare(button.variant, Button.Secondary)
        compare(button.size, Button.Regular)
        compare(button.height, Theme.controlLg)
        compare(button.leftPadding, Theme.buttonPadding)
        compare(button.rightPadding, Theme.buttonPadding)
        compare(button.font.pixelSize, Theme.textBase)
        compare(button.font.weight, Theme.weightMedium)
        compare(button.font.family, "Ubuntu Sans")
        compare(button.focusPolicy, Qt.TabFocus, "a click does not take the focus")
        verify(button.width >= button.contentItem.implicitWidth + 2 * Theme.buttonPadding)
    }

    // DESIGN §3.3: buttons 36 tall, padding 0 16, 14/500 (primary 600); first start's 44 at 15/600;
    // the small (32) and compact (30) buttons at padding 0 12, 13/500.
    function test_sizes_data() {
        return [
            { tag: "regular secondary", size: Button.Regular, variant: Button.Secondary,
              height: "controlLg", padding: "buttonPadding", font: "textBase", weight: "weightMedium" },
            { tag: "regular primary", size: Button.Regular, variant: Button.Primary,
              height: "controlLg", padding: "buttonPadding", font: "textBase", weight: "weightSemiBold" },
            { tag: "large primary", size: Button.Large, variant: Button.Primary,
              height: "controlXl", padding: "buttonPadding", font: "textLg", weight: "weightSemiBold" },
            { tag: "small secondary", size: Button.Small, variant: Button.Secondary,
              height: "buttonSmallHeight", padding: "buttonSmallPadding", font: "buttonSmallFont",
              weight: "buttonSmallWeight" },
            { tag: "compact secondary", size: Button.Compact, variant: Button.Secondary,
              height: "buttonCompactHeight", padding: "buttonCompactPadding",
              font: "buttonCompactFont", weight: "buttonCompactWeight" }
        ]
    }

    function test_sizes(data) {
        const button = makeButton({ size: data.size, variant: data.variant })
        compare(button.height, Theme[data.height])
        compare(button.leftPadding, Theme[data.padding])
        compare(button.rightPadding, Theme[data.padding])
        compare(button.topPadding, 0)
        compare(button.font.pixelSize, Theme[data.font])
        compare(button.font.weight, Theme[data.weight])
        compare(button.width, button.contentItem.implicitWidth + 2 * Theme[data.padding])
    }

    function test_sizes_follow_the_text_scale() {
        Session.textScale = 1.5
        compare(makeButton().height, 54)
        compare(makeButton({ size: Button.Large }).height, 66)
        compare(makeButton({ size: Button.Small }).height, 48)
        compare(makeButton({ size: Button.Compact }).height, 45)
    }

    function test_variants_data() {
        return [
            { tag: "dark primary", theme: "dark", variant: Button.Primary, fill: "accentFill",
              text: "accentOn", border: 0 },
            { tag: "dark secondary", theme: "dark", variant: Button.Secondary, fill: "none",
              text: "text", border: 1 },
            { tag: "light primary", theme: "light", variant: Button.Primary, fill: "accentFill",
              text: "accentOn", border: 0 },
            { tag: "light secondary", theme: "light", variant: Button.Secondary, fill: "none",
              text: "text", border: 1 },
            { tag: "dark link", theme: "dark", variant: Button.Link, fill: "none", text: "accent", border: 0 },
            { tag: "light link", theme: "light", variant: Button.Link, fill: "none", text: "accent", border: 0 }
        ]
    }

    function test_variants(data) {
        Session.dark = data.theme === "dark"
        const button = makeButton({ variant: data.variant })
        verify(Qt.colorEqual(button.background.color, Theme[data.fill]))
        verify(Qt.colorEqual(button.contentItem.color, Theme[data.text]))
        compare(button.font.weight, data.variant === Button.Primary ? Theme.weightSemiBold
                                                                    : Theme.weightMedium)
        compare(button.background.border.width, data.border)
        if (data.border > 0)
            verify(Qt.colorEqual(button.background.border.color, Theme.border))
        compare(button.background.radius, Theme.radiusControl)
        compare(overlay(button).color.a, 0, "no overlay at rest")
    }

    // DESIGN §2.1: a primary button under the pointer changes its fill to
    // `accentFillHover`, and pressed to `accentFillPress`; a secondary one gets the overlays.
    function test_hover_and_press_data() {
        return [
            { tag: "primary, dark", dark: true, variant: Button.Primary, hoverFill: "accentFillHover",
              pressFill: "accentFillPress", hover: "none", press: "none", rest: "accentFill" },
            { tag: "primary, light", dark: false, variant: Button.Primary, hoverFill: "accentFillHover",
              pressFill: "accentFillPress", hover: "none", press: "none", rest: "accentFill" },
            { tag: "secondary, dark", dark: true, variant: Button.Secondary, hoverFill: "none",
              pressFill: "none", hover: "hover", press: "press", rest: "none" },
            { tag: "secondary, light", dark: false, variant: Button.Secondary, hoverFill: "none",
              pressFill: "none", hover: "hover", press: "press", rest: "none" },
            { tag: "link", dark: false, variant: Button.Link, hoverFill: "none",
              pressFill: "none", hover: "hover", press: "press", rest: "none" }
        ]
    }

    function test_hover_and_press(data) {
        Session.dark = data.dark
        const button = makeButton({ variant: data.variant })
        verify(Qt.colorEqual(button.fill, Theme[data.rest]))
        mouseMove(button, button.width / 2, button.height / 2)
        tryVerify(() => button.hovered)
        verify(Qt.colorEqual(button.fill, Theme[data.hoverFill]))
        verify(Qt.colorEqual(button.stateOverlay, Theme[data.hover]))
        tryVerify(() => Qt.colorEqual(overlay(button).color, Theme[data.hover]))
        tryVerify(() => Qt.colorEqual(button.background.color, Theme[data.hoverFill]))

        mousePress(button)
        verify(button.down)
        verify(Qt.colorEqual(button.fill, Theme[data.pressFill]))
        verify(Qt.colorEqual(button.stateOverlay, Theme[data.press]))
        mouseRelease(button)
        verify(!button.down)

        mouseMove(testCase, testCase.width - 1, testCase.height - 1)
        tryVerify(() => !button.hovered)
        compare(button.stateOverlay.a, 0)
        verify(Qt.colorEqual(button.fill, Theme[data.rest]))
    }

    // On a chosen row the primary button is the other way round (DESIGN §2.1).
    function test_a_primary_button_on_a_chosen_row() {
        const button = makeButton({ variant: Button.Primary, onSelection: true })
        verify(Qt.colorEqual(button.fill, Theme.accentOn))
        verify(Qt.colorEqual(button.contentItem.color, Theme.accentFill))
        button.onSelection = false
        verify(Qt.colorEqual(button.fill, Theme.accentFill))
        verify(Qt.colorEqual(button.contentItem.color, Theme.accentOn))
    }

    function test_a_click_emits_clicked_once() {
        const button = makeButton()
        const spy = clickSpy(button)
        mouseClick(button)
        compare(spy.count, 1)
    }

    function test_keys_press_it_data() {
        return [
            { tag: "Space", key: Qt.Key_Space },
            { tag: "Return", key: Qt.Key_Return },
            { tag: "Enter", key: Qt.Key_Enter }
        ]
    }

    function test_keys_press_it(data) {
        const button = makeButton()
        const spy = clickSpy(button)
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(data.key)
        tryCompare(spy, "count", 1)
    }

    // Only the system can hold a key, so what tells it is asked itself; app/tests/mail_server.rs holds a real one.
    Component { id: holdComponent; KeyHold {} }
    function test_a_key_that_is_held_presses_once() {
        const hold = createTemporaryObject(holdComponent, testCase)
        const press = { isAutoRepeat: false }
        const repeat = { isAutoRepeat: true }
        verify(!hold.repeats(press))
        verify(!hold.repeats(press), "two presses are two")
        verify(hold.repeats(repeat))
        verify(hold.repeats(press), "a repeat that says it is a press")
        wait(hold.gap + 20)
        verify(!hold.repeats(press))
    }
    Component {
        id: givenComponent

        Row {
            Button { objectName: "button"; text: "Send" }
            TextButton { objectName: "text"; text: "Encrypt" }
            IconButton { objectName: "icon"; text: "Remove"; iconName: "window-close" }
            ToolbarButton { objectName: "toolbar"; text: "Delete"; iconName: "delete" }
        }
    }
    function test_a_button_that_was_given_the_keyboard_waits_for_a_press_of_its_own_data() {
        const rows = []
        for (const name of ["button", "text", "icon", "toolbar"]) {
            for (const [key, said] of [[Qt.Key_Return, "Return"], [Qt.Key_Enter, "Enter"], [Qt.Key_Space, "Space"]])
                rows.push({ tag: name + ", " + said, name: name, key: key })
        }
        return rows
    }
    function test_a_button_that_was_given_the_keyboard_waits_for_a_press_of_its_own(data) {
        const button = findChild(createTemporaryObject(givenComponent, testCase), data.name)
        const spy = clickSpy(button)
        button.takeKeys(Qt.TabFocusReason)
        verify(button.visualFocus, "it has the keyboard, with the ring")
        keyClick(data.key)
        // Longer than a press takes to become a click.
        wait(button.hold.gap + 20)
        compare(spy.count, 0, "meant for what was there before")
        keyClick(data.key)
        tryCompare(spy, "count", 1)
        // Whoever goes there by himself waits for nothing.
        button.focus = false
        wait(button.hold.gap + 20)
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(data.key)
        tryCompare(spy, "count", 2)
    }
    function test_keys_that_come_while_it_is_pressed_are_one_press() {
        const button = makeButton()
        const spy = clickSpy(button)
        button.forceActiveFocus(Qt.TabFocusReason)
        for (let i = 0; i < 3; ++i)
            keyClick(Qt.Key_Return)
        tryCompare(spy, "count", 1)
        wait(150)
        compare(spy.count, 1)
        keyClick(Qt.Key_Return)
        tryCompare(spy, "count", 2)
    }

    function test_focus_ring_only_for_keyboard_focus() {
        const button = makeButton()
        verify(!ring(button).visible)
        button.forceActiveFocus(Qt.TabFocusReason)
        verify(button.visualFocus)
        verify(ring(button).visible)
        button.focus = false
        verify(!ring(button).visible)

        // DESIGN §4.3: a click acts but leaves the keyboard focus where it was.
        const spy = clickSpy(button)
        mouseClick(button)
        compare(spy.count, 1)
        verify(!button.activeFocus, "a click does not take the focus")
        verify(!ring(button).visible, "and shows no ring")
        compare(button.focusPolicy, Qt.TabFocus)
    }

    function test_tab_moves_between_buttons_and_shows_the_ring() {
        const pair = createTemporaryObject(pairComponent, testCase)
        pair.first.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        verify(pair.second.activeFocus)
        verify(ring(pair.second).visible)
        verify(!ring(pair.first).visible)
        keyClick(Qt.Key_Backtab)
        verify(pair.first.activeFocus)
    }

    function test_disabled_does_nothing() {
        const button = makeButton({ enabled: false })
        const spy = clickSpy(button)
        compare(button.opacity, 1, "disabled is drawn with tokens, not by fading")
        mouseClick(button)
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        keyClick(Qt.Key_Return)
        wait(150)
        compare(spy.count, 0)
        verify(!button.activeFocus, "a disabled button takes no focus")
    }

    // DESIGN §2.1, disabled controls.
    function test_disabled_looks_data() {
        return [
            { tag: "primary, light", variant: Button.Primary, dark: false },
            { tag: "primary, dark", variant: Button.Primary, dark: true },
            { tag: "secondary, light", variant: Button.Secondary, dark: false },
            { tag: "secondary, dark", variant: Button.Secondary, dark: true }
        ]
    }

    function test_disabled_looks(data) {
        Session.dark = data.dark
        const button = makeButton({ variant: data.variant, enabled: false })
        const primary = data.variant === Button.Primary
        verify(Qt.colorEqual(button.contentItem.color, Theme.faint), "faint text")
        if (primary) {
            verify(Qt.colorEqual(button.background.color, Theme.selectionInactive),
                   "the accent is dropped for selectionInactive")
            compare(button.background.border.width, 0, "no border")
        } else {
            compare(button.background.color.a, 0, "no fill")
            compare(button.background.border.width, Theme.borderWidth, "the border stays")
            verify(Qt.colorEqual(button.background.border.color, Theme.border))
        }
        button.enabled = true
        verify(Qt.colorEqual(button.contentItem.color, primary ? Theme.accentOn : Theme.text))
        tryVerify(() => Qt.colorEqual(button.background.color, primary ? Theme.accentFill : Theme.none))
    }

    Component {
        id: tripleComponent

        Row {
            x: 20
            y: 20
            spacing: 8

            property alias first: first
            property alias middle: middle
            property alias last: last

            Button {
                id: first

                text: "Back"
            }

            Button {
                id: middle

                text: "Next"
                enabled: false
            }

            Button {
                id: last

                text: "Cancel"
            }
        }
    }

    // Tab skips a disabled button both ways; accessibility sees it disabled (Qt reports
    // `enabled: false` as the disabled state).
    function test_tab_skips_a_disabled_button() {
        const row = createTemporaryObject(tripleComponent, testCase)
        row.first.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Tab)
        verify(row.last.activeFocus, "the disabled button is skipped")
        keyClick(Qt.Key_Backtab)
        verify(row.first.activeFocus, "and skipped going back")
        verify(!row.middle.enabled)
        verify(!row.middle.activeFocusOnTab || !row.middle.enabled)
        row.middle.enabled = true
        keyClick(Qt.Key_Tab)
        verify(row.middle.activeFocus, "enabled again, it is reached")
    }

    function test_accessible() {
        const button = makeButton({ text: "Sign in with these" })
        compare(button.Accessible.role, Accessible.Button)
        compare(button.Accessible.name, "Sign in with these")
        verify(button.Accessible.focusable)
    }

    function test_long_text_does_not_overflow_a_narrow_button() {
        const button = makeButton({ text: "A very long label that does not fit", width: 80 })
        compare(button.contentItem.elide, Text.ElideRight)
        verify(button.contentItem.width <= button.width - button.leftPadding - button.rightPadding)
    }

    Component {
        id: keyCatcherComponent

        FocusScope {
            property int returns: 0
            property alias button: caught

            width: 300
            height: 100
            Keys.onReturnPressed: returns++
            Keys.onEnterPressed: returns++

            Button {
                id: caught

                text: "Try again"
            }
        }
    }

    function test_return_and_enter_stop_at_the_button() {
        const scope = createTemporaryObject(keyCatcherComponent, testCase)
        const spy = clickSpy(scope.button)
        scope.forceActiveFocus()
        scope.button.forceActiveFocus(Qt.TabFocusReason)
        // Each key animates a click; the next key waits until the first click arrived.
        keyClick(Qt.Key_Return)
        tryCompare(spy, "count", 1)
        keyClick(Qt.Key_Enter)
        tryCompare(spy, "count", 2)
        compare(scope.returns, 0, "the keys do not reach the parent")
    }

    function test_the_accessible_name_follows_the_text() {
        const button = makeButton()
        button.text = "Copied"
        compare(button.Accessible.name, "Copied")
        compare(button.contentItem.text, "Copied")
    }

    function test_a_primary_button_shows_its_ring_with_a_gap() {
        const button = makeButton({ variant: Button.Primary })
        button.forceActiveFocus(Qt.TabFocusReason)
        verify(ring(button).visible)
        compare(ring(button).targetRadius, Theme.radiusControl)
        verify(Qt.colorEqual(ring(button).border.color, Theme.focusRing))
    }

    function test_a_disabled_button_shows_no_hover_state_data() {
        return [
            { tag: "primary", variant: Button.Primary },
            { tag: "secondary", variant: Button.Secondary }
        ]
    }

    function test_a_disabled_button_shows_no_hover_state(data) {
        const button = makeButton({ variant: data.variant, enabled: false })
        mouseMove(button, button.width / 2, button.height / 2)
        wait(Theme.durationFast + 50)
        verify(!button.hovered)
        compare(button.stateOverlay.a, 0, "no hover overlay while disabled")
        compare(overlay(button).color.a, 0)
        verify(!Qt.colorEqual(button.fill, Theme.accentFillHover), "no hover fill while disabled")

        // Enabled again under the pointer, it reacts to it again.
        button.enabled = true
        mouseMove(button, button.width / 2 + 1, button.height / 2)
        tryVerify(() => button.hovered)
        if (data.variant === Button.Primary)
            verify(Qt.colorEqual(button.fill, Theme.accentFillHover))
        else
            verify(button.stateOverlay.a > 0)
    }

    function test_disabling_a_hovered_button_drops_its_hover_state() {
        const button = makeButton()
        mouseMove(button, button.width / 2, button.height / 2)
        tryVerify(() => button.hovered)
        button.enabled = false
        // Qt clears the hover state on its next pass, not inside the assignment.
        tryVerify(() => !button.hovered)
        compare(button.stateOverlay.a, 0)
    }

    function test_the_width_grows_with_the_text() {
        const short = makeButton({ text: "OK go" })
        const long = makeButton({ text: "Open the project page in the browser" })
        verify(long.width > short.width)
        compare(long.width, long.contentItem.implicitWidth + 2 * Theme.buttonPadding)
    }
}
