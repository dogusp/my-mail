import QtQuick
import MyMail

// The folder that takes the messages being dragged (DESIGN §3.12): `selection` with a 1 px `accent`
// outline, over the row.
Rectangle {
    objectName: "dropMark"
    radius: Theme.radiusControl
    color: Theme.selection
    border.width: Theme.borderWidth
    border.color: Theme.accent
}
