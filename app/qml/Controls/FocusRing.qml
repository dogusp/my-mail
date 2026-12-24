import QtQuick
import MyMail

// The keyboard focus indicator: a 2 px accent outline drawn 1 px outside its parent's edge
// (DESIGN §2.5). The 1 px gap shows the surface behind the control, so the ring stays visible
// around an accent-filled button. Shown only for keyboard focus (a control's `visualFocus`),
// never after a click.
Rectangle {
    id: ring

    objectName: "focusRing"
    // Whether the ring is visible; bind it to the control's `visualFocus`.
    property bool shown: false
    // The corner radius of the shape the ring surrounds.
    property real targetRadius: Theme.radiusControl
    // Drawn inside the shape instead (list rows and menu items, DESIGN §2.7).
    property bool inside: false
    // On a chosen message, whose fill is the accent's: in `accentOn`, and its own width further in. At the
    // very edge a white ring would run into the white pane beside it and not be seen.
    property bool onAccent: false

    anchors.fill: parent
    // The border is drawn inside the rectangle, so the rectangle reaches past the gap by the
    // ring's own width.
    readonly property real outset: onAccent ? -Theme.focusRingWidth : inside ? 0 : Theme.focusRingOffset + Theme.focusRingWidth

    anchors.margins: -outset
    radius: targetRadius + outset
    color: Theme.none
    border.width: Theme.focusRingWidth
    border.color: ring.onAccent ? Theme.accentOn : Theme.focusRing
    visible: shown
}
