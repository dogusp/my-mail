import QtQuick
import QtQuick.Templates as T
import MyMail

// Something to read that can be higher than its place (DESIGN §4.3): while it is, it is a Tab stop with the ring inside its edge, and the
// arrows, Page Up, Page Down, `Space`, Home and End read on in it, from the buttons in it too (but `Space`, which presses them).
T.Control {
    id: control

    default property alias parts: column.data
    property alias footPadding: column.bottomPadding
    required property string objectBase
    property real beside: Theme.space28
    property real above: Theme.space22
    property color ground: Theme.none
    readonly property alias view: page

    function toTop() {
        page.contentY = 0
    }

    padding: 0
    spacing: Theme.space14
    focusPolicy: page.contentHeight > page.height ? Qt.TabFocus : Qt.NoFocus

    background: Rectangle {
        color: control.ground
    }
    contentItem: ScrollPage {
        id: page

        objectName: control.objectBase + "Flick"
        followed: column
        contentHeight: column.height + 2 * control.above

        Column {
            id: column

            x: control.beside
            y: control.above
            width: Math.max(0, page.width - 2 * control.beside)
            spacing: control.spacing
        }
    }

    Keys.onPressed: (event) => {
        if (!activeFocus)
            return
        const step = event.key === Qt.Key_Space && event.modifiers === Qt.NoModifier ? page.height - Theme.space40 : page.stepOf(event)
        page.scrollBy(step)
        // Its own keys at its end too: they are not to move something else then.
        event.accepted = step !== 0
    }

    FocusRing {
        shown: control.visualFocus
        inside: true
        targetRadius: 0
    }
}
