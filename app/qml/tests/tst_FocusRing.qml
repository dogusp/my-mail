import QtQuick
import QtTest
import MyMail

TestCase {
    id: testCase

    name: "FocusRing"

    function cleanup() {
        Session.reset()
    }
    width: 200
    height: 200
    visible: true
    when: windowShown

    Component {
        id: targetComponent

        Item {
            width: 100
            height: 32

            FocusRing {}
        }
    }

    function makeRing() {
        const target = createTemporaryObject(targetComponent, testCase)
        verify(target)
        const ring = findChild(target, "focusRing")
        verify(ring)
        return ring
    }

    function test_hidden_until_shown() {
        const ring = makeRing()
        verify(!ring.visible)
        ring.shown = true
        verify(ring.visible)
    }

    function test_drawn_one_pixel_outside_its_parent() {
        const ring = makeRing()
        ring.shown = true
        const outset = Theme.focusRingOffset + Theme.focusRingWidth
        compare(outset, 3, "a 1 px gap, then the 2 px ring")
        compare(ring.x, -outset)
        compare(ring.y, -outset)
        compare(ring.width, 100 + 2 * outset)
        compare(ring.height, 32 + 2 * outset)
    }

    Component {
        id: filledComponent

        Rectangle {
            width: 120
            height: 32
            radius: Theme.radiusControl
            color: Theme.accent

            FocusRing {
                shown: true
            }
        }
    }

    function test_a_gap_separates_the_ring_from_an_accent_fill() {
        Session.dark = false
        const button = createTemporaryObject(filledComponent, testCase, { x: 40, y: 40 })
        waitForRendering(button)
        const image = grabImage(testCase)
        const middle = 40 + 16
        // Left of the button: the ring (2 px), the gap (1 px), then the fill.
        verify(Qt.colorEqual(image.pixel(40 - 3, middle), Theme.accent), "outer ring pixel")
        verify(Qt.colorEqual(image.pixel(40 - 2, middle), Theme.accent), "inner ring pixel")
        verify(!Qt.colorEqual(image.pixel(40 - 1, middle), Theme.accent), "the gap is not accent")
        verify(Qt.colorEqual(image.pixel(40, middle), Theme.accent), "the button's fill")
        Session.reset()
    }

    // The fill stands around the white ring: beside a white pane it would not be seen at the edge.
    function test_on_a_chosen_row_the_ring_is_within_the_fill() {
        Session.dark = false
        const row = createTemporaryObject(filledComponent, testCase, { x: 40, y: 40, color: Theme.accentFill })
        const ring = findChild(row, "focusRing")
        ring.inside = true
        ring.onAccent = true
        waitForRendering(row)
        const image = grabImage(testCase)
        const middle = 40 + 16
        for (const [x, color] of [[0, Theme.accentFill], [1, Theme.accentFill], [2, Theme.accentOn], [3, Theme.accentOn], [4, Theme.accentFill]])
            verify(Qt.colorEqual(image.pixel(40 + x, middle), color), "pixel " + x)
        Session.reset()
    }

    function test_a_two_pixel_accent_outline() {
        const ring = makeRing()
        compare(ring.border.width, Theme.focusRingWidth)
        verify(Qt.colorEqual(ring.border.color, Theme.focusRing))
        compare(ring.color.a, 0)
    }

    function test_its_corners_follow_the_target() {
        const ring = makeRing()
        compare(ring.radius, Theme.radiusControl + 3)
        ring.targetRadius = Theme.radiusCard
        compare(ring.radius, Theme.radiusCard + 3)
    }

    function test_it_hides_again() {
        const ring = makeRing()
        ring.shown = true
        verify(ring.visible)
        ring.shown = false
        verify(!ring.visible)
    }

    function test_it_follows_its_parent_size() {
        const ring = makeRing()
        ring.parent.width = 200
        ring.parent.height = 44
        compare(ring.width, 200 + 6)
        compare(ring.height, 44 + 6)
    }

    function test_its_colour_follows_the_theme() {
        const ring = makeRing()
        Session.dark = true
        verify(Qt.colorEqual(ring.border.color, "#47b0ff"))
        Session.dark = false
        verify(Qt.colorEqual(ring.border.color, "#0062b8"))
        Session.reset()
    }
}
