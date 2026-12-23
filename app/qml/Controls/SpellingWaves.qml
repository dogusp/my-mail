import QtQuick
import QtQuick.Shapes
import MyMail

// The lines under misspelt words (DESIGN §3.2): a `negative` wave, 1 px thick and 2 high, 4 from crest to
// crest. They are drawn over the text and are no part of it. `lines` has x, y and width of each.
Shape {
    id: waves

    property list<real> lines: []

    visible: lines.length > 0
    preferredRendererType: Shape.CurveRenderer
    Accessible.ignored: true

    ShapePath {
        strokeColor: Theme.negative
        strokeWidth: Theme.borderWidth
        fillColor: Theme.none
        capStyle: ShapePath.FlatCap

        PathSvg {
            path: Spelling.waves(waves.lines, Theme.space2, Theme.space4)
        }
    }
}
