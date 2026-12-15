import QtQuick
import QtTest
import MyMail

// Kbd, Avatar, Spinner and FloatingSurface.
TestCase {
    id: testCase

    name: "SmallControls"
    width: 400
    height: 300
    visible: true
    when: windowShown

    Component {
        id: kbdComponent

        Kbd {
            x: 10
            y: 10
            keys: "Alt+Down"
        }
    }

    Component {
        id: avatarComponent

        Avatar {
            x: 10
            y: 10
            initials: "JE"
        }
    }

    Component {
        id: spinnerComponent

        Spinner {
            x: 10
            y: 10
        }
    }

    Component {
        id: surfaceComponent

        FloatingSurface {
            x: 50
            y: 50
            width: 200
            height: 100
        }
    }

    function cleanup() {
        Session.reset()
    }

    function test_kbd_data() {
        return [{ tag: "light", dark: false }, { tag: "dark", dark: true }]
    }

    function test_kbd(data) {
        Session.dark = data.dark
        const kbd = createTemporaryObject(kbdComponent, testCase)
        const text = kbd.children[0]
        compare(text.text, "Alt+Down")
        compare(text.textFormat, Text.PlainText)
        compare(text.font.pixelSize, Theme.textXs)
        compare(text.font.weight, Theme.weightMedium)
        verify(Qt.colorEqual(text.color, Theme.muted))
        verify(Qt.colorEqual(kbd.border.color, Theme.border))
        compare(kbd.radius, Theme.radiusSmall)
        compare(kbd.width, text.implicitWidth + 2 * Theme.kbdPaddingHorizontal + 2 * Theme.borderWidth)
        verify(kbd.Accessible.ignored)
        kbd.enabled = false
        verify(Qt.colorEqual(text.color, Theme.faint))
        kbd.keys = ""
        verify(!kbd.visible)
    }

    function test_avatar() {
        const avatar = createTemporaryObject(avatarComponent, testCase)
        compare(avatar.width, Theme.avatarMd)
        compare(avatar.radius, Theme.avatarMd / 2)
        verify(Qt.colorEqual(avatar.color, Theme.avatar))
        const text = avatar.children[0]
        compare(text.text, "JE")
        compare(text.textFormat, Text.PlainText)
        compare(text.font.pixelSize, Theme.textMd)
        compare(text.font.weight, Theme.weightSemiBold)
        verify(Qt.colorEqual(text.color, Theme.textSoft))
        verify(avatar.Accessible.ignored)
        avatar.size = Theme.avatarSm
        compare(avatar.width, Theme.avatarSm)
    }

    function test_spinner() {
        const spinner = createTemporaryObject(spinnerComponent, testCase)
        compare(spinner.width, Theme.spinnerSize)
        compare(spinner.height, Theme.spinnerSize)
        verify(spinner.visible)
        tryVerify(() => spinner.turning)
        compare(spinner.children[0].border.width, Theme.spinnerStroke)
        verify(Qt.colorEqual(spinner.children[0].border.color, Theme.border))
        spinner.running = false
        tryVerify(() => !spinner.turning)
        spinner.running = true
        tryVerify(() => spinner.turning)
        spinner.visible = false
        tryVerify(() => !spinner.turning, 1000, "hidden, it does not turn")
    }

    function test_spinner_with_reduced_motion() {
        Session.reduceMotion = true
        const spinner = createTemporaryObject(spinnerComponent, testCase)
        verify(!spinner.visible)
        verify(!spinner.turning)
        verify(spinner.Accessible.ignored)
    }

    function test_surfaces_data() {
        return [
            { tag: "popup, light", dark: false, elevation: FloatingSurface.Popup, fill: "raised",
              radius: "radiusCard", y: "shadowPopupOffsetY", blur: "shadowPopupBlur", colour: "shadowPopupColor" },
            { tag: "popup, dark", dark: true, elevation: FloatingSurface.Popup, fill: "raised",
              radius: "radiusCard", y: "shadowPopupOffsetY", blur: "shadowPopupBlur", colour: "shadowPopupColor" },
            { tag: "dialog, light", dark: false, elevation: FloatingSurface.Dialog, fill: "pane",
              radius: "radiusLarge", y: "shadowDialogOffsetY", blur: "shadowDialogBlur", colour: "shadowDialogColor" },
            { tag: "dialog, dark", dark: true, elevation: FloatingSurface.Dialog, fill: "pane",
              radius: "radiusLarge", y: "shadowDialogOffsetY", blur: "shadowDialogBlur", colour: "shadowDialogColor" }
        ]
    }

    function test_surfaces(data) {
        Session.dark = data.dark
        const surface = createTemporaryObject(surfaceComponent, testCase, { elevation: data.elevation })
        verify(Qt.colorEqual(surface.shape.color, Theme[data.fill]))
        verify(Qt.colorEqual(surface.shape.border.color, Theme.borderStrong))
        compare(surface.shape.border.width, Theme.borderWidth)
        compare(surface.shape.radius, Theme[data.radius])
        verify(surface.shape.visible, "drawn even where shader effects are not")
        const shadow = findChild(surface, "shadow")
        verify(Qt.colorEqual(shadow.shadowColor, Theme[data.colour]))
        compare(shadow.shadowVerticalOffset, Theme[data.y])
        compare(shadow.shadowHorizontalOffset, 0)
        compare(shadow.blurMax, Theme.shadowBlurMax)
        compare(shadow.shadowBlur, Theme[data.blur] / Theme.shadowBlurMax)
        // The surface itself is on screen whatever renders the scene.
        waitForRendering(surface)
        const image = grabImage(testCase)
        const centre = image.pixel(150, 100)
        verify(Qt.colorEqual(centre, Theme[data.fill]), centre + " is the surface")
    }
}
