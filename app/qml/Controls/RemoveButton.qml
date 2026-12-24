import QtQuick
import MyMail

// What takes a chip away (DESIGN §2.7): an × of 8 in a circle of 16, `titleButton`, in a button of 24, so that
// it can be hit. `text` is its name.
IconButton {
    id: button

    // From the button's edge to its circle.
    readonly property real reach: Math.max(0, (Theme.space24 - Theme.controlXs) / 2)

    round: true
    implicitWidth: Theme.controlXs + 2 * reach
    implicitHeight: Theme.controlXs + 2 * reach
    leftInset: reach
    rightInset: reach
    topInset: reach
    bottomInset: reach
    iconName: "window-close"
    iconSize: Theme.iconRemove
    idleColor: Theme.textSoft
}
