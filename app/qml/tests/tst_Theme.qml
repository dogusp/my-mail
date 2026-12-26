import QtQuick
import QtTest
import MyMail

TestCase {
    id: testCase

    name: "Theme"

    // Every colour role of DESIGN.md §2.1 and §2.9. Their values are compared with DESIGN.md's
    // tables by `theme_matches_design` (app/tests/qml.rs); this checks that both themes have them.
    readonly property var colourTokens: [
        "window", "pane", "raised", "border", "borderStrong", "text", "textSoft", "muted",
        "faint", "accent", "accentOn", "accentHover", "link", "selection", "selectionInactive",
        "avatar", "hover", "press", "accentFill", "accentFillHover", "accentFillPress", "controlOn", "titleButton",
        "titleButtonHover", "titleButtonPress", "focusRing", "positive", "warning",
        "negative", "negativeHover", "scrimTint", "scrim", "shadowPopupColor", "shadowDialogColor"
    ]

    function cleanup() {
        Session.reset()
    }

    // --- Tokens ---------------------------------------------------------------------------------

    function test_every_colour_token_exists_in_both_themes_data() {
        return [{ tag: "dark", theme: "dark" }, { tag: "light", theme: "light" }]
    }

    function test_every_colour_token_exists_in_both_themes(data) {
        Session.dark = data.theme === "dark"
        for (const token of colourTokens) {
            const value = Theme[token]
            verify(value !== undefined, token + " is missing")
            verify(value.valid, token + " is not a valid colour")
        }
    }

    function test_overlays_are_text_at_the_designed_opacity_data() {
        return [
            { tag: "dark", theme: "dark", hover: 0.07, press: 0.11, scrim: Qt.rgba(0, 0, 0, 0.40) },
            { tag: "light", theme: "light", hover: 0.06, press: 0.10,
              scrim: Qt.rgba(36 / 255, 36 / 255, 36 / 255, 0.20) }
        ]
    }

    function test_overlays_are_text_at_the_designed_opacity(data) {
        Session.dark = data.theme === "dark"
        const text = Theme.text
        verify(Qt.colorEqual(Theme.hover, Qt.rgba(text.r, text.g, text.b, data.hover)))
        verify(Qt.colorEqual(Theme.press, Qt.rgba(text.r, text.g, text.b, data.press)))
        // The circle of a window button.
        verify(Qt.colorEqual(Theme.titleButton, Qt.rgba(text.r, text.g, text.b, 0.09)))
        verify(Qt.colorEqual(Theme.titleButtonHover, Qt.rgba(text.r, text.g, text.b, 0.16)))
        verify(Qt.colorEqual(Theme.titleButtonPress, Qt.rgba(text.r, text.g, text.b, 0.20)))
        verify(Qt.colorEqual(Theme.scrim, data.scrim))
        const ground = Theme.window
        verify(Qt.colorEqual(Theme.scrimTint, Qt.rgba(ground.r, ground.g, ground.b, 0.45)))
    }

    // DESIGN §2.12: each of the ten colours of text has a shade of its own while writing.
    function test_the_colours_of_text_are_shown_in_shades_that_read_data() {
        return [{ tag: "dark", dark: true }, { tag: "light", dark: false }]
    }

    function test_the_colours_of_text_are_shown_in_shades_that_read(data) {
        Session.dark = data.dark
        const part = (value) => value <= 0.04045 ? value / 12.92 : Math.pow((value + 0.055) / 1.055, 2.4)
        const luminance = (c) => 0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b)
        const shown = Theme.inksShown().map(colour => colour.toString())
        compare(new Set(shown).size, 10)
        Theme.inks().forEach((ink, at) => {
            compare(Theme.inkShown(ink).toString(), shown[at])
            const both = [luminance(Theme.inkShown(ink)), luminance(Theme.window)]
            verify((Math.max(...both) + 0.05) / (Math.min(...both) + 0.05) >= 4.5, ink + " as " + shown[at])
        })
        compare(Theme.inkShown("#123456").toString(), "#123456", "a colour of another mail program stays")
    }

    function test_easing_tokens() {
        compare(Theme.easeIn, Easing.OutCubic)
        compare(Theme.easeOut, Easing.InCubic)
    }

    function test_light_and_dark_differ_in_every_surface_and_text_colour() {
        for (const token of ["window", "pane", "raised", "border", "text", "muted", "accent",
                             "accentFill", "selection", "positive", "negative"]) {
            Session.dark = true
            // A string, not the colour: QML colour reads are live references.
            const dark = String(Theme[token])
            Session.dark = false
            verify(!Qt.colorEqual(Theme[token], dark), token + " is the same in both themes")
        }
    }

    // --- Modes come from the core ---------------------------------------------------------------

    function test_the_core_decides_dark_or_light() {
        Session.dark = true
        verify(Theme.dark)
        Session.dark = false
        verify(!Theme.dark)
    }

    function test_without_a_word_from_the_core_the_theme_is_light_normal_and_moving() {
        verify(!Theme.dark)
        verify(!Theme.highContrast)
        verify(!Theme.reduceMotion)
        verify(!Theme.compact)
        compare(Theme.textScale, 1.0)
    }

    function test_modes_are_read_only_for_qml_data() {
        return [
            { tag: "dark", value: true }, { tag: "highContrast", value: true },
            { tag: "reduceMotion", value: true }, { tag: "compact", value: true },
            { tag: "textScale", value: 1.5 }
        ]
    }

    // QML cannot change a mode: only the core can, through Session.
    function test_modes_are_read_only_for_qml(data) {
        const before = Theme[data.tag]
        let refused = false
        try {
            Theme[data.tag] = data.value
        } catch (error) {
            refused = true
        }
        verify(refused, data.tag + " accepted a write")
        compare(Theme[data.tag], before)
    }

    // --- System preferences ---------------------------------------------------------------------

    function test_higher_contrast_uses_strong_borders_and_soft_text_data() {
        return [{ tag: "dark", theme: "dark" }, { tag: "light", theme: "light" }]
    }

    function test_higher_contrast_uses_strong_borders_and_soft_text(data) {
        Session.dark = data.theme === "dark"
        Session.highContrast = false
        verify(!Qt.colorEqual(Theme.border, Theme.borderStrong))
        verify(!Qt.colorEqual(Theme.muted, Theme.textSoft))
        Session.highContrast = true
        verify(Qt.colorEqual(Theme.border, Theme.borderStrong))
        verify(Qt.colorEqual(Theme.muted, Theme.textSoft))
    }

    // A line that says where something ends is seen on everything it stands on (WCAG 1.4.11).
    function test_the_strong_border_of_higher_contrast_is_seen_data() {
        return [{ tag: "dark", dark: true }, { tag: "light", dark: false }]
    }

    function test_the_strong_border_of_higher_contrast_is_seen(data) {
        const part = value => value <= 0.04045 ? value / 12.92 : Math.pow((value + 0.055) / 1.055, 2.4)
        const light = colour => 0.2126 * part(colour.r) + 0.7152 * part(colour.g) + 0.0722 * part(colour.b)
        const contrast = (one, other) => {
            const [low, high] = [light(one), light(other)].sort((a, b) => a - b)
            return (high + 0.05) / (low + 0.05)
        }
        Session.dark = data.dark
        Session.highContrast = true
        for (const ground of ["window", "pane", "raised", "selection", "selectionInactive"])
            verify(contrast(Theme.borderStrong, Theme[ground]) >= 3, ground + ": " + contrast(Theme.borderStrong, Theme[ground]))
    }

    function test_no_target_is_lower_than_a_pointer_needs() {
        Session.textScale = 0.9
        for (const compact of [false, true]) {
            Session.compactDensity = compact
            for (const token of ["folderRowHeight", "controlSm", "allDayRow", "smallMonthRow", "calendarRow"])
                verify(Theme[token] >= 24, token + ": " + Theme[token])
        }
    }

    function test_reduced_motion_stops_movement_and_keeps_short_fades() {
        Session.reduceMotion = false
        compare(Theme.fadeNormal, 150)
        compare(Theme.moveNormal, 150)
        compare(Theme.moveSlow, 200)
        Session.reduceMotion = true
        compare(Theme.fadeNormal, 100)
        compare(Theme.moveNormal, 0)
        compare(Theme.moveSlow, 0)
        compare(Theme.durationFast, 100)
    }

    function test_compact_density_shrinks_rows_and_drops_the_avatar() {
        compare(Theme.messageRowHeight, 78)
        compare(Theme.messageRowPadding, 10)
        compare(Theme.messageRowLines, 3)
        compare(Theme.messageRowAvatar, Theme.avatarSm)
        compare(Theme.messageRowShortHeight, 59)
        compare(Theme.folderRowHeight, 30)
        compare(Theme.groupHeaderHeight, 28)
        Session.compactDensity = true
        verify(Theme.compact)
        compare(Theme.messageRowHeight, 50)
        compare(Theme.messageRowPadding, 6)
        compare(Theme.messageRowLines, 2)
        compare(Theme.messageRowAvatar, 0)
        compare(Theme.messageRowShortHeight, 50)
        compare(Theme.folderRowHeight, 26)
        compare(Theme.groupHeaderHeight, 28)
    }

    // Text size scales type, lines, controls and rows: sizes rounded to whole pixels, line heights
    // to half pixels; spacing, radii, borders and icons stay.
    function test_text_scale_grows_type_controls_and_rows_only() {
        Session.textScale = 1.5
        compare(Theme.textMd, 20)        // 13 × 1.5 = 19.5
        compare(Theme.textMdLine, 27)
        compare(Theme.textLg, 23)        // 22.5
        compare(Theme.control, 48)
        compare(Theme.controlSm, 39)
        compare(Theme.messageRowHeight, 117)
        compare(Theme.folderRowHeight, 45)
        compare(Theme.paletteRowHeight, 54)
        compare(Theme.noteLine, 29.5)    // 19.5 × 1.5 = 29.25
        compare(Theme.buttonCompactHeight, 45)
        compare(Theme.menuRowHeight, 48)
        compare(Theme.controlToastClose, 42)
        compare(Theme.avatarMd, 36)
        compare(Theme.spinnerSize, 16)
        compare(Theme.space12, 12)
        compare(Theme.radiusControl, 6)
        compare(Theme.borderWidth, 1)
        compare(Theme.icon, 16)
        compare(Theme.headerHeight, 44)
        Session.textScale = 0.9
        compare(Theme.textMd, 12)        // 11.7
        compare(Theme.textXs, 10)        // 9.9
        compare(Theme.control, 29)       // 28.8
        compare(Theme.noteLine, 17.5)    // 17.55
        Session.textScale = 1.0
        compare(Theme.noteLine, 19.5)    // as designed
    }

    // --- Fonts ----------------------------------------------------------------------------------

    function test_bundled_fonts_load_from_the_application_data() {
        return [
            { tag: "sans", loader: "sansFont", family: "Ubuntu Sans", file: "UbuntuSans-Variable.ttf" },
            { tag: "sans italic", loader: "sansItalicFont", family: "Ubuntu Sans",
              file: "UbuntuSans-Italic-Variable.ttf" },
            { tag: "mono", loader: "monoFont", family: "Ubuntu Sans Mono",
              file: "UbuntuSansMono-Variable.ttf" },
            { tag: "mono italic", loader: "monoItalicFont", family: "Ubuntu Sans Mono",
              file: "UbuntuSansMono-Italic-Variable.ttf" }
        ]
    }

    function test_bundled_fonts_load_from_the_application(data) {
        const loader = Theme[data.loader]
        tryCompare(loader, "status", FontLoader.Ready)
        compare(loader.name, data.family)
        verify(String(loader.source).endsWith("/resources/fonts/" + data.file), loader.source)
    }

    function test_family_tokens_name_the_bundled_faces() {
        compare(Theme.fontFamily, "Ubuntu Sans")
        compare(Theme.monoFontFamily, "Ubuntu Sans Mono")
    }

    // Contrast (docs/DESIGN.md §2.2) is checked by `theme_contrast` in app/tests/qml.rs, which
    // reads the pairs and their ratios from DESIGN.md itself and measures them on this Theme.
}
