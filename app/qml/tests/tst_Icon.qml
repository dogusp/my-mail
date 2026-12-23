import QtQuick
import QtTest
import MyMail

TestCase {
    id: testCase

    name: "Icon"

    function cleanup() {
        Session.reset()
    }
    width: 200
    height: 200
    visible: true
    when: windowShown

    Component {
        id: iconComponent

        Icon {}
    }

    Component {
        id: markComponent

        AppMark {}
    }

    function makeIcon(properties) {
        const icon = createTemporaryObject(iconComponent, testCase, properties || {})
        verify(icon, "the icon is created")
        return icon
    }

    function test_every_icon_file_loads_data() {
        return [
            { tag: "check", glyph: "check" },
            { tag: "chevron-down", glyph: "chevron-down" },
            { tag: "chevron-left", glyph: "chevron-left" },
            { tag: "chevron-right", glyph: "chevron-right" },
            { tag: "error", glyph: "error" },
            { tag: "grip", glyph: "grip" },
            { tag: "info", glyph: "info" },
            { tag: "lock", glyph: "lock" },
            { tag: "more", glyph: "more" },
            { tag: "offline", glyph: "offline" },
            { tag: "warning", glyph: "warning" },
            { tag: "mail", glyph: "mail" },
            { tag: "window-close", glyph: "window-close" },
            { tag: "window-maximize", glyph: "window-maximize" },
            { tag: "window-minimize", glyph: "window-minimize" },
            { tag: "window-restore", glyph: "window-restore" }
        ]
    }

    function test_every_icon_file_loads(data) {
        const icon = makeIcon({ glyph: data.glyph })
        verify(String(icon.source).endsWith("/resources/icons/" + data.glyph + ".svg"), icon.source)
        tryCompare(icon, "status", Image.Ready)
    }

    function test_default_size_and_colour() {
        const icon = makeIcon({ glyph: "mail" })
        compare(icon.width, Theme.icon)
        compare(icon.height, Theme.icon)
        compare(icon.sourceSize.width, Theme.icon)
        verify(Qt.colorEqual(icon.color, Theme.muted))
    }

    function test_size_and_colour_can_be_set() {
        const icon = makeIcon({ glyph: "window-close", size: Theme.iconSm, color: Theme.text })
        compare(icon.width, 12)
        compare(icon.sourceSize.height, 12)
        verify(Qt.colorEqual(icon.color, Theme.text))
    }

    // The drag grip is the one glyph that is not square (DESIGN §3.10: 12 × 16).
    function test_a_glyph_that_is_not_square() {
        const icon = makeIcon({ glyph: "grip", glyphWidth: Theme.gripWidth, glyphHeight: Theme.gripHeight })
        tryCompare(icon, "status", Image.Ready)
        compare(icon.width, Theme.gripWidth)
        compare(icon.height, Theme.gripHeight)
        compare(icon.sourceSize.width, Theme.gripWidth)
        compare(icon.sourceSize.height, Theme.gripHeight)
    }

    function test_no_glyph_loads_nothing() {
        const icon = makeIcon()
        compare(String(icon.source), "")
        compare(icon.status, Image.Null)
    }

    // Only the shipped icons load: any other name draws nothing, loads nothing and warns about
    // nothing (a name is never turned into a path to some other file).
    function test_an_unknown_glyph_draws_and_loads_nothing_data() {
        return [
            { tag: "unknown", glyph: "no-such-icon" },
            { tag: "a path", glyph: "../fonts/UbuntuSans-Variable" },
            { tag: "a url", glyph: "https://example.invalid/x" },
            { tag: "almost", glyph: "mail " }
        ]
    }

    function test_an_unknown_glyph_draws_and_loads_nothing(data) {
        const icon = makeIcon({ glyph: data.glyph })
        verify(!icon.known)
        verify(!icon.visible)
        compare(String(icon.source), "")
        compare(icon.status, Image.Null)
    }

    function test_an_unknown_glyph_after_a_known_one_leaves_no_picture() {
        const icon = makeIcon({ glyph: "window-close", size: 16, color: "#ff0000", x: 10, y: 10 })
        tryCompare(icon, "status", Image.Ready)
        waitForRendering(icon)
        verify(redPixels(grabImage(testCase), 10, 10) > 0)
        icon.glyph = "no-such-icon"
        verify(!icon.visible)
        waitForRendering(testCase)
        compare(redPixels(grabImage(testCase), 10, 10), 0)
    }

    function test_every_shipped_icon_is_known() {
        const icon = makeIcon()
        compare(icon.shipped.length, 74)
        for (const name of icon.shipped) {
            icon.glyph = name
            verify(icon.known, name)
        }
    }

    function test_icons_are_hidden_from_screen_readers() {
        const icon = makeIcon({ glyph: "mail" })
        verify(icon.Accessible.ignored)
    }

    function test_changing_the_glyph_loads_the_new_file() {
        const icon = makeIcon({ glyph: "window-maximize" })
        tryCompare(icon, "status", Image.Ready)
        icon.glyph = "window-restore"
        verify(String(icon.source).endsWith("/resources/icons/window-restore.svg"))
        tryCompare(icon, "status", Image.Ready)
        icon.glyph = ""
        verify(!icon.visible, "no glyph, nothing drawn")
        icon.glyph = "mail"
        verify(icon.visible)
        verify(String(icon.source).endsWith("/resources/icons/mail.svg"))
        tryCompare(icon, "status", Image.Ready)
    }

    function test_a_cleared_glyph_leaves_no_picture_behind() {
        const icon = makeIcon({ glyph: "window-close", size: 16, color: "#ff0000", x: 10, y: 10 })
        tryCompare(icon, "status", Image.Ready)
        waitForRendering(icon)
        verify(redPixels(grabImage(testCase), 10, 10) > 0, "drawn while it has a glyph")
        icon.glyph = ""
        waitForRendering(testCase)
        compare(redPixels(grabImage(testCase), 10, 10), 0, "nothing left after clearing it")
    }

    // How many pixels of the 16 px square at (left, top) are drawn in pure red.
    function redPixels(image, left, top) {
        let count = 0
        for (let x = left; x < left + 16; ++x)
            for (let y = top; y < top + 16; ++y) {
                const p = image.pixel(x, y)
                if (p.r > 0.9 && p.g < 0.1 && p.b < 0.1)
                    ++count
            }
        return count
    }

    function test_changing_the_size_redraws_at_that_size() {
        const icon = makeIcon({ glyph: "mail" })
        icon.size = Theme.iconLg
        compare(icon.width, Theme.iconLg)
        compare(icon.height, Theme.iconLg)
        compare(icon.sourceSize.width, Theme.iconLg)
        compare(icon.sourceSize.height, Theme.iconLg)
    }

    function test_the_default_colour_follows_the_theme() {
        const icon = makeIcon({ glyph: "mail" })
        Session.dark = true
        verify(Qt.colorEqual(icon.color, "#9aa3b2"))
        Session.dark = false
        verify(Qt.colorEqual(icon.color, "#565d6a"))
    }

    function test_the_tint_is_drawn_and_the_black_source_is_not() {
        const icon = makeIcon({ glyph: "window-close", size: 16, color: "#ff0000", x: 10, y: 10 })
        tryCompare(icon, "status", Image.Ready)
        waitForRendering(icon)
        const image = grabImage(testCase)
        verify(redPixels(image, 10, 10) > 0, "some pixels are drawn in the tint colour")
        for (let x = 10; x < 26; ++x)
            for (let y = 10; y < 26; ++y) {
                const p = image.pixel(x, y)
                verify(!(p.r < 0.1 && p.g < 0.1 && p.b < 0.1 && p.a > 0.9),
                       "a black source pixel at " + x + "," + y)
            }
    }

    // --- The app mark (§2.11) ----------------------------------------------------------------------

    function test_the_app_mark_follows_the_accent_data() {
        return [
            { tag: "Orange, dark", dark: true, accent: "#ef845e" },
            { tag: "Orange, light", dark: false, accent: "#a53c17" },
            { tag: "Blue, dark", dark: true, accent: "#62a9ef" },
            { tag: "Blue, light", dark: false, accent: "#005db9" },
            { tag: "Purple, dark", dark: true, accent: "#aa9ee6" },
            { tag: "Purple, light", dark: false, accent: "#6051af" },
            { tag: "Red, dark", dark: true, accent: "#e98798" },
            { tag: "Red, light", dark: false, accent: "#b12a41" },
            { tag: "Magenta, dark", dark: true, accent: "#d08fd0" },
            { tag: "Magenta, light", dark: false, accent: "#8f3d8f" },
            { tag: "Sage, dark", dark: true, accent: "#9daba0" },
            { tag: "Sage, light", dark: false, accent: "#516254" },
            { tag: "Olive, dark", dark: true, accent: "#8eb25f" },
            { tag: "Olive, light", dark: false, accent: "#3c6a01" },
            { tag: "Warty Brown, dark", dark: true, accent: "#c6ac8e" },
            { tag: "Warty Brown, light", dark: false, accent: "#715b42" },
            { tag: "Prussian Green, dark", dark: true, accent: "#7bb0ae" },
            { tag: "Prussian Green, light", dark: false, accent: "#266866" },
            { tag: "Yellow, dark", dark: true, accent: "#d6a640" },
            { tag: "Yellow, light", dark: false, accent: "#805700" },
        ]
    }

    function test_the_app_mark_follows_the_accent(data) {
        Session.dark = data.dark
        Session.accent = data.accent
        const mark = createTemporaryObject(markComponent, testCase)
        verify(mark)
        compare(mark.width, Theme.appMarkSize)
        compare(mark.radius, Theme.radiusTile)
        for (const part of ["markLetter", "markLines", "markEnvelope"])
            tryCompare(findChild(mark, part), "status", Image.Ready)
        waitForRendering(mark)
        const image = grabImage(mark)
        // Places in the icon's drawing, a tile of 112 that starts at 8.
        const at = (x, y) => image.pixel(Math.floor((x - 8) / 2), Math.floor((y - 8) / 2))
        const luminance = (colour) => {
            const line = (value) => value <= 0.04045 ? value / 12.92 : Math.pow((value + 0.055) / 1.055, 2.4)
            return 0.2126 * line(colour.r) + 0.7152 * line(colour.g) + 0.0722 * line(colour.b)
        }
        const contrast = (one, other) => {
            const both = [luminance(one), luminance(other)]
            return (Math.max(...both) + 0.05) / (Math.min(...both) + 0.05)
        }
        const tile = at(16, 64)
        const letter = at(64, 62)
        const envelope = at(64, 90)
        verify(Qt.colorEqual(tile, Theme.accent), "tile " + tile)
        verify(Qt.colorEqual(letter, Theme.accentOn), "letter " + letter)
        verify(Qt.colorEqual(at(64, 40), Theme.accent), "line " + at(64, 40))
        verify(contrast(envelope, tile) >= 1.9, "envelope on its tile " + contrast(envelope, tile))
        verify(contrast(envelope, letter) >= 1.9, "envelope before the letter " + contrast(envelope, letter))
    }
}
