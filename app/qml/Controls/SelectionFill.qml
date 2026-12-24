import QtQuick
import MyMail

// The fill of a selected row or folder (DESIGN §2.1, "Two selections"): `selection`, or `accentFill` for a
// row of a list of `content`, whose words are `accentOn` then; with the 3 px `accent` bar at the leading
// edge, following the row's rounded corners as drawn. `selectionInactive` while the window is not active.
Rectangle {
    id: fill

    property bool windowActive: true
    // A message, a result, a meeting: what the window is about, not where one is in it.
    property bool content: false

    radius: Theme.radiusControl
    color: Theme.accent

    Rectangle {
        objectName: "selectionShape"
        anchors.fill: parent
        anchors.leftMargin: Theme.selectionBar
        radius: parent.radius
        color: !fill.windowActive ? Theme.selectionInactive : fill.content ? Theme.accentFill : Theme.selection
    }
}
