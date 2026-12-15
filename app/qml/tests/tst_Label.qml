import QtQuick
import QtTest
import MyMail

TestCase {
    id: testCase

    name: "Label"
    width: 400
    height: 200
    visible: true
    when: windowShown

    Component {
        id: labelComponent

        Label {
            text: "Inbox"
        }
    }

    function makeLabel(properties) {
        const label = createTemporaryObject(labelComponent, testCase, properties || {})
        verify(label, "the label is created")
        return label
    }

    function cleanup() {
        Session.reset()
    }

    function test_default_is_body_text() {
        const label = makeLabel()
        compare(label.textStyle, Label.Md)
        compare(label.tone, Label.Normal)
        compare(label.font.pixelSize, Theme.textMd)
        compare(label.lineHeight, Theme.textMdLine)
        compare(label.lineHeightMode, Text.FixedHeight)
        compare(label.font.weight, Theme.weightRegular)
        compare(label.font.family, Theme.fontFamily)
        verify(Qt.colorEqual(label.color, Theme.text))
    }

    function test_styles_data() {
        return [
            { tag: "Xs", style: Label.Xs, size: 11, line: 14, weight: Font.Medium },
            { tag: "Sm", style: Label.Sm, size: 12, line: 16, weight: Font.Normal },
            { tag: "Md", style: Label.Md, size: 13, line: 18, weight: Font.Normal },
            { tag: "Base", style: Label.Base, size: 14, line: 20, weight: Font.Normal },
            { tag: "Paragraph", style: Label.Paragraph, size: 14, line: 21, weight: Font.Normal },
            { tag: "Note", style: Label.Note, size: 13, line: 19.5, weight: Font.Normal },
            { tag: "Heading", style: Label.Heading, size: 16, line: 20, weight: Font.DemiBold },
            { tag: "Lg", style: Label.Lg, size: 15, line: 24, weight: Font.Normal },
            { tag: "Xl", style: Label.Xl, size: 18, line: 24, weight: Font.DemiBold },
            { tag: "Title", style: Label.Title, size: 20, line: 26, weight: Font.DemiBold },
            { tag: "TitleLg", style: Label.TitleLg, size: 22, line: 28, weight: Font.DemiBold },
            { tag: "Display", style: Label.Display, size: 26, line: 32, weight: Font.DemiBold },
            { tag: "Mono", style: Label.Mono, size: 13, line: 18, weight: Font.Normal }
        ]
    }

    function test_styles(data) {
        const label = makeLabel({ textStyle: data.style })
        compare(label.font.pixelSize, data.size)
        compare(label.lineHeight, data.line)
        compare(label.font.weight, data.weight)
        compare(label.font.family, data.style === Label.Mono ? "Ubuntu Sans Mono" : "Ubuntu Sans")
        // The fixed line height is the label's height for one line.
        compare(label.implicitHeight, data.line)
    }

    function test_weight_can_be_picked() {
        const label = makeLabel({ textStyle: Label.Md, weight: Theme.weightSemiBold })
        compare(label.font.weight, Font.DemiBold)
        label.textStyle = Label.Base
        compare(label.font.weight, Font.DemiBold, "an explicit weight survives a style change")
    }

    function test_tones_data() {
        return [
            { tag: "dark normal", theme: "dark", tone: Label.Normal, token: "text" },
            { tag: "dark soft", theme: "dark", tone: Label.Soft, token: "textSoft" },
            { tag: "dark muted", theme: "dark", tone: Label.Muted, token: "muted" },
            { tag: "dark on accent", theme: "dark", tone: Label.AccentOn, token: "accentOn" },
            { tag: "dark negative", theme: "dark", tone: Label.Negative, token: "negative" },
            { tag: "dark warning", theme: "dark", tone: Label.Warning, token: "warning" },
            { tag: "light normal", theme: "light", tone: Label.Normal, token: "text" },
            { tag: "light soft", theme: "light", tone: Label.Soft, token: "textSoft" },
            { tag: "light muted", theme: "light", tone: Label.Muted, token: "muted" },
            { tag: "light on accent", theme: "light", tone: Label.AccentOn, token: "accentOn" },
            { tag: "light negative", theme: "light", tone: Label.Negative, token: "negative" },
            { tag: "light warning", theme: "light", tone: Label.Warning, token: "warning" }
        ]
    }

    function test_tones(data) {
        Session.dark = data.theme === "dark"
        const label = makeLabel({ tone: data.tone })
        verify(Qt.colorEqual(label.color, Theme[data.token]), label.color + " vs " + Theme[data.token])
    }

    function test_colour_follows_a_theme_change() {
        Session.dark = true
        const label = makeLabel({ tone: Label.Muted })
        verify(Qt.colorEqual(label.color, "#9aa3b2"))
        Session.dark = false
        verify(Qt.colorEqual(label.color, "#565d6a"))
    }

    function test_disabled_text_is_faint() {
        const label = makeLabel({ tone: Label.Muted })
        label.enabled = false
        verify(Qt.colorEqual(label.color, Theme.faint))
        label.enabled = true
        verify(Qt.colorEqual(label.color, Theme.muted))
    }

    function test_links_use_the_link_colour() {
        const label = makeLabel()
        verify(Qt.colorEqual(label.linkColor, Theme.link))
    }

    function test_accessible_text() {
        const label = makeLabel({ text: "Inbox · 214 messages" })
        compare(label.Accessible.role, Accessible.StaticText)
        compare(label.Accessible.name, "Inbox · 214 messages")
    }

    function test_unicode_text_is_shown_as_given() {
        const text = "Grüße, 東京, عربى, 👋"
        const label = makeLabel({ text: text })
        compare(label.text, text)
        verify(label.implicitWidth > 0)
    }

    function test_unknown_style_and_tone_fall_back_to_body_text_data() {
        return [{ tag: "too large", value: 99 }, { tag: "negative", value: -1 }]
    }

    function test_unknown_style_and_tone_fall_back_to_body_text(data) {
        const label = makeLabel({ textStyle: data.value, tone: data.value })
        compare(label.font.pixelSize, Theme.textMd)
        compare(label.lineHeight, Theme.textMdLine)
        compare(label.font.weight, Theme.weightRegular)
        compare(label.font.family, Theme.fontFamily)
        verify(Qt.colorEqual(label.color, Theme.text))
    }

    function test_the_default_weight_follows_the_style_until_one_is_picked() {
        const label = makeLabel()
        compare(label.font.weight, Theme.weightRegular)
        label.textStyle = Label.Xl
        compare(label.font.weight, Theme.weightSemiBold)
        label.textStyle = Label.Xs
        compare(label.font.weight, Theme.weightMedium)
        label.textStyle = Label.Mono
        compare(label.font.weight, Theme.weightRegular)
        compare(label.font.family, Theme.monoFontFamily)
        label.textStyle = Label.Sm
        compare(label.font.family, Theme.fontFamily, "back to the sans face")
    }

    function test_wrapped_lines_keep_the_fixed_line_height() {
        const label = makeLabel({
            width: 120,
            wrapMode: Text.Wrap,
            textStyle: Label.Base,
            text: "A sentence long enough to wrap over several lines in a narrow column"
        })
        verify(label.lineCount > 1, "it wraps")
        compare(label.implicitHeight, label.lineCount * Theme.textBaseLine)
    }

    // The note's line is 19.5: half pixels are kept, not rounded away (§2.4).
    function test_a_half_pixel_line_height() {
        const label = makeLabel({
            width: 120,
            wrapMode: Text.Wrap,
            textStyle: Label.Note,
            text: "A sentence long enough to wrap over several lines in a narrow column"
        })
        verify(label.lineCount > 1)
        compare(label.lineHeight, 19.5)
        verify(Math.abs(label.implicitHeight - label.lineCount * 19.5) <= 1,
               label.implicitHeight + " for " + label.lineCount + " lines")
    }

    function test_an_empty_label_keeps_one_line_of_height() {
        const label = makeLabel({ text: "" })
        compare(label.implicitHeight, Theme.textMdLine)
        compare(label.Accessible.name, "")
    }

    function test_the_accessible_name_follows_the_text() {
        const label = makeLabel()
        label.text = "Drafts · 2"
        compare(label.Accessible.name, "Drafts · 2")
    }

    function test_colour_follows_higher_contrast() {
        Session.dark = true
        const label = makeLabel({ tone: Label.Muted })
        Session.highContrast = true
        verify(Qt.colorEqual(label.color, Theme.textSoft))
        Session.highContrast = false
        verify(Qt.colorEqual(label.color, "#9aa3b2"))
    }
}
