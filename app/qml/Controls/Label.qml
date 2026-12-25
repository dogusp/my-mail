import QtQuick
import QtQuick.Templates as T
import MyMail

// Text in one of the type styles of docs/DESIGN.md §2.4. `textStyle` sets size, fixed line height
// and default weight; `weight` may pick another of the style's weights; `tone` sets the colour.
// Never set a font or a colour on a Label directly.
T.Label {
    id: control

    // Text is shown as it is, never interpreted as markup: a sender's name or a subject that
    // looks like HTML must not load an image or change the layout.
    textFormat: Text.PlainText

    enum Style {
        Xs,
        Sm,
        Md,
        Base,
        Paragraph,
        Note,
        Heading,
        Lg,
        Xl,
        Title,
        TitleLg,
        Display,
        Mono,
        KeyGroups
    }

    enum Tone {
        Normal,
        Soft,
        Muted,
        AccentOn,
        Negative,
        Warning,
        Positive
    }

    property int textStyle: Label.Md
    property int tone: Label.Normal
    property int weight: defaultWeight

    readonly property int stylePixelSize: {
        switch (textStyle) {
        case Label.Xs: return Theme.textXs
        case Label.Sm: return Theme.textSm
        case Label.Base: return Theme.textBase
        case Label.Paragraph: return Theme.paragraph
        case Label.Note: return Theme.note
        case Label.Heading: return Theme.textHeading
        case Label.Lg: return Theme.textLg
        case Label.Xl: return Theme.textXl
        case Label.Title: return Theme.title
        case Label.TitleLg: return Theme.titleLg
        case Label.Display: return Theme.display
        case Label.Mono: return Theme.mono
        case Label.KeyGroups: return Theme.keyGroups
        default: return Theme.textMd
        }
    }

    readonly property real styleLineHeight: {
        switch (textStyle) {
        case Label.Xs: return Theme.textXsLine
        case Label.Sm: return Theme.textSmLine
        case Label.Base: return Theme.textBaseLine
        case Label.Paragraph: return Theme.paragraphLine
        case Label.Note: return Theme.noteLine
        case Label.Heading: return Theme.textHeadingLine
        case Label.Lg: return Theme.textLgLine
        case Label.Xl: return Theme.textXlLine
        case Label.Title: return Theme.titleLine
        case Label.TitleLg: return Theme.titleLgLine
        case Label.Display: return Theme.displayLine
        case Label.Mono: return Theme.monoLine
        case Label.KeyGroups: return Theme.keyGroupsLine
        default: return Theme.textMdLine
        }
    }

    readonly property int defaultWeight: {
        switch (textStyle) {
        case Label.Xs: return Theme.weightMedium
        case Label.Heading:
        case Label.Xl:
        case Label.Title:
        case Label.TitleLg:
        case Label.Display:
            return Theme.weightSemiBold
        default:
            return Theme.weightRegular
        }
    }

    readonly property color toneColor: {
        switch (tone) {
        case Label.Soft: return Theme.textSoft
        case Label.Muted: return Theme.muted
        case Label.AccentOn: return Theme.accentOn
        case Label.Negative: return Theme.negative
        case Label.Warning: return Theme.warning
        case Label.Positive: return Theme.positive
        default: return Theme.text
        }
    }

    font.family: textStyle === Label.Mono || textStyle === Label.KeyGroups ? Theme.monoFontFamily : Theme.fontFamily
    font.pixelSize: stylePixelSize
    font.weight: weight
    lineHeightMode: Text.FixedHeight
    lineHeight: styleLineHeight
    color: enabled ? toneColor : Theme.faint
    linkColor: Theme.link
    verticalAlignment: Text.AlignVCenter

    Accessible.role: Accessible.StaticText
    Accessible.name: text
}
