pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The base of ChipGroup and TabGroup: a few choices of which exactly one is current. The group is
// one Tab stop (DESIGN §4.3); Left and Right (or Up and Down) choose the one before or after,
// Home and End the first and last, and a click any. It decides nothing: it reports `chosen`, and
// whoever owns the state changes `currentIndex`. When the choices do not fit on one line they
// wrap to the next, so none is ever out of reach.
T.Control {
    id: group

    // The words, in order.
    required property list<string> labels
    property int currentIndex: 0
    // How one choice is drawn; it takes `index` and `modelData`.
    required property Component choice

    signal chosen(int index)

    function choose(index: int) {
        if (group.enabled && index >= 0 && index < group.labels.length && index !== group.currentIndex)
            group.chosen(index)
    }

    function clicked(index: int) {
        group.forceActiveFocus(Qt.MouseFocusReason)
        // Already focused, the control keeps its old reason; a click never shows the ring.
        group.focusReason = Qt.MouseFocusReason
        group.choose(index)
    }

    // All on one line. A Flow asks only for the width of the lines it has: once wrapped, by text that grew,
    // it would never ask for the room again.
    readonly property real lineWidth: {
        let sum = 0
        for (let index = 0; index < choices.count; ++index)
            sum += (choices.itemAt(index)?.implicitWidth ?? 0) + (index > 0 ? spacing : 0)
        return Math.ceil(sum)
    }

    implicitWidth: lineWidth + leftPadding + rightPadding
    implicitHeight: implicitContentHeight + topPadding + bottomPadding
    padding: 0
    focusPolicy: Qt.StrongFocus

    contentItem: Flow {
        spacing: group.spacing

        Repeater {
            id: choices

            objectName: "choices"
            model: group.labels
            delegate: group.choice
        }
    }

    Keys.onPressed: (event) => {
        if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
            return
        if (event.key === Qt.Key_Left || event.key === Qt.Key_Up)
            group.choose(group.currentIndex - 1)
        else if (event.key === Qt.Key_Right || event.key === Qt.Key_Down)
            group.choose(group.currentIndex + 1)
        else if (event.key === Qt.Key_Home)
            group.choose(0)
        else if (event.key === Qt.Key_End)
            group.choose(group.labels.length - 1)
        else
            return
        event.accepted = true
    }
}
