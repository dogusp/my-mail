import QtQuick
import MyMail

// One step of the dialog for keys (DESIGN §3.41): the title in 18/600, the step's own content, and its buttons at the bottom.
// What is higher than the dialog scrolls; the buttons stay.
FocusScope {
    id: step

    required property var keys
    // What the keyboard goes to when the step comes.
    property Item firstItem: null
    // Its hold, when it is a button that decides about a key.
    property KeyHold firstHold: null
    default property alias content: rows.data
    readonly property int ring: Theme.focusRingWidth + Theme.focusRingOffset
    property alias buttons: foot.data

    signal cancelled()

    focus: true
    // From the buttons too, which stand under what scrolls.
    Keys.onPressed: (event) => event.accepted = page.scrollWith(event)

    ScrollPage {
        id: page

        objectName: "keyPage"
        // As much wider than its content as a focus ring needs, or it would be cut off.
        x: -step.ring
        width: parent.width + 2 * step.ring
        height: parent.height - foot.height - Theme.space12
        followed: rows
        barLasts: true
        contentHeight: rows.height + step.ring

        Column {
            id: rows

            x: step.ring
            width: step.width
            spacing: Theme.space12

            Label {
                objectName: "keyTitle"
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Xl
                wrapMode: Text.Wrap
                text: step.keys.title
                Accessible.role: Accessible.Heading
            }
        }
    }

    // They wrap when large text leaves them no room beside each other.
    Flow {
        id: foot

        width: parent.width
        anchors.bottom: parent.bottom
        spacing: Theme.space8
    }
}
