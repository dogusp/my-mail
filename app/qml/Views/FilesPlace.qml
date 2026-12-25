import QtQuick
import MyMail

// The place of a list in a step of import and export (DESIGN §3.43): a card (`window`, 1 px `border`, radius 8) as high as the list, as long as
// there is room; a longer one scrolls in it. `least` is what it keeps in a low window.
Rectangle {
    id: place

    default property alias list: inside.data
    property bool framed: true
    property real leastRows: 4 * Theme.control

    readonly property ListView view: inside.children.length > 0 ? inside.children[0] as ListView : null
    readonly property int pad: framed ? Theme.space6 : 0
    readonly property real most: (view?.contentHeight ?? 0) + 2 * pad
    readonly property real least: Math.min(most, leastRows + 2 * pad)

    implicitHeight: least
    radius: Theme.radiusCard
    color: framed ? Theme.window : Theme.none
    border.width: framed ? Theme.borderWidth : 0
    border.color: Theme.border

    Item {
        id: inside

        anchors.fill: parent
        anchors.margins: place.pad
    }
}
