import QtQuick
import QtQuick.Shapes
import MyMail

// The one spinner of the application, for the sign-in wait (DESIGN §2.8): a 16 px ring in
// `border` with an `accent` arc, one turn a second, linear. It turns only while `running` and
// visible. With reduced motion it is not shown at all, whatever its owner says of `visible`, and takes no
// room: the text next to it ("Waiting for Microsoft…") already ends in an ellipsis.
Item {
    id: spinner

    property bool running: true
    readonly property bool turning: turn.running

    implicitWidth: Theme.reduceMotion ? 0 : Theme.spinnerSize
    implicitHeight: Theme.spinnerSize
    visible: !Theme.reduceMotion

    Rectangle {
        anchors.fill: parent
        visible: !Theme.reduceMotion
        radius: width / 2
        color: Theme.none
        border.width: Theme.spinnerStroke
        border.color: Theme.border
    }

    Shape {
        id: arc

        visible: !Theme.reduceMotion
        anchors.fill: parent
        preferredRendererType: Shape.CurveRenderer

        ShapePath {
            strokeColor: Theme.accent
            strokeWidth: Theme.spinnerStroke
            fillColor: Theme.none
            capStyle: ShapePath.FlatCap

            PathAngleArc {
                centerX: arc.width / 2
                centerY: arc.height / 2
                radiusX: (arc.width - Theme.spinnerStroke) / 2
                radiusY: (arc.height - Theme.spinnerStroke) / 2
                // A quarter of the ring, as drawn (the top border of the CSS ring).
                startAngle: -135
                sweepAngle: 90
            }
        }

        RotationAnimator on rotation {
            id: turn

            from: 0
            to: 360
            duration: Theme.spinnerTurn
            loops: Animation.Infinite
            running: spinner.running && spinner.visible && !Theme.reduceMotion
        }
    }

    Accessible.ignored: true
}
