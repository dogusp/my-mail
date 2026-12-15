import QtQuick
import QtTest
import MyMail

TestCase {
    id: testCase

    name: "Theme"

    readonly property var colourTokens: [
        "window", "pane", "raised", "border", "borderStrong", "text", "textSoft", "muted",
        "faint", "accent", "accentOn", "accentHover", "link", "selection", "selectionInactive",
        "avatar", "hover", "press", "accentHoverOverlay", "accentPressOverlay", "focusRing",
        "positive", "warning", "negative", "scrim"
    ]

    // docs/DESIGN.md §2.1, as hex (#aarrggbb for the overlays).
    readonly property var darkPalette: ({
        window: "#14171c", pane: "#1a1e24", raised: "#232830", border: "#2c323b",
        borderStrong: "#4a5361", text: "#e6e9ef", textSoft: "#c9cfd8", muted: "#9aa3b2",
        faint: "#6b7381", accent: "#62a9ef", accentOn: "#0d0f12", accentHover: "#89bef3",
        link: "#62a9ef", selection: "#203f5f", selectionInactive: "#262e3a", avatar: "#262e3a",
        focusRing: "#62a9ef", positive: "#36c888", warning: "#feca6e", negative: "#f15e5f"
    })
    readonly property var lightPalette: ({
        window: "#e1e4ea", pane: "#e9ecf0", raised: "#e9ecf0", border: "#c5ccd6",
        borderStrong: "#a3adba", text: "#232831", textSoft: "#3a414c", muted: "#565d6a",
        faint: "#7d8592", accent: "#005db9", accentOn: "#ffffff", accentHover: "#004990",
        link: "#005db9", selection: "#bfd2e6", selectionInactive: "#d6dce4", avatar: "#d9dfe7",
        focusRing: "#005db9", positive: "#146c43", warning: "#8f5c0c", negative: "#a11620"
    })

    readonly property var numberTokens: ({
        textXs: 11, textXsLine: 14, textSm: 12, textSmLine: 16, textMd: 13, textMdLine: 18,
        textBase: 14, textBaseLine: 20, textLg: 15, textLgLine: 24, textXl: 18, textXlLine: 24,
        title: 20, titleLine: 26, titleLg: 22, titleLgLine: 28, display: 26, displayLine: 32,
        mono: 13, monoLine: 18,
        weightRegular: 400, weightMedium: 500, weightSemiBold: 600,
        space2: 2, space4: 4, space6: 6, space8: 8, space10: 10, space12: 12, space14: 14,
        space16: 16, space18: 18, space20: 20, space24: 24, space28: 28, space32: 32,
        space40: 40, space48: 48,
        radiusSmall: 4, radiusControl: 6, radiusCard: 8, radiusLarge: 12, radiusTile: 14,
        controlXs: 20, controlSm: 26, controlMd: 30, control: 32, controlLg: 36, controlXl: 44,
        headerHeight: 44, toolbarHeight: 48, actionBarHeight: 52, statusBarHeight: 28,
        iconSm: 12, icon: 16, iconLg: 18, avatarSm: 32, avatarLg: 38, unreadDot: 7,
        statusDot: 6, rowLineGap: 1, selectionBar: 3, appMarkSize: 56,
        radiusPill: 13, radiusBadge: 8, radiusRemove: 10, radiusProgress: 2,
        borderWidth: 1, focusRingWidth: 2, focusRingOffset: 1, resizeBand: 6, resizeCorner: 16,
        windowWidth: 1280, windowHeight: 800, windowMinWidth: 800, windowMinHeight: 560,
        durationFast: 100, durationNormal: 150, durationSlow: 200, tooltipDelay: 600
    })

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

    function test_palettes_match_the_design_data() {
        return [
            { tag: "dark", theme: "dark", palette: darkPalette },
            { tag: "light", theme: "light", palette: lightPalette }
        ]
    }

    function test_palettes_match_the_design(data) {
        Session.dark = data.theme === "dark"
        for (const token in data.palette)
            verify(Qt.colorEqual(Theme[token], data.palette[token]),
                   token + " is " + Theme[token] + ", DESIGN.md says " + data.palette[token])
    }

    function test_overlays_are_text_and_accent_on_at_the_designed_opacity_data() {
        return [
            { tag: "dark", theme: "dark", hover: 0.07, press: 0.11, scrim: Qt.rgba(0, 0, 0, 0.40) },
            { tag: "light", theme: "light", hover: 0.06, press: 0.10,
              scrim: Qt.rgba(35 / 255, 40 / 255, 49 / 255, 0.20) }
        ]
    }

    function test_overlays_are_text_and_accent_on_at_the_designed_opacity(data) {
        Session.dark = data.theme === "dark"
        const text = Theme.text
        const on = Theme.accentOn
        verify(Qt.colorEqual(Theme.hover, Qt.rgba(text.r, text.g, text.b, data.hover)))
        verify(Qt.colorEqual(Theme.press, Qt.rgba(text.r, text.g, text.b, data.press)))
        verify(Qt.colorEqual(Theme.accentHoverOverlay, Qt.rgba(on.r, on.g, on.b, data.hover)))
        verify(Qt.colorEqual(Theme.accentPressOverlay, Qt.rgba(on.r, on.g, on.b, data.press)))
        verify(Qt.colorEqual(Theme.scrim, data.scrim))
    }

    function test_number_tokens_match_the_design() {
        for (const token in numberTokens)
            compare(Theme[token], numberTokens[token], token)
    }

    function test_easing_tokens() {
        compare(Theme.easeIn, Easing.OutCubic)
        compare(Theme.easeOut, Easing.InCubic)
    }

    function test_light_and_dark_differ_in_every_surface_and_text_colour() {
        for (const token of ["window", "pane", "raised", "border", "text", "muted", "accent",
                             "accentOn", "selection", "positive", "negative"]) {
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
        compare(Theme.unreadDotColumn, 0)
        compare(Theme.folderRowHeight, 30)
        compare(Theme.groupHeaderHeight, 28)
        Session.compactDensity = true
        verify(Theme.compact)
        compare(Theme.messageRowHeight, 50)
        compare(Theme.messageRowPadding, 6)
        compare(Theme.messageRowLines, 2)
        compare(Theme.messageRowAvatar, 0)
        compare(Theme.unreadDotColumn, 12)
        compare(Theme.folderRowHeight, 26)
        compare(Theme.groupHeaderHeight, 24)
    }

    // Text size scales type, lines, controls and rows, rounded to whole pixels; spacing, radii,
    // borders and icons stay.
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
        compare(Theme.space12, 12)
        compare(Theme.radiusControl, 6)
        compare(Theme.borderWidth, 1)
        compare(Theme.icon, 16)
        compare(Theme.headerHeight, 44)
        Session.textScale = 0.9
        compare(Theme.textMd, 12)        // 11.7
        compare(Theme.textXs, 10)        // 9.9
        compare(Theme.control, 29)       // 28.8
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
