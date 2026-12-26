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
        id: ownedSpinnerComponent

        Spinner { visible: true }
    }

    Component {
        id: waitingComponent

        WaitingLine {
            waiting: false
            words: "Reading the file…"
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
        compare(spinner.implicitWidth, 0)
        // Whatever its owner says of `visible`, nothing turns and nothing is drawn.
        const owned = createTemporaryObject(ownedSpinnerComponent, testCase)
        verify(!owned.turning)
        for (const part of owned.children)
            verify(!part.visible)
        Session.reduceMotion = false
        tryVerify(() => owned.turning)
        Session.reduceMotion = true
        verify(!owned.turning)
    }

    function test_what_is_waited_for_is_said_in_words() {
        const line = createTemporaryObject(waitingComponent, testCase)
        const said = []
        line.announced.connect(text => said.push(text))
        verify(!line.visible)
        wait(20)
        compare(said, [])
        line.waiting = true
        verify(line.visible)
        tryCompare(said, "length", 1)
        compare(said, ["Reading the file…"])
        compare(findChild(line, "waitingWords").text, "Reading the file…")
        line.words = "Reading the next file…"
        tryCompare(said, "length", 2)
        Session.reduceMotion = true
        verify(findChild(line, "waitingWords").visible, "the words stand alone")
        tryCompare(findChild(line, "waitingWords"), "x", 0)
        verify(line.width > 0)
        line.waiting = false
        verify(!line.visible)
        compare(line.width, 0, "nothing is kept free for it")
        compare(line.height, 0)
        wait(20)
        compare(said.length, 2)
    }

    function test_surfaces_data() {
        return [
            { tag: "popup, light", dark: false, elevation: FloatingSurface.Popup, fill: "raised",
              radius: "radiusFloating", y: "shadowPopupOffsetY", blur: "shadowPopupBlur", colour: "shadowPopupColor" },
            { tag: "popup, dark", dark: true, elevation: FloatingSurface.Popup, fill: "raised",
              radius: "radiusFloating", y: "shadowPopupOffsetY", blur: "shadowPopupBlur", colour: "shadowPopupColor" },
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

    // --- On and off, as a screen reader hears it ------------------------------------------------

    function test_what_is_on_is_heard_data() {
        return [
            { tag: "switch", type: "Switch", state: "on", on: true, off: false },
            { tag: "check box", type: "CheckBox", state: "value", on: CheckMark.On, off: CheckMark.Off },
            { tag: "segment", type: "SegmentButton", state: "current", on: true, off: false },
            { tag: "format", type: "FormatButton", state: "on", on: true, off: false },
            { tag: "filter", type: "FilterChip", state: "active", on: true, off: false },
            { tag: "menu item", type: "MenuItem", state: "marked", on: true, off: false, more: "; markable: true" }
        ]
    }

    // Only the owner's state is heard: from the start, after a press nobody answered, and when Qt's
    // button wrote its own.
    function test_what_is_on_is_heard(data) {
        const button = createTemporaryQmlObject("import MyMail; " + data.type + " { text: \"One\"" + (data.more ?? "")
                                                + "; " + data.state + ": " + data.on + " }", testCase)
        verify(button.Accessible.checkable)
        verify(button.Accessible.checked, "on from the start")
        mouseClick(button)
        verify(button.Accessible.checked, "a refused click")
        button.forceActiveFocus(Qt.TabFocusReason)
        keyClick(Qt.Key_Space)
        verify(button.Accessible.checked, "a refused Space")
        button[data.state] = data.off
        verify(!button.Accessible.checked)
        button.checked = true
        verify(!button.Accessible.checked, "Qt's own state is not heard")
        button[data.state] = data.on
        verify(button.Accessible.checked)
        button.checked = false
        verify(button.Accessible.checked)
        button.checkable = true
        button.checkable = false
        verify(button.Accessible.checkable && button.Accessible.checked)
    }

    function test_what_only_acts_is_not_heard_as_off() {
        for (const what of ["FormatButton { switches: false;", "MenuItem { markable: true; chooses: false;",
                            "MenuItem {", "FilterChip { opens: true;"]) {
            const button = createTemporaryQmlObject("import MyMail; " + what + " text: \"One\" }", testCase)
            verify(!button.Accessible.checkable, what)
        }
    }
}
