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
    // A contrast theme of Windows (§3.45): its colours take the place of all of ours, each on the one it belongs to. What is
    // written on a message of its own colours stays as it was sent.
    readonly property bool contrast: Session.contrastTheme

    // --- Colours by role (§2.1) ----------------------------------------------------------------

    // Surfaces: what is read stands on `pane`, what surrounds it on `window`. A card or field is
    // filled with the other of the two, so it always differs from what is round it.
    readonly property color window: contrast ? Session.contrastWindow : (dark ? "#323232" : "#ececec")
    readonly property color pane: contrast ? Session.contrastWindow : (dark ? "#1e1e1e" : "#ffffff")
    readonly property color raised: contrast ? Session.contrastWindow : (dark ? "#383838" : "#fafafa")

    // Lines. Higher contrast draws every border strong, and that one at 3:1 on whatever it stands on (§2.2).
    readonly property color borderStrong: contrast ? Session.contrastWindowText
                                        : highContrast ? (dark ? "#969696" : "#767676") : (dark ? "#656565" : "#b2b2b2")
    readonly property color border: highContrast || contrast ? borderStrong : (dark ? "#464646" : "#d5d5d5")

    // Text. `faint` is for disabled text and icons only: it never carries information.
    readonly property color text: contrast ? Session.contrastWindowText : (dark ? "#e0e0e0" : "#242424")
    readonly property color textSoft: contrast ? Session.contrastWindowText : (dark ? "#d0d0d0" : "#3b3b3b")
    readonly property color muted: highContrast || contrast ? textSoft : (dark ? "#b4b4b4" : "#636363")
    readonly property color faint: contrast ? Session.contrastGrayText : (dark ? "#8a8a8a" : "#8a8a8a")

    // The accent, worked out by the core from the one chosen (§2.3). `accent` is for text, lines and
    // marks; words on a fill stand on `accentFill`, and only marks stand on `controlOn`.
    readonly property color accent: contrast ? Session.contrastWindowText : Session.accent
    readonly property color accentHover: contrast ? Session.contrastWindowText : Session.accentHover
    readonly property color accentFill: contrast ? Session.contrastHighlight : Session.accentFill
    readonly property color accentFillHover: contrast ? Session.contrastHighlight : Session.accentFillHover
    readonly property color accentFillPress: contrast ? Session.contrastHighlight : Session.accentFillPress
    readonly property color accentOn: contrast ? Session.contrastHighlightText : Session.accentOn
    readonly property color controlOn: contrast ? Session.contrastHighlight : Session.controlOn
    // The envelope of the app mark: halfway between its tile and its letter, whatever the accent (§2.11).
    readonly property color appMarkEnvelope: Qt.rgba((accentFill.r + accentOn.r) / 2,
                                                     (accentFill.g + accentOn.g) / 2,
                                                     (accentFill.b + accentOn.b) / 2, 1)
    readonly property color link: contrast ? Session.contrastHotlight : accent

    // The quiet selection (what is chosen in a list of content is `accentFill`), and the neutral fills that sit at the same level. A disabled primary button is
    // filled with `selectionInactive` (§2.1, disabled controls).
    readonly property color selection: contrast ? Session.contrastWindow : Session.selection
    readonly property color selectionInactive: contrast ? Session.contrastWindow : (dark ? "#464646" : "#dcdcdc")
    readonly property color avatar: contrast ? Session.contrastWindow : (dark ? "#3c3c3c" : "#e0e0e0")
    // What a message with colours of its own is shown on, in both themes.
    readonly property color paper: "#ffffff"
    readonly property color paperText: "#232831"
    readonly property color paperLink: "#005db9"
    // The words that were searched for, on it.
    readonly property color paperSelection: Session.paperSelection
    // The same sheet with the message darkened, in the dark theme: what the engine makes of white. It lightens a dark band, so that is
    // the accent, thin enough for `textSoft` on it.
    readonly property color paperDark: "#121212"
    readonly property color paperDarkSelection: Qt.rgba(accent.r, accent.g, accent.b, 0.35)

    // State overlays, drawn over whatever is underneath (§2.12 opacities). A primary button has
    // fills of its own instead (§2.1).
    readonly property real hoverOpacity: contrast ? 0 : dark ? 0.07 : 0.06
    readonly property real pressOpacity: contrast ? 0 : dark ? 0.11 : 0.10
    readonly property color hover: Qt.rgba(text.r, text.g, text.b, hoverOpacity)
    readonly property color press: Qt.rgba(text.r, text.g, text.b, pressOpacity)
    // The circle of a window button, and the one round a chip's ×.
    readonly property color titleButton: contrast ? Session.contrastWindow : Qt.rgba(text.r, text.g, text.b, 0.09)
    readonly property color titleButtonHover: contrast ? Session.contrastWindow : Qt.rgba(text.r, text.g, text.b, 0.16)
    readonly property color titleButtonPress: contrast ? Session.contrastWindow : Qt.rgba(text.r, text.g, text.b, 0.20)

    readonly property color focusRing: accent
    // Words that are marked in a field or a text.
    readonly property color textMarked: contrast ? Session.contrastHighlight : selection
    readonly property color textMarkedOn: contrast ? Session.contrastHighlightText : text

    // No fill at all: the only way to write "transparent".
    readonly property color none: "transparent"

    // States. `warning` is text only in the account warning line (§2.1).
    readonly property color positive: contrast ? Session.contrastWindowText : (dark ? "#55d976" : "#207a37")
    readonly property color warning: contrast ? Session.contrastWindowText : (dark ? "#ffde33" : "#685200")
    readonly property color negative: contrast ? Session.contrastWindowText : (dark ? "#ff7577" : "#7d1b1e")
    // A destructive menu item under the pointer.
    readonly property color negativeHover: contrast ? Session.contrastWindowText : (dark ? "#ff9ea0" : "#7d1b1e")

    // Behind a modal dialog, in two layers: the window's own ground first, then `scrim`.
    readonly property real scrimTintOpacity: 0.45
    readonly property color scrimTint: Qt.rgba(window.r, window.g, window.b, scrimTintOpacity)
    readonly property color scrim: contrast ? none : dark ? Qt.rgba(0, 0, 0, 0.40) : Qt.rgba(36 / 255, 36 / 255, 36 / 255, 0.20)

    // --- Elevation (§2.9) ----------------------------------------------------------------------

    // Only what floats casts a shadow. Qt Quick's MultiEffect takes the blur as blur / 64.
    readonly property int shadowPopupOffsetX: 0
    readonly property int shadowPopupOffsetY: 8
    readonly property int shadowPopupBlur: 24
    readonly property color shadowPopupColor: contrast ? none : dark ? Qt.rgba(0, 0, 0, 0.40) : Qt.rgba(0, 0, 0, 0.15)
    readonly property int shadowDialogOffsetX: 0
    readonly property int shadowDialogOffsetY: 16
    readonly property int shadowDialogBlur: 48
    readonly property color shadowDialogColor: contrast ? none : dark ? Qt.rgba(0, 0, 0, 0.45) : Qt.rgba(0, 0, 0, 0.17)
    readonly property int shadowBlurMax: 64

    // --- Text size (§2.7) ----------------------------------------------------------------------

    // Multiplies type sizes, line heights, control heights and row heights. Sizes and heights
    // are rounded to whole pixels; line heights to half pixels, so that `note`'s designed 19.5
    // holds at 100 %. Spacing, radii, borders and icons stay as they are.
    readonly property real textScale: Session.textScale
    readonly property real textScaleMin: 0.9
    readonly property real textScaleMax: 1.5
    readonly property real textScaleStep: 0.1

    function scaled(px: real): int {
        return Math.round(px * textScale)
    }

    // The height of something that is pressed: small text never makes it lower than a pointer needs (§5).
    function scaledTarget(px: real): int {
        return Math.max(24, scaled(px))
    }

    function scaledLine(px: real): real {
        return Math.round(px * textScale * 2) / 2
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
    readonly property real textXsLine: scaledLine(14)
    readonly property int textSm: scaled(12)
    readonly property real textSmLine: scaledLine(16)
    readonly property int textMd: scaled(13)
    readonly property real textMdLine: scaledLine(18)
    readonly property int textBase: scaled(14)
    readonly property real textBaseLine: scaledLine(20)
    readonly property int paragraph: scaled(14)
    readonly property real paragraphLine: scaledLine(21)
    readonly property int note: scaled(13)
    readonly property real noteLine: scaledLine(19.5)
    readonly property int textHeading: scaled(16)
    readonly property real textHeadingLine: scaledLine(20)
    readonly property int textLg: scaled(15)
    readonly property real textLgLine: scaledLine(24)
    readonly property int textXl: scaled(18)
    readonly property real textXlLine: scaledLine(24)
    readonly property int title: scaled(20)
    readonly property real titleLine: scaledLine(26)
    readonly property int titleLg: scaled(22)
    readonly property real titleLgLine: scaledLine(28)
    readonly property int display: scaled(26)
    readonly property real displayLine: scaledLine(32)
    readonly property int mono: scaled(13)
    readonly property real monoLine: scaledLine(18)
    // Wrapped technical lines (the sign-in Details box, §3.3): mono 13 at line height 1.5.
    readonly property real monoWrapLine: scaledLine(19.5)
    // The groups of a key, read to each other on the telephone.
    readonly property int keyGroups: scaled(17)
    readonly property real keyGroupsLine: scaledLine(26)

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
    readonly property int space22: 22
    readonly property int space24: 24
    readonly property int space28: 28
    readonly property int space32: 32
    readonly property int space36: 36
    readonly property int space40: 40
    readonly property int space48: 48

    // --- Radii (§2.6) --------------------------------------------------------------------------

    readonly property int radiusSmall: 4
    readonly property int radiusControl: 6
    readonly property int radiusCard: 8
    readonly property int radiusFloating: 10
    readonly property int radiusLarge: 12
    readonly property int radiusPill: 13
    readonly property int radiusBadge: 8
    readonly property int radiusRemove: 8
    readonly property int radiusProgress: 2
    readonly property int radiusTile: 14

    // --- Sizes (§2.7) --------------------------------------------------------------------------

    readonly property int controlXs: scaled(16)
    readonly property int controlSm: scaledTarget(26)
    readonly property int controlMd: scaled(30)
    readonly property int control: scaled(32)
    readonly property int controlLg: scaled(36)
    readonly property int controlXl: scaled(44)
    readonly property int headerHeight: 44
    // The title area of a window, which Windows has a little higher (§3.45).
    readonly property int headerHeightWindows: 48
    readonly property int titleArea: Session.system === "windows" ? headerHeightWindows : headerHeight
    readonly property int toolbarHeight: 48
    readonly property int actionBarHeight: 52
    readonly property int statusBarHeight: 28

    readonly property int iconSm: 12
    readonly property int icon: 16
    readonly property int iconLg: 18
    readonly property int iconInline: 13
    readonly property int iconBack: 14
    readonly property int iconDismiss: 10
    readonly property int avatarSm: 32
    readonly property int avatarMd: 36
    readonly property int avatarLg: 38
    // The icons inside a message row, the search field and the bars, and an empty list's picture.
    readonly property int iconRow: 14
    readonly property int iconEmpty: 32
    // The sender in an open card of a conversation, in the reading pane (M3).
    readonly property int avatarCard: 28

    // Buttons. Compact (inside a copy box) and small (in an account row) are 13/500.
    readonly property int buttonCompactHeight: scaled(30)
    readonly property int buttonCompactPadding: 12
    readonly property int buttonCompactFont: scaled(13)
    readonly property int buttonCompactWeight: Font.Medium
    readonly property int buttonSmallHeight: scaled(32)
    readonly property int buttonSmallPadding: 12
    readonly property int buttonSmallFont: scaled(13)
    readonly property int buttonSmallWeight: Font.Medium
    readonly property int textButtonPadding: 8
    readonly property int buttonPadding: 16
    readonly property int tabHeight: scaled(30)
    readonly property int tabUnderline: 2
    // The buttons over several selected messages (M4), and how wide they run before they wrap.
    readonly property int selectionActionHeight: scaled(40)
    readonly property int selectionActionsWidth: 420
    readonly property int controlToastClose: scaled(28)

    readonly property int spinnerSize: 16
    readonly property int spinnerStroke: 2
    readonly property int gripWidth: 12
    readonly property int gripHeight: 16

    // Cards, dialogs and menus.
    readonly property int signInCardWidth: 540
    readonly property int signInCardMinHeight: 480
    // A kind of account on the first card, the circle of a numbered step, and "Why isn't it one click?".
    readonly property int kindHeight: scaled(48)
    readonly property int stepMark: scaled(22)
    readonly property int whyWidth: 326
    readonly property int settingsWidth: 880
    readonly property int settingsHeight: 600
    readonly property int dialogMargin: 24
    readonly property int dialogMarginNarrow: 12
    readonly property int dialogHeaderHeight: 52
    readonly property int settingsNavWidth: 200
    readonly property int menuWidth: 230
    readonly property int menuPadding: 6
    readonly property int menuRowHeight: scaled(32)
    readonly property int menuSeparatorMargin: 4
    // Menu rows are 1 px apart (§3.10).
    readonly property int menuGap: 1

    readonly property int unreadDot: 7
    readonly property int statusDot: 6
    readonly property int rowLineGap: 1
    readonly property int focusRingWidth: 2

    // Not in DESIGN's tables but in its words: borders are 1 px, and the focus ring is drawn
    // 1 px outside the control.
    readonly property int borderWidth: 1
    readonly property int focusRingOffset: contrast ? contrastFocusGap : 1
    // What floats has no shadow in a contrast theme, but a stronger frame (§3.45).
    readonly property int contrastFrame: 2
    readonly property int contrastFocusGap: 2
    readonly property int floatingFrame: contrast ? contrastFrame : borderWidth

    // Panes and windows.
    readonly property int folderPaneWidth: 240
    readonly property int folderPaneMin: 200
    readonly property int folderPaneMax: 360
    readonly property int listPaneWidth: 384
    readonly property int listPaneMin: 320
    readonly property int listPaneMax: 560
    readonly property int readingPaneMin: 420
    readonly property int folderPaneAutoHide: 1044
    // Narrower than this a window shows one pane at a time (§3.44).
    readonly property int onePaneBelow: 740
    readonly property int searchWidthNarrow: 300
    readonly property int windowWidth: 1280
    readonly property int windowHeight: 800
    readonly property int windowMinWidth: 500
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

    readonly property int splitterStep: 10
    readonly property int scrollBarWidth: 10
    readonly property int scrollBarHandle: 6
    readonly property int scrollBarMinHandle: 32

    // The folder tree: a folder's name, or its chevron when it has subfolders, and how much
    // further in each level sits.
    readonly property int folderIndent: 32
    readonly property int folderChevronIndent: 16
    readonly property int folderIndentStep: 12
    readonly property int accountGap: 8

    // Static placeholders while something loads: bar heights, and widths as parts of the space.
    readonly property int placeholderRowHeight: scaled(67)
    readonly property int placeholderBar: 10
    readonly property int placeholderBarSmall: 9
    readonly property int placeholderBarBody: 12
    readonly property real placeholderSender: 0.55
    readonly property real placeholderSubject: 0.80
    readonly property real placeholderPreview: 0.68
    readonly property real placeholderFolderFirst: 0.52
    readonly property real placeholderFolderSecond: 0.40
    readonly property real placeholderFolderThird: 0.60
    readonly property real placeholderBodyFirst: 0.92
    readonly property real placeholderBodySecond: 0.85
    readonly property real placeholderBodyThird: 0.88
    readonly property real placeholderBodyFourth: 0.60
    readonly property int emptyStateLift: 60

    // Density: comfortable (default) or compact.
    readonly property int messageRowHeight: scaled(compact ? 50 : 78)
    readonly property int messageRowPadding: compact ? 6 : 10
    readonly property int messageRowLines: compact ? 2 : 3
    readonly property int messageRowAvatar: compact ? 0 : avatarSm
    // A row without its preview: a message inside an expanded conversation (it has no subject
    // line), and every comfortable row while previews are off.
    readonly property int messageRowShortHeight: scaled(compact ? 50 : 59)
    readonly property int folderRowHeight: scaledTarget(compact ? 26 : 30)
    readonly property int groupHeaderHeight: scaled(28)
    // Every date section but the first starts this much lower.
    readonly property int groupHeaderGap: 4

    // --- Other fixed values (§2.12) ------------------------------------------------------------

    readonly property int headerTitleWidth: 190
    readonly property int searchWidth: 460
    readonly property int searchMinWidth: 240
    readonly property int windowButtonsZone: 236
    // The round window buttons, and the main menu beside them (§2.16).
    readonly property int titleCircle: 24
    readonly property int titleCircleGap: 3
    readonly property int titleCircleInset: 10
    // Windows' three (§3.45), to the corner.
    readonly property int captionButtonWidth: 46
    readonly property int captionButtonHeight: 47
    readonly property color captionClose: "#c42b1c"
    readonly property color captionCloseOn: "#ffffff"
    // From the left edge to the Mac's own three, when the system hasn't said yet where they end (§3.46).
    readonly property int macButtonsInset: 16
    readonly property int macButtonsWidth: 52
    readonly property int headerButtonsGap: 10
    readonly property int mainMenuWidth: 276
    readonly property int paletteWidth: 560
    readonly property int paletteTop: 72
    readonly property int paletteRows: 8
    readonly property int paletteRowHeight: scaled(36)
    readonly property int toastMinWidth: 320
    readonly property int toastMaxWidth: 720
    readonly property int toastBottom: 24
    readonly property int toastPaddingTop: 10
    readonly property int toastPaddingRight: 10
    readonly property int toastPaddingBottom: 10
    readonly property int toastPaddingLeft: 16
    readonly property int toastGap: 16
    readonly property int attachmentCardWidth: 280
    readonly property int composeAttachmentMinWidth: 240
    readonly property int composeAttachmentMaxWidth: 300
    readonly property int dateTileWidth: 46
    readonly property int appMarkSize: 56
    readonly property int bodyMaxWidth: 600
    readonly property int toolbarLabelsMinWidth: 560
    readonly property int quoteBarWidth: 2
    readonly property int progressHeight: 3
    readonly property int bodyNoticeWidth: 480
    readonly property int detailsLabelWidth: 44

    // Insets: top, right, bottom, left.
    readonly property int copyBoxPaddingTop: 10
    readonly property int copyBoxPaddingRight: 10
    readonly property int copyBoxPaddingBottom: 10
    readonly property int copyBoxPaddingLeft: 14
    // A copy-style box that holds an account or the consent message (§2.12, §3.3): 12 14.
    readonly property int roomyBoxPaddingVertical: 12
    readonly property int roomyBoxPaddingHorizontal: 14
    readonly property int accountRowPaddingTop: 12
    readonly property int accountRowPaddingRight: 10
    readonly property int accountRowPaddingBottom: 12
    readonly property int accountRowPaddingLeft: 8
    readonly property int settingsContentPaddingTop: 22
    readonly property int settingsContentPaddingRight: 28
    readonly property int settingsContentPaddingBottom: 22
    readonly property int settingsContentPaddingLeft: 28
    readonly property int dialogHeaderPaddingTop: 0
    readonly property int dialogHeaderPaddingRight: 10
    readonly property int dialogHeaderPaddingBottom: 0
    readonly property int dialogHeaderPaddingLeft: 20
    readonly property int paperPaddingTop: 20
    readonly property int paperPaddingRight: 24
    readonly property int paperPaddingBottom: 20
    readonly property int paperPaddingLeft: 24
    // `kbd` hints: 11/500 `muted`, 1 px `border`, radius 4, padding 1 5 (as drawn in §3.10).
    readonly property int kbdPaddingVertical: 1
    readonly property int kbdPaddingHorizontal: 5

    // Writing (M5): the bars, fields and panels of a mail being written.
    readonly property int composeLabelWidth: 64
    readonly property int composeLabelInline: 24
    readonly property int composeLabelsMinWidth: 656
    readonly property int composeRecipientLines: 3
    readonly property int composeInputMin: 80
    readonly property int composeQuoteIndent: 16
    readonly property int composeSignatureGap: 18
    readonly property int suggestionsWidth: 380
    readonly property int accountMenuWidth: 330
    readonly property int linkPanelWidth: 360
    readonly property int toolbarSeparator: 18
    readonly property int formatSwatchWidth: 14
    readonly property int formatSwatchHeight: 3
    readonly property int formatSwatchRadius: 1
    readonly property int colourDot: 18
    readonly property int pictureHandle: 9
    readonly property int pictureOutline: 2
    readonly property int dropOutline: 2
    readonly property int dropDash: 6
    readonly property int titleButtonsZone: 100
    readonly property int confirmWidth: 440
    // The steps in which mail from files is brought in (§3.43).
    readonly property int keyDialogWidth: 404
    readonly property int importDialogHeight: 500
    readonly property int importDialogMost: 570
    // From this width on, times the text size, a label's meaning stands beside it.
    readonly property int labelBesideLeast: 280
    readonly property int outboxRowHeight: 78
    readonly property int outboxPadding: 28
    readonly property int signatureListWidth: 176
    readonly property int signatureEditorLeast: scaled(240)
    readonly property int signatureBoxHeight: scaled(178)
    readonly property int signatureChoiceWidth: 176
    readonly property int signatureChoiceHeight: scaled(42)

    // The ten colours of text in a mail, in the order they are offered. They are part of the message,
    // so they are the same in both themes.
    readonly property color inkBrown: "#96632f"
    readonly property color inkGrey: "#7d8592"
    readonly property color inkRed: "#c7162b"
    readonly property color inkOrange: "#c4441a"
    readonly property color inkYellow: "#a87400"
    readonly property color inkGreen: "#2c7a3f"
    readonly property color inkTeal: "#308280"
    readonly property color inkBlue: "#1d6fd0"
    readonly property color inkPurple: "#7764d8"
    readonly property color inkMagenta: "#b34cb3"
    // The shade each is shown in while writing; what is saved, copied and sent stays the colour above.
    readonly property color inkBrownShown: dark ? "#b7936f" : "#92602e"
    readonly property color inkGreyShown: dark ? "#939aa5" : "#646a75"
    readonly property color inkRedShown: dark ? "#e07d88" : "#c7162b"
    readonly property color inkOrangeShown: dark ? "#d88468" : "#bc4119"
    readonly property color inkYellowShown: dark ? "#bc943b" : "#8d6100"
    readonly property color inkGreenShown: dark ? "#72a67e" : "#2c793e"
    readonly property color inkTealShown: dark ? "#68a4a2" : "#2b7573"
    readonly property color inkBlueShown: dark ? "#659ddf" : "#1c69c6"
    readonly property color inkPurpleShown: dark ? "#9c8ee3" : "#6c5bc5"
    readonly property color inkMagentaShown: dark ? "#c980c9" : "#a345a3"

    // The ten colours of text, in the order of the menu, as they are sent.
    function inks(): list<color> {
        return [inkBrown, inkGrey, inkRed, inkOrange, inkYellow,
                inkGreen, inkTeal, inkBlue, inkPurple, inkMagenta]
    }

    // The shades of the ten, in the same order.
    function inksShown(): list<color> {
        return [inkBrownShown, inkGreyShown, inkRedShown,
                inkOrangeShown, inkYellowShown, inkGreenShown,
                inkTealShown, inkBlueShown, inkPurpleShown,
                inkMagentaShown]
    }

    // How a colour of text is shown while writing: one that is not ours, of a mail begun elsewhere, as it is.
    function inkShown(sent: color): color {
        const at = inks().findIndex(ink => Qt.colorEqual(ink, sent))
        return at < 0 ? sent : inksShown()[at]
    }

    // Times, in milliseconds.
    readonly property int tooltipDelay: 600
    readonly property int toastDuration: 10000
    readonly property int toastInfoDuration: 4000
    readonly property int copiedFeedback: 2000
    // A question that has just appeared takes no answer yet.
    readonly property int questionRest: 300
    readonly property int searchDebounce: 150
    readonly property int scrollBarHideDelay: 800
    readonly property int bodyPlaceholderDelay: 300
    readonly property int draftSaveDelay: 2000
    readonly property int undoSendDelay: 10000

    readonly property int undoDepth: 20
    readonly property real bodyZoomMin: 0.5
    readonly property real bodyZoomMax: 2.0

    // --- Actions, pickers and the palette (§2.13) ----------------------------------------------

    // Outlook's 25 category colours. Always beside the category's name, never alone.
    readonly property color categoryRed: dark ? "#e97276" : "#e0393e"
    readonly property color categoryOrange: dark ? "#ef7b1c" : "#c66617"
    readonly property color categoryBrown: dark ? "#be8c5c" : "#a67648"
    readonly property color categoryYellow: dark ? "#e8c400" : "#947d00"
    readonly property color categoryGreen: dark ? "#45ab4b" : "#36903b"
    readonly property color categoryTeal: dark ? "#1ca89d" : "#168e85"
    readonly property color categoryOlive: dark ? "#909e37" : "#798629"
    readonly property color categoryBlue: dark ? "#5999e6" : "#2f7fe0"
    readonly property color categoryPurple: dark ? "#a886e1" : "#8a5bd6"
    readonly property color categoryCranberry: dark ? "#df74a6" : "#d23b82"
    readonly property color categorySteel: dark ? "#8598b1" : "#708198"
    readonly property color categoryGrey: dark ? "#969696" : "#808080"
    readonly property color categoryBlack: dark ? "#828282" : "#4e4e4e"
    readonly property color categoryDarkRed: dark ? "#da5458" : "#922528"
    readonly property color categoryDarkOrange: dark ? "#ba6f31" : "#773d0e"
    readonly property color categoryDarkBrown: dark ? "#a07a55" : "#66482c"
    readonly property color categoryDarkYellow: dark ? "#94821c" : "#5a4c00"
    readonly property color categoryDarkGreen: dark ? "#48914c" : "#215925"
    readonly property color categoryDarkTeal: dark ? "#339089" : "#0e5751"
    readonly property color categoryDarkOlive: dark ? "#7c873d" : "#4a5219"
    readonly property color categoryDarkBlue: dark ? "#4483d0" : "#1d4d89"
    readonly property color categoryDarkPurple: dark ? "#956dd7" : "#5c3d8f"
    readonly property color categoryDarkCranberry: dark ? "#d1558f" : "#8b2756"
    readonly property color categoryDarkSteel: dark ? "#768495" : "#454f5d"
    readonly property color categoryDarkGrey: dark ? "#828282" : "#4d4d4d"
    // The same by the core's names for them.
    readonly property var categoryShades: ({
        "red": categoryRed, "orange": categoryOrange, "brown": categoryBrown,
        "yellow": categoryYellow, "green": categoryGreen, "teal": categoryTeal,
        "olive": categoryOlive, "blue": categoryBlue, "purple": categoryPurple,
        "cranberry": categoryCranberry, "steel": categorySteel, "grey": categoryGrey,
        "black": categoryBlack, "dark-red": categoryDarkRed,
        "dark-orange": categoryDarkOrange, "dark-brown": categoryDarkBrown,
        "dark-yellow": categoryDarkYellow, "dark-green": categoryDarkGreen,
        "dark-teal": categoryDarkTeal, "dark-olive": categoryDarkOlive,
        "dark-blue": categoryDarkBlue, "dark-purple": categoryDarkPurple,
        "dark-cranberry": categoryDarkCranberry, "dark-steel": categoryDarkSteel,
        "dark-grey": categoryDarkGrey
    })

    // Popups and dialogs.
    readonly property int pickerWidth: 340
    readonly property int pickerRows: 12
    readonly property int messageMenuWidth: 240
    readonly property int severalMenuWidth: 256
    readonly property int flagMenuWidth: 260
    readonly property int snoozeMenuWidth: 280
    readonly property int datePickerWidth: 300
    readonly property int dateTimePickerWidth: 324
    readonly property int swatchesWidth: 326
    readonly property int categoriesWidth: 520
    readonly property int shortcutsWidth: 880
    readonly property int shortcutsHeight: 600
    readonly property int shortcutsFieldWidth: 240
    readonly property int shortcutsColumnGap: 36
    readonly property int shortcutRowHeight: scaled(28)
    readonly property int categoryRowHeight: scaled(44)
    readonly property int paletteInputHeight: scaled(52)
    readonly property int paletteFooterHeight: scaled(34)
    // Parts.
    readonly property int checkBoxSize: 16
    readonly property real checkBoxLine: 1.4
    readonly property int swatch: 18
    readonly property int swatchColumns: 9
    readonly property int categoryDot: 12
    readonly property int categoryDotSmall: 10
    readonly property int categoryDotRow: 8
    readonly property int categoryDotButton: 14
    readonly property int categoryDotGap: 5
    readonly property int iconRemove: 8
    readonly property int rowAction: scaled(28)
    readonly property int weekdayHeight: scaled(24)
    readonly property int timeFieldWidth: scaled(62)
    readonly property int dragLabelOffset: 14
    readonly property real draggedOpacity: 0.45

    // --- The agenda, search and notifications (§2.14) ------------------------------------------

    readonly property int agendaTimeWidth: 40
    readonly property int agendaRowPadding: 9
    readonly property int agendaRowGap: 12
    readonly property int agendaMarkGap: 5
    readonly property int nowLineHeight: 2
    readonly property int nowLinePadding: 3
    readonly property real nowLinePlace: 0.33
    readonly property int emptyDayTop: 34
    readonly property int emptyDayBottom: 30
    readonly property int personRowHeight: scaled(52)
    readonly property int recentRemove: 24
    readonly property int iconChip: 11
    readonly property int radioSize: 16
    readonly property int radioDot: 6

    // --- The calendar (§2.16, §3.27) -----------------------------------------------------------

    // How much of a calendar's colour an event is filled with; and of that, what is over and the second stripe of "maybe".
    readonly property real eventTint: dark ? 0.24 : 0.22
    readonly property real eventTintOver: 0.45
    readonly property real eventTintStripe: 0.35
    readonly property int eventStripe: 5
    readonly property real eventMarkMix: 0.30
    readonly property int eventMark: 9
    readonly property int eventMarkGap: 5
    readonly property int eventRadius: 4
    readonly property int eventGap: 8
    readonly property int eventBar: 3
    readonly property int eventDash: 3
    readonly property int eventMinWidth: 60
    // From this height on an event's time has a line of its own.
    readonly property int eventTall: scaled(40)
    readonly property int hoursWidth: scaled(52)
    readonly property int dayMinWidth: scaled(100)
    readonly property int dayHeaderHeight: scaled(44)
    readonly property int allDayRow: scaledTarget(24)
    readonly property int monthRow: scaled(20)
    readonly property int monthWeekWidth: scaled(32)
    readonly property int monthMarkLine: 4
    readonly property int viewBarHeight: scaled(48)
    readonly property int viewMenuWidth: 264
    readonly property int eventEdge: 6
    readonly property int eventTitleWidth: 180
    readonly property int dragScroll: 600
    readonly property int smallMonthRow: scaledTarget(26)
    readonly property int smallMonthColumn: scaled(28)
    readonly property int calendarRow: scaled(28)
    readonly property int remindersWidth: 372
    readonly property int snoozeReminderWidth: 208
    readonly property int quickLookWidth: 360
    readonly property int quickEventWidth: 340
    readonly property int eventAsideWidth: 320
    readonly property int eventFormWidth: 1040
    readonly property int eventFormHeight: 760
    readonly property int eventFormMinWidth: 500
    readonly property int eventFormMinHeight: 480
    readonly property int seriesMenuWidth: 320
    readonly property int seriesMenuDragWidth: 340
    readonly property int questionSmall: 378
    readonly property int questionLarge: 480
    readonly property int questionDayWidth: 122
    readonly property int avatarQuestion: 24
    readonly property int messageFieldHeight: scaled(64)
    readonly property int quickTitleHeight: 40
    readonly property int eventDateWidth: 176
    readonly property int eventTimeWidth: 76
    readonly property int eventMenuRows: 9
    readonly property int repeatMenuWidth: 300
    readonly property int repeatPanelWidth: 364
    readonly property int eventTextLeast: 180
    readonly property int freeTimesWidth: 340
    // The person's picture on their page and on the small card, a contact in the list, and the names of what is known.
    readonly property int contactAvatar: 72
    readonly property int contactInitials: scaled(27)
    readonly property int personCardAvatar: 44
    readonly property int contactRow: scaled(52)
    readonly property int fieldLabelWidth: 92
    readonly property int fieldLabelNarrow: 76
    readonly property int personCardWidth: 340
    // A contact's form and "Are these the same person?", and the kinds of an address or a number.
    readonly property int contactFormWidth: 560
    readonly property int contactKindWidth: 110
    // Whoever is busy, and the second colour of "maybe": of the greys, so that no calendar's colour is meant.
    readonly property real freeBusyMix: 0.45
    readonly property real freeSecondMix: 0.12
    readonly property color freeBusy: contrast ? text : mix(pane, muted, freeBusyMix)
    readonly property color freeSecond: mix(pane, muted, freeSecondMix)
    readonly property int freeTimesHour: scaled(40)

    // `top` over `base`, so much of it as `part` says.
    // In a contrast theme there are no colours between the system's own.
    function mix(base: color, top: color, part: real): color {
        if (contrast)
            return part < 0.5 ? base : top
        return Qt.rgba(base.r + (top.r - base.r) * part, base.g + (top.g - base.g) * part,
                       base.b + (top.b - base.b) * part, 1)
    }

    // The colour of a calendar, by the core's name for it.
    function calendarColour(name: string): color {
        return contrast ? text : categoryShades[name] ?? muted
    }

    // --- Settings, windows and long conversations (§2.15) --------------------------------------

    readonly property int settingsNavText: 177
    readonly property int switchWidth: 36
    readonly property int switchHeight: 20
    readonly property int switchKnob: 12
    readonly property int settingWordsLeast: 220
    readonly property int settingChoiceWidth: 220
    readonly property int settingMenuWide: 260
    readonly property int settingMarkTime: 2000
    readonly property int stepperValueWidth: scaled(56)
    readonly property int themeCardWidth: 132
    readonly property int themeCardHeight: 54
    readonly property int previewBarShort: 26
    readonly property int previewBarMiddle: 36
    readonly property int previewBarLast: 30
    readonly property int previewBarLong: 44
    readonly property int previewBarTop: 6
    readonly property int previewBar: 5
    readonly property int previewBarSecond: 25
    readonly property int previewBarThird: 36
    // The two themes' own colours in the pictures of them, whichever is on.
    readonly property color previewDarkWindow: "#323232"
    readonly property color previewDarkAccent: "#47b0ff"
    readonly property color previewDarkText: "#b4b4b4"
    readonly property color previewDarkLine: "#656565"
    readonly property color previewLightWindow: "#ececec"
    readonly property color previewLightAccent: "#0062b8"
    readonly property color previewLightText: "#636363"
    readonly property color previewLightLine: "#b2b2b2"
    // The desktop's accent, as a wheel of four.
    readonly property color wheelFirst: "#ff9230"
    readonly property color wheelSecond: "#0091ff"
    readonly property color wheelThird: "#30d158"
    readonly property color wheelFourth: "#db34f2"
    readonly property int menuRowTall: scaled(44)
    readonly property int replyLabelWidth: scaled(40)
    readonly property int replyDateWidth: scaled(190)
    readonly property int replyTimeWidth: scaled(76)
    readonly property int replyTimesWidth: 130
    readonly property int replyTimesRows: 7
    readonly property int zonePickerWidth: 340
    readonly property int replyEditorHeight: 188
    readonly property int replyEditorTall: 200
    readonly property int replyAudienceWidth: 176
    readonly property int audienceMenuWidth: 300
    readonly property int encryptMenuWidth: 300
    // How long the typing rests before the core hears of it.
    readonly property int typingRest: 400
    // How long letters typed in a list of names belong together.
    readonly property int typeAheadRest: 1000
    readonly property int licenceListWidth: 250
    readonly property int mailLinkWidth: 520
    readonly property int keychainWidth: 364
    readonly property int stepNumber: scaled(20)
    readonly property int noticeWordsLeast: scaled(120)
    readonly property int conversationMoreHeight: scaled(36)
    readonly property int messageWindowWidth: 900
    readonly property int messageWindowHeight: 680
    readonly property int messageWindowMinWidth: 480
    readonly property int messageWindowMinHeight: 360
    readonly property int firstDaysWidth: 360
    // The rules (§3.42).
    readonly property int ruleRow: scaled(60)
    readonly property int ruleDialogWidth: 580
    readonly property int ruleLikeWidth: 404
    readonly property int rulesWhereWidth: 368
    readonly property int rulesWarningWidth: 480
    readonly property int ruleWhatWidth: scaled(150)
    readonly property int ruleHowWidth: scaled(96)
    readonly property int ruleFieldLeast: scaled(180)
    readonly property int foldedRowDash: 4
    // Keys (§2.16).
    readonly property int keyDialogHeight: 440
    readonly property int findKeyWidth: 540
    // Signed and encrypted mail (§2.16).
    readonly property int protectionMark: 28
    readonly property int protectionPanel: 380
    readonly property int personAvatar: 44
    readonly property int personBeside: scaled(520)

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
    // The sign-in spinner turns once a second, linearly (§2.8).
    readonly property int spinnerTurn: 1000
}
