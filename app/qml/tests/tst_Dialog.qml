import QtQuick
import QtQuick.Templates as T
import QtTest
import MyMail

// The dialog frame of DESIGN §3.9: size, place, look, header, focus trap and focus return.
TestCase {
    id: testCase

    name: "Dialog"
    width: 1000
    height: 700
    visible: true
    when: windowShown

    Component {
        id: dialogComponent

        Item {
            id: harness

            property alias dialog: dialog
            property alias opener: opener
            property alias first: first
            property alias second: second
            property alias behind: behind
            property int heard: 0

            width: testCase.width
            height: testCase.height

            Rectangle {
                anchors.fill: parent
                color: "#ffffff"
            }

            Shortcut {
                sequence: "Ctrl+J"
                onActivated: harness.heard++
            }

            Button {
                id: opener

                x: 10
                y: 10
                text: "Open"
            }

            Button {
                id: behind

                x: 10
                y: 60
                text: "Behind"
            }

            Dialog {
                id: dialog

                title: "Remove an account"
                preferredWidth: 440
                preferredHeight: 300
                initialFocusItem: second

                contentItem: Row {
                    padding: Theme.space16
                    spacing: Theme.space8

                    Button {
                        id: first

                        text: "Remove"
                    }

                    Button {
                        id: second

                        text: "Cancel"
                    }
                }
            }
        }
    }

    function make() {
        const h = createTemporaryObject(dialogComponent, testCase)
        verify(h)
        return h
    }

    function cleanup() {
        testCase.Window.window.requestActivate()
        tryVerify(() => testCase.Window.window.active)
        Session.reset()
    }

    function test_size_place_and_look_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_size_place_and_look(data) {
        Session.dark = data.dark
        const h = make()
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        compare(h.dialog.width, 440)
        compare(h.dialog.height, 300)
        compare(h.dialog.x, (testCase.width - 440) / 2)
        compare(h.dialog.y, (testCase.height - 300) / 2 - Theme.space10)
        const surface = h.dialog.background
        compare(surface.elevation, FloatingSurface.Dialog)
        verify(Qt.colorEqual(surface.shape.color, Theme.pane))
        verify(Qt.colorEqual(surface.shape.border.color, Theme.borderStrong))
        compare(surface.shape.radius, Theme.radiusLarge)
        const shadow = findChild(surface, "shadow")
        verify(Qt.colorEqual(shadow.shadowColor, Theme.shadowDialogColor))
        compare(shadow.shadowVerticalOffset, Theme.shadowDialogOffsetY)
        compare(shadow.shadowBlur, Theme.shadowDialogBlur / Theme.shadowBlurMax)
        verify(h.dialog.modal)
        compare(h.dialog.header.height, Theme.dialogHeaderHeight)
        const title = findChild(h.dialog.header, "dialogTitle")
        compare(title.text, "Remove an account")
        compare(title.textStyle, Label.Heading)
        compare(title.Accessible.role, Accessible.Heading)
        compare(title.x, Theme.dialogHeaderPaddingLeft)
        compare(h.dialog.closeButton.text, "Close")
        compare(h.dialog.closeButton.iconSize, Theme.iconSm)
        compare(h.dialog.closeButton.x + h.dialog.closeButton.width,
                h.dialog.header.width - Theme.dialogHeaderPaddingRight)
    }

    function test_the_scrim_dims_then_darkens_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_the_scrim_dims_then_darkens(data) {
        Session.dark = data.dark
        const h = make()
        h.dialog.open()
        tryVerify(() => h.dialog.opened)
        waitForRendering(h)
        // The window is `window`; tinted toward itself it stays `window`, then the scrim darkens it.
        const image = grabImage(testCase)
        const pixel = image.pixel(2, testCase.height - 2)
        // The ground is white: the tint mixes it toward `window`, then `scrim` goes over it.
        const window = Theme.window
        const tint = Theme.scrimTint.a
        const scrim = Theme.scrim
        for (const channel of ["r", "g", "b"]) {
            const tinted = 1 - tint + window[channel] * tint
            const expected = tinted * (1 - scrim.a) + scrim[channel] * scrim.a
            verify(Math.abs(pixel[channel] - expected) < 2 / 255,
                   channel + ": " + pixel[channel] + " vs " + expected)
        }
    }

    function test_the_size_shrinks_with_the_window() {
        const h = make()
        h.dialog.preferredWidth = 2000
        h.dialog.preferredHeight = 2000
        h.dialog.open()
        tryVerify(() => h.dialog.opened)
        compare(h.dialog.width, testCase.width - 2 * Theme.dialogMargin)
        compare(h.dialog.height, testCase.height - 2 * Theme.dialogMargin)
        compare(h.dialog.y, Theme.dialogMargin)
        compare(h.dialog.x, Theme.dialogMargin)
    }

    // Where there is one pane at a time it keeps 12 px (§3.44).
    function test_a_narrow_window_leaves_it_more_room() {
        const h = make()
        h.dialog.preferredWidth = 2000
        h.dialog.preferredHeight = 2000
        const window = testCase.Window.window
        window.width = 500
        h.dialog.open()
        tryVerify(() => h.dialog.opened)
        tryCompare(h.dialog, "width", 476)
        compare(h.dialog.x, Theme.dialogMarginNarrow)
        compare(h.dialog.y, Theme.dialogMarginNarrow)
        window.width = testCase.width
        tryCompare(h.dialog, "x", Theme.dialogMargin)
    }

    function test_a_page_inside_has_a_way_back_data() {
        return [{ tag: "arrow", back: h => mouseClick(h.dialog.backButton), reason: Qt.OtherFocusReason },
                { tag: "Esc", back: () => keyClick(Qt.Key_Escape), reason: Qt.TabFocusReason },
                { tag: "Alt+Left", back: () => keyClick(Qt.Key_Left, Qt.AltModifier), reason: Qt.ShortcutFocusReason },
                { tag: "the Mac's", back: () => keyClick(Qt.Key_BracketLeft, Qt.ControlModifier),
                  reason: Qt.ShortcutFocusReason, system: "macos" }]
    }

    function test_a_page_inside_has_a_way_back(data) {
        Session.system = data.system ?? "linux"
        const h = make()
        const asked = []
        h.dialog.backRequested.connect(reason => asked.push(reason))
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        verify(!h.dialog.backButton.visible)
        const title = findChild(h.dialog.header, "dialogTitle")
        compare(title.text, "Remove an account")
        h.dialog.backText = "Settings"
        compare(title.text, "Settings")
        compare(h.dialog.backButton.Accessible.name, "Back to Settings")
        waitForRendering(h.dialog.contentItem)
        data.back(h)
        compare(asked, [data.reason])
        verify(h.dialog.opened, "it stays open")
        h.dialog.backText = ""
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.visible)
        compare(asked.length, 1)
    }

    // The arrow's hint says "Esc": pressed while the hint shows, it does that and doesn't only take the hint away.
    function test_esc_goes_back_from_the_arrow_s_own_hint() {
        const h = make()
        const asked = []
        h.dialog.backRequested.connect(reason => asked.push(reason))
        h.dialog.backText = "Settings"
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        h.dialog.backButton.forceActiveFocus(Qt.TabFocusReason)
        tryVerify(() => findChild(h.dialog.backButton, "toolTip").opened)
        keyClick(Qt.Key_Escape)
        compare(asked, [Qt.TabFocusReason])
    }

    function test_focus_goes_in_and_comes_back_data() {
        return [
            { tag: "Esc", how: "esc", shown: true },
            { tag: "Close", how: "close", shown: false },
            { tag: "close()", how: "call", shown: true }
        ]
    }

    function test_focus_goes_in_and_comes_back(data) {
        const h = make()
        h.opener.forceActiveFocus(Qt.TabFocusReason)
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        verify(h.second.activeFocus, "the initial focus item")
        verify(h.second.visualFocus, "opened from the keyboard, shown")
        if (data.how === "esc")
            keyClick(Qt.Key_Escape)
        else if (data.how === "close")
            mouseClick(h.dialog.closeButton)
        else
            h.dialog.close()
        tryVerify(() => !h.dialog.visible)
        verify(h.opener.activeFocus, "back where it was")
        compare(h.opener.visualFocus, data.shown)
    }

    // The fade is only to be looked at: keys and shortcuts reach the window right after Esc.
    function test_keys_right_after_esc() {
        const h = make()
        h.opener.forceActiveFocus(Qt.TabFocusReason)
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        keyClick(Qt.Key_Escape)
        verify(h.dialog.visible, "it still fades")
        verify(h.opener.activeFocus, "the focus is back at once")
        verify(!h.dialog.engaged)
        keySequence("Ctrl+J")
        compare(h.heard, 1, "a shortcut of the window")
        keyClick(Qt.Key_Tab)
        verify(h.behind.activeFocus)
        tryVerify(() => !h.dialog.visible)
        verify(h.behind.activeFocus, "the end of the fade moves nothing")
        // Opened again while it fades, it is whole.
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        keyClick(Qt.Key_Escape)
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened && h.dialog.modal && h.dialog.engaged)
        keySequence("Ctrl+J")
        compare(h.heard, 1, "the window waits again")
        keyClick(Qt.Key_Escape)
        verify(h.behind.activeFocus)
    }

    // What had the focus was hidden while the dialog was open: the window's content gets it,
    // not an item nobody sees.
    function test_focus_is_not_given_back_to_a_hidden_item() {
        const h = make()
        h.opener.forceActiveFocus(Qt.TabFocusReason)
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        h.opener.visible = false
        keyClick(Qt.Key_Escape)
        tryVerify(() => !h.dialog.visible)
        verify(!h.opener.activeFocus, "not the hidden opener")
        verify(testCase.Window.window.contentItem.activeFocus, "the window's content")
    }

    function test_opened_with_the_pointer_the_focus_is_not_shown() {
        const h = make()
        h.opener.forceActiveFocus(Qt.MouseFocusReason)
        h.dialog.openFromPointer()
        tryVerify(() => h.dialog.opened)
        verify(h.second.activeFocus)
        verify(!h.second.visualFocus)
    }

    // As the app has it: a window whose keyboard is in a scope of its own.
    Component {
        id: windowComponent

        Window {
            property alias behind: behind
            property alias dialog: dialog
            property alias choice: choice
            property alias other: other

            width: testCase.width
            height: testCase.height
            visible: true

            FocusScope {
                anchors.fill: parent
                focus: true

                Button {
                    id: behind

                    text: "Behind"
                    focus: true
                }
            }

            Dialog {
                id: dialog

                preferredWidth: 440
                preferredHeight: 300
                initialFocusItem: other

                contentItem: Column {
                    Button {
                        id: other

                        text: "Other"
                    }

                    DropDown {
                        id: choice

                        name: "Choice"
                        choices: ["One", "Two"]
                        currentIndex: 0
                    }
                }
            }
        }
    }

    // At the end of a menu's fade Qt would give the keyboard to the window behind the dialog, from the second
    // time on that the dialog is open.
    function test_a_menu_in_the_dialog_gives_the_keyboard_back_to_it() {
        const h = createTemporaryObject(windowComponent, testCase)
        h.requestActivate()
        tryVerify(() => h.active)
        const menu = findChild(h.choice, "dropDownMenu")
        for (const goesOn of [false, false, true]) {
            h.behind.forceActiveFocus(Qt.TabFocusReason)
            h.dialog.openFromKeyboard()
            tryVerify(() => h.dialog.opened)
            h.choice.forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Space)
            tryVerify(() => menu.opened)
            keyClick(Qt.Key_Escape)
            verify(h.choice.activeFocus)
            if (goesOn)
                h.other.forceActiveFocus(Qt.TabFocusReason)
            tryCompare(menu, "visible", false)
            verify((goesOn ? h.other : h.choice).visualFocus)
            h.dialog.close()
            tryCompare(h.dialog, "visible", false)
        }
    }

    // Esc, a line of the menu and a press outside: at no moment has anything else the keyboard, whether it is
    // behind the dialog, or remembered there although it is hidden.
    function test_no_way_of_closing_passes_behind_the_dialog_data() {
        return [{ tag: "escape" }, { tag: "line" }, { tag: "press outside" }, { tag: "press outside, right button" }]
    }

    function test_no_way_of_closing_passes_behind_the_dialog(data) {
        const h = createTemporaryObject(windowComponent, testCase)
        h.requestActivate()
        tryVerify(() => h.active)
        const menu = findChild(h.choice, "dropDownMenu")
        const passed = []
        const record = () => {
            const item = h.activeFocusItem
            if (item !== h.choice && item !== h.other && !(item instanceof MenuItem) && item !== menu.contentItem)
                passed.push(String(item))
        }
        h.behind.forceActiveFocus(Qt.TabFocusReason)
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        h.behind.visible = false
        for (let round = 0; round < 3; ++round) {
            h.choice.forceActiveFocus(Qt.TabFocusReason)
            keyClick(Qt.Key_Space)
            tryVerify(() => menu.opened)
            h.activeFocusItemChanged.connect(record)
            if (data.tag === "escape") {
                keyClick(Qt.Key_Escape)
            } else if (data.tag === "line") {
                keyClick(Qt.Key_Return)
            } else {
                mouseClick(h.dialog.contentItem, h.dialog.width - 10, h.dialog.contentItem.height - 10,
                           data.tag.endsWith("right button") ? Qt.RightButton : Qt.LeftButton)
            }
            tryCompare(menu, "visible", false)
            wait(0)
            h.activeFocusItemChanged.disconnect(record)
            compare(passed, [])
            verify(h.choice.activeFocus)
        }
    }

    // The keyboard is on the first item from the start, not from the end of the fade, and what is pressed
    // meanwhile counts.
    function test_keys_while_it_opens() {
        const h = make()
        h.opener.forceActiveFocus(Qt.TabFocusReason)
        h.dialog.openFromKeyboard()
        verify(h.second.activeFocus)
        verify(h.second.visualFocus)
        verify(!h.dialog.opened)
        keyClick(Qt.Key_Backtab)
        verify(h.first.activeFocus)
        tryVerify(() => h.dialog.opened)
        verify(h.first.activeFocus)

        // Closed there and opened again at once: it begins with its first item, not where it was left.
        keyClick(Qt.Key_Escape)
        verify(h.opener.activeFocus)
        verify(h.dialog.visible)
        h.dialog.openFromKeyboard()
        verify(h.second.activeFocus)
        keyClick(Qt.Key_Backtab)
        verify(h.first.activeFocus)
        tryVerify(() => h.dialog.opened)
        verify(h.first.activeFocus)
    }

    function test_tab_is_trapped() {
        const h = make()
        h.dialog.openFromKeyboard()
        tryVerify(() => h.dialog.opened)
        const seen = []
        for (let i = 0; i < 6; ++i) {
            keyClick(Qt.Key_Tab)
            verify(!h.opener.activeFocus && !h.behind.activeFocus, "never leaves the dialog")
            seen.push(h.first.activeFocus ? "first" : h.second.activeFocus ? "second"
                      : h.dialog.closeButton.activeFocus ? "close" : "?")
        }
        verify(seen.indexOf("?") < 0, seen.join(" "))
        verify(seen.indexOf("first") >= 0 && seen.indexOf("close") >= 0)
        for (let i = 0; i < 4; ++i) {
            keyClick(Qt.Key_Backtab)
            verify(!h.opener.activeFocus && !h.behind.activeFocus)
        }
    }

    function test_the_window_behind_is_inert() {
        const h = make()
        let clicked = 0
        h.behind.clicked.connect(() => clicked++)
        h.dialog.open()
        tryVerify(() => h.dialog.opened)
        mouseClick(h.behind)
        compare(clicked, 0)
        verify(h.dialog.visible, "a click outside does not close it")
    }
}
