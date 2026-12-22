import QtQuick
import QtQuick.Shapes
import MyMail

// The frame of a place that something can be dropped on but is not over (DESIGN §3.2): dashed, 2 px
// `borderStrong`, with the corners of a card. `line` and `dash` draw it thinner (what is folded away in a long conversation).
Shape {
    id: frame

    property real line: Theme.dropOutline
    property real dash: Theme.dropDash
    readonly property real inset: line / 2

    ShapePath {
        strokeWidth: frame.line
        strokeColor: Theme.borderStrong
        strokeStyle: ShapePath.DashLine
        dashPattern: [frame.dash / frame.line, frame.dash / frame.line]
        fillColor: Theme.none

        PathRectangle {
            x: frame.inset
            y: frame.inset
            width: Math.max(0, frame.width - 2 * frame.inset)
            height: Math.max(0, frame.height - 2 * frame.inset)
            radius: Theme.radiusCard
        }
    }
}
