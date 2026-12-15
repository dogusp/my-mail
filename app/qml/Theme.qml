pragma Singleton

import QtQuick
import MyMail

// The design tokens of my-mail, exactly as docs/DESIGN.md §2 defines them: colours for light and
// dark, type, spacing, radii, sizes, density, text size and motion. Views and controls take every
// value from here; none is written inline anywhere else. A test (app/tests/qml.rs,
// `theme_matches_design`) compares every token with DESIGN.md's tables: change both together.
//
// The modes (dark, higher contrast, reduced motion, density, text size) are decided in Rust and
// read from Session. Tests change them through the stand-in Session (qml/tests/mock), never here.
QtObject {
    id: theme

    // --- Modes (§2.10), from the core --------------------------------------------------------

    readonly property bool dark: Session.dark
    readonly property bool highContrast: Session.highContrast
    readonly property bool reduceMotion: Session.reduceMotion
    readonly property bool compact: Session.compactDensity

    // --- Colours by role (§2.1), the default (blue) accent -------------------------------------

    // Surfaces. A raised surface is never darker than what is under it.
    readonly property color window: dark ? "#14171c" : "#e1e4ea"
    readonly property color pane: dark ? "#1a1e24" : "#e9ecf0"
    readonly property color raised: dark ? "#232830" : "#e9ecf0"

    // Lines. Higher contrast draws every border strong.
    readonly property color borderStrong: dark ? "#4a5361" : "#a3adba"
    readonly property color border: highContrast ? borderStrong : (dark ? "#2c323b" : "#c5ccd6")

    // Text. `faint` is for disabled text and icons only: it never carries information.
    readonly property color text: dark ? "#e6e9ef" : "#232831"
    readonly property color textSoft: dark ? "#c9cfd8" : "#3a414c"
    readonly property color muted: highContrast ? textSoft : (dark ? "#9aa3b2" : "#565d6a")
    readonly property color faint: dark ? "#6b7381" : "#7d8592"

    // The accent and what is drawn on it.
    readonly property color accent: dark ? "#62a9ef" : "#005db9"
    readonly property color accentOn: dark ? "#0d0f12" : "#ffffff"
    readonly property color accentHover: dark ? "#89bef3" : "#004990"
    readonly property color link: accent

    // Selection, and the neutral fills that sit at the same level. A disabled primary button is
    // filled with `selectionInactive` (§2.1, disabled controls).
    readonly property color selection: dark ? "#203f5f" : "#bfd2e6"
    readonly property color selectionInactive: dark ? "#262e3a" : "#d6dce4"
    readonly property color avatar: dark ? "#262e3a" : "#d9dfe7"

    // State overlays, drawn over whatever is underneath (§2.12 opacities). On an accent fill the
    // overlay is `accentOn` at the same opacity.
    readonly property real hoverOpacity: dark ? 0.07 : 0.06
    readonly property real pressOpacity: dark ? 0.11 : 0.10
    readonly property color hover: Qt.rgba(text.r, text.g, text.b, hoverOpacity)
    readonly property color press: Qt.rgba(text.r, text.g, text.b, pressOpacity)
    readonly property color accentHoverOverlay: Qt.rgba(accentOn.r, accentOn.g, accentOn.b, hoverOpacity)
    readonly property color accentPressOverlay: Qt.rgba(accentOn.r, accentOn.g, accentOn.b, pressOpacity)

    readonly property color focusRing: accent

    // No fill at all: the only way to write "transparent".
    readonly property color none: "transparent"

    // States. `warning` is for icons and shapes only.
    readonly property color positive: dark ? "#36c888" : "#146c43"
    readonly property color warning: dark ? "#feca6e" : "#8f5c0c"
    readonly property color negative: dark ? "#f15e5f" : "#a11620"

    // Behind the rare modal dialog.
    readonly property color scrim: dark ? Qt.rgba(0, 0, 0, 0.40) : Qt.rgba(35 / 255, 40 / 255, 49 / 255, 0.20)

    // --- Text size (§2.7) ----------------------------------------------------------------------

    // Multiplies type sizes, line heights, control heights and row heights, rounded to whole
    // pixels. Spacing, radii, borders and icons stay as they are.
    readonly property real textScale: Session.textScale
    readonly property real textScaleMin: 0.9
    readonly property real textScaleMax: 1.5
    readonly property real textScaleStep: 0.1

    function scaled(px: real): int {
        return Math.round(px * textScale)
    }

    // --- Type (§2.4) ---------------------------------------------------------------------------

    // The bundled faces (app/resources/fonts), loaded from the application's resources, never
    // from the system.
    readonly property FontLoader sansFont: FontLoader {
        source: "../resources/fonts/UbuntuSans-Variable.ttf"
    }
    readonly property FontLoader sansItalicFont: FontLoader {
        source: "../resources/fonts/UbuntuSans-Italic-Variable.ttf"
    }
    readonly property FontLoader monoFont: FontLoader {
        source: "../resources/fonts/UbuntuSansMono-Variable.ttf"
    }
    readonly property FontLoader monoItalicFont: FontLoader {
        source: "../resources/fonts/UbuntuSansMono-Italic-Variable.ttf"
    }

    readonly property string fontFamily: sansFont.name
    readonly property string monoFontFamily: monoFont.name

    // Pixel sizes and their fixed line heights.
    readonly property int textXs: scaled(11)
    readonly property int textXsLine: scaled(14)
    readonly property int textSm: scaled(12)
    readonly property int textSmLine: scaled(16)
    readonly property int textMd: scaled(13)
    readonly property int textMdLine: scaled(18)
    readonly property int textBase: scaled(14)
    readonly property int textBaseLine: scaled(20)
    readonly property int textLg: scaled(15)
    readonly property int textLgLine: scaled(24)
    readonly property int textXl: scaled(18)
    readonly property int textXlLine: scaled(24)
    readonly property int title: scaled(20)
    readonly property int titleLine: scaled(26)
    readonly property int titleLg: scaled(22)
    readonly property int titleLgLine: scaled(28)
    readonly property int display: scaled(26)
    readonly property int displayLine: scaled(32)
    readonly property int mono: scaled(13)
    readonly property int monoLine: scaled(18)

    readonly property int weightRegular: Font.Normal      // 400
    readonly property int weightMedium: Font.Medium       // 500
    readonly property int weightSemiBold: Font.DemiBold   // 600

    // --- Spacing (§2.5) ------------------------------------------------------------------------

    readonly property int space2: 2
    readonly property int space4: 4
    readonly property int space6: 6
    readonly property int space8: 8
    readonly property int space10: 10
    readonly property int space12: 12
    readonly property int space14: 14
    readonly property int space16: 16
    readonly property int space18: 18
    readonly property int space20: 20
    readonly property int space24: 24
    readonly property int space28: 28
    readonly property int space32: 32
    readonly property int space40: 40
    readonly property int space48: 48

    // --- Radii (§2.6) --------------------------------------------------------------------------

    readonly property int radiusSmall: 4
    readonly property int radiusControl: 6
    readonly property int radiusCard: 8
    readonly property int radiusLarge: 12
    readonly property int radiusPill: 13
    readonly property int radiusBadge: 8
    readonly property int radiusRemove: 10
    readonly property int radiusProgress: 2
    readonly property int radiusTile: 14

    // --- Sizes (§2.7) --------------------------------------------------------------------------

    readonly property int controlXs: scaled(20)
    readonly property int controlSm: scaled(26)
    readonly property int controlMd: scaled(30)
    readonly property int control: scaled(32)
    readonly property int controlLg: scaled(36)
    readonly property int controlXl: scaled(44)
    readonly property int headerHeight: 44
    readonly property int toolbarHeight: 48
    readonly property int actionBarHeight: 52
    readonly property int statusBarHeight: 28

    readonly property int iconSm: 12
    readonly property int icon: 16
    readonly property int iconLg: 18
    readonly property int avatarSm: 32
    readonly property int avatarLg: 38
    readonly property int unreadDot: 7
    readonly property int statusDot: 6
    readonly property int rowLineGap: 1
    readonly property int focusRingWidth: 2
    readonly property int selectionBar: 3

    // Not in DESIGN's tables but in its words: borders are 1 px, and the focus ring is drawn
    // 1 px outside the control.
    readonly property int borderWidth: 1
    readonly property int focusRingOffset: 1

    // Panes and windows.
    readonly property int folderPaneWidth: 240
    readonly property int folderPaneMin: 200
    readonly property int folderPaneMax: 360
    readonly property int listPaneWidth: 384
    readonly property int listPaneMin: 320
    readonly property int listPaneMax: 560
    readonly property int readingPaneMin: 420
    readonly property int folderPaneAutoHide: 1044
    readonly property int windowWidth: 1280
    readonly property int windowHeight: 800
    readonly property int windowMinWidth: 800
    readonly property int windowMinHeight: 560
    readonly property int composeWidth: 1000
    readonly property int composeHeight: 760
    readonly property int composeMinWidth: 640
    readonly property int composeMinHeight: 480
    readonly property int splitterLine: 1
    readonly property int splitterZone: 6
    // Client-side decorations (§3.1): the resize band inside the frame, and the diagonal zone
    // along each edge from every corner.
    readonly property int resizeBand: 6
    readonly property int resizeCorner: 16

    // Density: comfortable (default) or compact.
    readonly property int messageRowHeight: scaled(compact ? 50 : 78)
    readonly property int messageRowPadding: compact ? 6 : 10
    readonly property int messageRowLines: compact ? 2 : 3
    readonly property int messageRowAvatar: compact ? 0 : avatarSm
    readonly property int unreadDotColumn: compact ? 12 : 0
    readonly property int folderRowHeight: scaled(compact ? 26 : 30)
    readonly property int groupHeaderHeight: scaled(compact ? 24 : 28)

    // --- Other fixed values (§2.12) ------------------------------------------------------------

    readonly property int headerTitleWidth: 190
    readonly property int searchWidth: 460
    readonly property int searchMinWidth: 240
    readonly property int windowButtonsZone: 236
    readonly property int paletteWidth: 560
    readonly property int paletteTop: 72
    readonly property int paletteRows: 8
    readonly property int paletteRowHeight: scaled(36)
    readonly property int toastHeight: 44
    readonly property int toastMinWidth: 320
    readonly property int toastMaxWidth: 560
    readonly property int toastBottom: 12
    readonly property int attachmentCardWidth: 280
    readonly property int composeAttachmentMinWidth: 240
    readonly property int composeAttachmentMaxWidth: 300
    readonly property int dateTileWidth: 46
    readonly property int appMarkSize: 56
    readonly property int signInCardWidth: 540
    readonly property int bodyMaxWidth: 600
    readonly property int toolbarLabelsMinWidth: 560
    readonly property int quoteBarWidth: 2
    readonly property int progressHeight: 3

    // Times, in milliseconds.
    readonly property int tooltipDelay: 600
    readonly property int toastDuration: 6000
    readonly property int sentToastDuration: 3000
    readonly property int copiedFeedback: 2000
    readonly property int searchDebounce: 150
    readonly property int bodyPlaceholderDelay: 300
    readonly property int draftSaveDelay: 2000
    readonly property int undoSendDelay: 10000

    readonly property int undoDepth: 20
    readonly property real bodyZoomMin: 0.5
    readonly property real bodyZoomMax: 2.0

    // --- Motion (§2.8) -------------------------------------------------------------------------

    readonly property int durationFast: 100
    readonly property int durationNormal: 150
    readonly property int durationSlow: 200
    readonly property int easeIn: Easing.OutCubic
    readonly property int easeOut: Easing.InCubic

    // With reduced motion every movement and size change is instant and fades stay at
    // durationFast. Use these for animations, the plain durations only for colour changes.
    readonly property int fadeNormal: reduceMotion ? durationFast : durationNormal
    readonly property int moveNormal: reduceMotion ? 0 : durationNormal
    readonly property int moveSlow: reduceMotion ? 0 : durationSlow
}
