pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The edges a window without the desktop's frame is resized by (DESIGN §3.1): `resizeBand` along each
// edge and `resizeCorner` along both edges at each corner.
Item {
    id: band

    required property var hostWindow

    Repeater {
        // Each one's edges and its place: along the top and bottom, then the sides, then two strips a
        // corner.
        model: [
            [Qt.TopEdge], [Qt.BottomEdge], [Qt.LeftEdge], [Qt.RightEdge],
            [Qt.TopEdge, Qt.LeftEdge], [Qt.TopEdge, Qt.RightEdge],
            [Qt.BottomEdge, Qt.LeftEdge], [Qt.BottomEdge, Qt.RightEdge],
            [Qt.LeftEdge, Qt.TopEdge], [Qt.RightEdge, Qt.TopEdge],
            [Qt.LeftEdge, Qt.BottomEdge], [Qt.RightEdge, Qt.BottomEdge]
        ]

        delegate: Item {
            id: grip

            required property var modelData
            // The edge it lies along, and for a corner the other one.
            readonly property int along: modelData[0]
            readonly property int corner: modelData[1] ?? 0
            readonly property bool level: along === Qt.TopEdge || along === Qt.BottomEdge
            readonly property int length: level ? band.width : band.height

            objectName: "resizeGrip"
            width: level ? (corner ? Theme.resizeCorner : length - 2 * Theme.resizeCorner) : Theme.resizeBand
            height: level ? Theme.resizeBand : (corner ? Theme.resizeCorner : length - 2 * Theme.resizeCorner)
            x: along === Qt.RightEdge ? band.width - width
             : along === Qt.LeftEdge || corner === Qt.LeftEdge ? 0
             : corner === Qt.RightEdge ? band.width - width : Theme.resizeCorner
            y: along === Qt.BottomEdge ? band.height - height
             : along === Qt.TopEdge || corner === Qt.TopEdge ? 0
             : corner === Qt.BottomEdge ? band.height - height : Theme.resizeCorner

            HoverHandler {
                cursorShape: {
                    if (!grip.corner)
                        return grip.level ? Qt.SizeVerCursor : Qt.SizeHorCursor
                    const both = grip.along | grip.corner
                    return both === (Qt.TopEdge | Qt.LeftEdge) || both === (Qt.BottomEdge | Qt.RightEdge)
                        ? Qt.SizeFDiagCursor : Qt.SizeBDiagCursor
                }
            }

            DragHandler {
                target: null
                onActiveChanged: if (active) band.hostWindow.startSystemResize(grip.along | grip.corner)
            }
        }
    }
}
