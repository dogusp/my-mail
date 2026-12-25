import QtQuick
import MyMail

// The buttons at the foot of an account card (DESIGN §3.3), 8 px apart, on another line where there is no room, the
// main one first. In a narrow window (§3.44) a card that is higher than what is seen of it scrolls under them: they
// stand at the edge of what is seen (`sight`, how far down the card that is), on a ground of their own.
Item {
    id: foot

    default property alias buttons: flow.data
    property real sight: Infinity
    // The card's margin, and where the foot ends in the card.
    property real margin: 0
    property real end: 0
    // The corners it lies in.
    property real corner: 0
    readonly property real lift: visible ? Math.max(0, end + margin - sight) : 0
    // What it takes of what is seen.
    readonly property real covered: lift > 0 ? height + margin + Theme.space12 : 0

    implicitWidth: flow.implicitWidth
    implicitHeight: flow.implicitHeight
    z: 1
    transform: Translate { y: -foot.lift }

    Rectangle {
        objectName: "footGround"
        visible: foot.lift > 0
        x: -foot.margin
        y: -Theme.space12
        width: foot.width + 2 * foot.margin
        height: foot.covered
        bottomLeftRadius: foot.corner
        bottomRightRadius: foot.corner
        color: Theme.pane

        Rectangle {
            width: parent.width
            height: Theme.borderWidth
            color: Theme.border
        }
    }

    Flow {
        id: flow

        width: parent.width
        spacing: Theme.space8
    }
}
