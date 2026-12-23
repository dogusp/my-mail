import QtQuick
import MyMail

// A static bar where text is about to be (DESIGN §3.1, first load): `selectionInactive`, radius 4,
// `part` of the space it has. It never moves or shimmers, and screen readers pass over it.
Rectangle {
    required property real part
    // The width it takes its part of.
    required property real space

    implicitWidth: Math.round(space * part)
    implicitHeight: Theme.placeholderBarSmall
    radius: Theme.radiusSmall
    color: Theme.selectionInactive

    Accessible.ignored: true
}
