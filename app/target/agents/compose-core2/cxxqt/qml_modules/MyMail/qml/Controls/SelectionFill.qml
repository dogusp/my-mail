import QtQuick
import MyMail

// The fill of a selected row or folder (DESIGN §2.2): `selection` with the 3 px `accent` bar at
// the leading edge, following the row's rounded corners as drawn; `selectionInactive` while the
// window is not active.
Rectangle {
    id: fill

    property bool windowActive: true

    radius: Theme.radiusControl
    color: Theme.accent

    Rectangle {
        objectName: "selectionShape"
        anchors.fill: parent
        anchors.leftMargin: Theme.selectionBar
        radius: parent.radius
        color: fill.windowActive ? Theme.selection : Theme.selectionInactive
    }
}
