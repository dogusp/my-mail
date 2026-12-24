import QtQuick
import MyMail

// The box of a check box (DESIGN §3.12): 16 px, radius 4, a 1.4 px `muted` outline while off;
// `controlOn` with an `accentOn` tick when on, or a dash when only some of several things have it.
// Only the picture: CheckBox, a message row and a picker's row each put it on their own control.
Rectangle {
    id: mark

    enum State {
        Off,
        Some,
        On
    }

    property int value: CheckMark.Off
    readonly property bool filled: value !== CheckMark.Off
    // On a selected row an empty box is drawn in the row's own secondary colour.
    property bool onSelection: false
    // On the `accentFill` of a chosen message the box is `accentOn`, with its tick in `accentFill`.
    property bool reversed: false

    implicitWidth: Theme.checkBoxSize
    implicitHeight: Theme.checkBoxSize
    radius: Theme.radiusSmall
    color: !filled ? Theme.none : !enabled ? Theme.faint : reversed ? Theme.accentOn : Theme.controlOn
    border.width: filled ? 0 : Theme.checkBoxLine
    border.color: !enabled ? Theme.border : reversed ? Theme.accentOn : onSelection ? Theme.textSoft : Theme.muted
    border.pixelAligned: false

    Icon {
        objectName: "tick"
        anchors.centerIn: parent
        glyph: mark.value === CheckMark.On ? "box-check" : mark.value === CheckMark.Some ? "box-some" : ""
        size: Theme.iconSm
        color: !mark.enabled ? Theme.window : mark.reversed ? Theme.accentFill : Theme.accentOn
    }

    Accessible.ignored: true
}
