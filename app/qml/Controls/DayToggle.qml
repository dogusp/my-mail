import QtQuick
import MyMail

// One of the seven days as a toggle (DESIGN §3.29, §3.31): its first letter in an outlined square of 32, in `selection` while it is on.
// A screen reader hears a check box with the day's whole name.
SegmentButton {
    id: toggle

    required property string letter
    required property string name

    width: Theme.control
    leftPadding: 0
    rightPadding: 0
    outlined: true
    text: letter
    contentItem: Label {
        horizontalAlignment: Text.AlignHCenter
        verticalAlignment: Text.AlignVCenter
        weight: Theme.weightMedium
        color: toggle.inkColor
        text: toggle.text
    }

    Accessible.role: Accessible.CheckBox
    Accessible.name: name
}
