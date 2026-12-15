import QtQuick
import QtTest
import MyMail

// The text button (DESIGN §3.3 `tx`): Back, Details, the sign-in links and a toast's action.
TestCase {
    id: testCase

    name: "TextButton"
    width: 400
    height: 200
    visible: true
    when: windowShown

    Component {
        id: component

        TextButton {
            x: 20
            y: 20
            text: "Didn't see a page? Open it again"
        }
    }

    function make(properties) {
        const button = createTemporaryObject(component, testCase, properties || {})
        verify(button)
        return button
    }

    function text(button) {
        return button.contentItem.children[1]
    }

    function init() {
        mouseMove(testCase, testCase.width - 1, testCase.height - 1)
    }

    function cleanup() {
        Session.reset()
    }

    function test_defaults() {
        const button = make()
        compare(button.height, Theme.control)
        compare(button.leftPadding, Theme.textButtonPadding)
        compare(button.rightPadding, Theme.textButtonPadding)
        compare(button.font.pixelSize, Theme.textBase)
        compare(button.font.weight, Theme.weightMedium)
        compare(button.background.radius, Theme.radiusControl)
        compare(button.background.color.a, 0, "no fill at rest")
        compare(button.focusPolicy, Qt.TabFocus)
        compare(text(button).textFormat, Text.PlainText)
        verify(!findChild(button, "icon").visible, "no glyph, no icon")
        compare(button.Accessible.role, Accessible.Button)
        compare(button.Accessible.name, "Didn't see a page? Open it again")
    }

    function test_tones_data() {
        return [
            { tag: "accent, light", dark: false, tone: TextButton.Accent, rest: "accent", hover: "accentHover" },
            { tag: "accent, dark", dark: true, tone: TextButton.Accent, rest: "accent", hover: "accentHover" },
            { tag: "muted, light", dark: false, tone: TextButton.Muted, rest: "muted", hover: "muted" },
            { tag: "muted, dark", dark: true, tone: TextButton.Muted, rest: "muted", hover: "muted" },
            { tag: "soft, light", dark: false, tone: TextButton.Soft, rest: "textSoft", hover: "textSoft" },
            { tag: "soft, dark", dark: true, tone: TextButton.Soft, rest: "textSoft", hover: "textSoft" }
        ]
    }

    function test_tones(data) {
        Session.dark = data.dark
        const button = make({ tone: data.tone, iconName: "chevron-left" })
        verify(Qt.colorEqual(button.toneColor, Theme[data.rest]))
        verify(Qt.colorEqual(findChild(button, "icon").color, Theme[data.rest]), "the glyph follows")
        mouseMove(button, button.width / 2, button.height / 2)
        tryVerify(() => button.hovered)
        verify(Qt.colorEqual(button.toneColor, Theme[data.hover]))
        tryVerify(() => Qt.colorEqual(button.background.color, Theme.hover), 1000, "hover overlay")
        mousePress(button)
        tryVerify(() => Qt.colorEqual(button.background.color, Theme.press))
        mouseRelease(button)
    }

    function test_icon_and_strong() {
        const button = make({ iconName: "chevron-right", iconSize: Theme.iconSm, strong: true })
        const icon = findChild(button, "icon")
        verify(icon.visible)
        compare(icon.size, Theme.iconSm)
        compare(button.contentItem.spacing, Theme.space4)
        compare(button.font.weight, Theme.weightSemiBold)
    }

    function test_disabled() {
        const button = make({ enabled: false })
        verify(Qt.colorEqual(button.toneColor, Theme.faint))
        mouseMove(button, 10, 10)
        wait(Theme.durationFast)
        verify(!button.hovered)
        compare(button.background.color.a, 0)
    }

    function test_keys_and_clicks() {
        const button = make({ shortcut: "Ctrl+Z" })
        let clicks = 0
        button.clicked.connect(() => clicks++)
        mouseClick(button)
        compare(clicks, 1)
        verify(!button.activeFocus, "a click leaves the focus")
        button.forceActiveFocus(Qt.TabFocusReason)
        verify(findChild(button, "focusRing").visible)
        keyClick(Qt.Key_Space)
        tryCompare(button, "pressed", false)
        compare(clicks, 2)
        keyClick(Qt.Key_Return)
        tryVerify(() => clicks === 3)
        compare(button.Accessible.description, "Shortcut: Ctrl+Z")
    }
}
