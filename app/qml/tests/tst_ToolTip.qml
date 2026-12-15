import QtQuick
import QtTest
import MyMail

TestCase {
    id: testCase

    name: "ToolTip"
    width: 400
    height: 300
    visible: true
    when: windowShown

    Component {
        id: anchorComponent

        Item {
            x: 150
            y: 50
            width: 32
            height: 32

            property alias tip: tip

            ToolTip {
                id: tip

                text: "Archive (Backspace)"
            }
        }
    }

    function makeTip() {
        const anchor = createTemporaryObject(anchorComponent, testCase)
        verify(anchor)
        return anchor.tip
    }

    function cleanup() {
        Session.reset()
    }

    function test_opens_below_its_control_centred() {
        const tip = makeTip()
        tip.open()
        tryCompare(tip, "opened", true)
        compare(tip.y, 32 + Theme.space4)
        compare(tip.x, Math.round((32 - tip.width) / 2))
    }

    function test_a_raised_surface_with_a_strong_outline_data() {
        return [{ tag: "dark", theme: "dark" }, { tag: "light", theme: "light" }]
    }

    function test_a_raised_surface_with_a_strong_outline(data) {
        Session.dark = data.theme === "dark"
        const tip = makeTip()
        verify(Qt.colorEqual(tip.background.color, Theme.raised))
        verify(Qt.colorEqual(tip.background.border.color, Theme.borderStrong))
        compare(tip.background.border.width, Theme.borderWidth)
        compare(tip.background.radius, Theme.radiusControl)
        verify(Qt.colorEqual(tip.contentItem.color, Theme.text))
    }

    function test_small_text_with_the_shortcut() {
        const tip = makeTip()
        compare(tip.contentItem.text, "Archive (Backspace)")
        compare(tip.font.pixelSize, Theme.textSm)
        compare(tip.font.family, "Ubuntu Sans")
    }

    function test_fades_in_to_full_opacity_and_out() {
        const tip = makeTip()
        tip.open()
        tryCompare(tip, "opacity", 1, Theme.tooltipDelay + Theme.fadeNormal + 1000)
        tip.close()
        tryCompare(tip, "visible", false, Theme.fadeNormal + 1000)
    }

    function test_the_fade_lasts_durationNormal() {
        const tip = makeTip()
        compare(tip.fadeDuration, Theme.durationNormal)
        compare(tip.enterDuration, Theme.durationNormal)
        compare(tip.exitDuration, Theme.durationNormal)
    }

    // DESIGN §2.8: with reduced motion fades stay, shortened to durationFast; they do not
    // become instant (a fade is not motion).
    function test_reduced_motion_keeps_a_short_fade() {
        Session.reduceMotion = true
        const tip = makeTip()
        compare(tip.fadeDuration, Theme.durationFast)
        compare(tip.enterDuration, Theme.durationFast)
        compare(tip.exitDuration, Theme.durationFast)
        verify(Theme.durationFast > 0)

        const recorder = createTemporaryObject(opacityRecorderComponent, testCase, { tip: tip })
        tip.open()
        tryCompare(tip, "opened", true, Theme.tooltipDelay + 2000)
        tryCompare(tip, "opacity", 1, 2000)
        verify(recorder.values.some(value => value > 0 && value < 1),
               "it still fades in: " + recorder.values)
    }

    function test_waits_the_delay() {
        const tip = makeTip()
        compare(tip.delay, Theme.tooltipDelay)
        compare(Theme.tooltipDelay, 600)
    }

    // Asked to show, it stays hidden for the delay (here checked at half of it) and shows after.
    function test_hidden_until_the_delay_has_passed() {
        const tip = makeTip()
        const start = Date.now()
        tip.visible = true
        wait(Theme.tooltipDelay / 2)
        verify(!tip.visible, "hidden at " + (Date.now() - start) + " ms")
        verify(!tip.opened)
        tryCompare(tip, "opened", true, Theme.tooltipDelay + 2000)
        verify(Date.now() - start >= Theme.tooltipDelay - 20,
               "shown after " + (Date.now() - start) + " ms")
    }

    Component {
        id: loneComponent

        ToolTip {
            text: "Alone"
        }
    }

    Component {
        id: longComponent

        Item {
            x: 10
            y: 10
            width: 32
            height: 32

            property alias tip: longTip

            ToolTip {
                id: longTip

                text: "Move the selected messages to another folder, then go on to the next message in the list (Ctrl+Shift+V)"
            }
        }
    }

    function test_without_a_parent_it_sits_at_the_origin() {
        const tip = createTemporaryObject(loneComponent, null)
        verify(tip)
        compare(tip.parent, null)
        compare(tip.x, 0)
        compare(tip.y, 0)
    }

    function test_the_padding_and_margins() {
        const tip = makeTip()
        compare(tip.topPadding, Theme.space4)
        compare(tip.bottomPadding, Theme.space4)
        compare(tip.leftPadding, Theme.space8)
        compare(tip.rightPadding, Theme.space8)
        compare(tip.margins, Theme.space6)
        compare(tip.contentItem.lineHeight, Theme.textSmLine)
        compare(tip.contentItem.lineHeightMode, Text.FixedHeight)
    }

    Component {
        id: opacityRecorderComponent

        QtObject {
            property var tip
            property var values: []

            property Connections watcher: Connections {
                target: tip

                function onOpacityChanged() {
                    values.push(tip.opacity)
                }
            }
        }
    }

    function test_it_fades_in_and_out_through_partial_opacity() {
        const tip = makeTip()
        const recorder = createTemporaryObject(opacityRecorderComponent, testCase, { tip: tip })
        tip.open()
        tryCompare(tip, "opened", true, Theme.tooltipDelay + 2000)
        tryCompare(tip, "opacity", 1, 2000)
        verify(recorder.values.some(value => value > 0 && value < 1),
               "it faded in: " + recorder.values)

        recorder.values = []
        tip.close()
        tryCompare(tip, "visible", false, 2000)
        verify(recorder.values.some(value => value > 0 && value < 1),
               "it faded out: " + recorder.values)
    }

    function test_a_press_outside_its_control_closes_it() {
        const tip = makeTip()
        tip.open()
        tryCompare(tip, "opened", true)
        mouseClick(testCase, 10, testCase.height - 10)
        tryCompare(tip, "visible", false, Theme.fadeNormal + 1000)
    }

    function test_long_text_wraps_inside_the_window() {
        const anchor = createTemporaryObject(longComponent, testCase)
        const tip = anchor.tip
        tip.open()
        tryCompare(tip, "opened", true)
        const box = tip.contentItem.mapToItem(null, 0, 0, tip.contentItem.width, 0)
        verify(tip.contentItem.lineCount > 1, "it wraps")
        verify(box.x >= 0 && box.x + box.width <= testCase.width,
               "inside the window: " + box.x + " + " + box.width)
        compare(tip.height, tip.contentItem.lineCount * Theme.textSmLine + 2 * Theme.space4)
    }
}
