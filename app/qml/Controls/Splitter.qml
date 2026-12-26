import QtQuick
import QtQuick.Templates as T
import MyMail

// The line between two panes (DESIGN §2.7): 1 px `border`, inside an invisible 6 px zone that is
// dragged to resize the pane on its left. It shows the size it is given and reports the size
// asked for with `moved`; whoever keeps the size decides. A double click asks for the first size
// again. From the keyboard (WCAG 2.5.7): Left and Right move it 10 px, Home and End go to the
// smallest and largest, Enter to the first size.
T.Control {
    id: splitter

    // The size of the pane on the left, and what it may be.
    required property real size
    required property real minimum
    required property real maximum
    required property real initial
    // What it resizes, for screen readers ("Folder list width").
    required property string name

    signal moved(real size)

    function ask(size: real) {
        const wanted = Math.round(Math.max(splitter.minimum, Math.min(splitter.maximum, size)))
        if (wanted !== Math.round(splitter.size))
            splitter.moved(wanted)
    }

    implicitWidth: Theme.splitterZone
    padding: 0
    focusPolicy: Qt.TabFocus

    background: Item {
        Rectangle {
            objectName: "splitterLine"
            x: Math.floor(parent.width / 2)
            width: Theme.splitterLine
            height: parent.height
            color: Theme.border
        }

        // Focused or dragged, the line itself is the mark: 2 px of the accent.
        Rectangle {
            objectName: "splitterMark"
            x: Math.floor(parent.width / 2) + Theme.splitterLine - width
            width: Theme.focusRingWidth
            height: parent.height
            color: Theme.focusRing
            visible: splitter.visualFocus || drag.active
        }
    }

    HoverHandler {
        cursorShape: Qt.SplitHCursor
    }

    DragHandler {
        id: drag

        property real startSize: 0

        target: null
        yAxis.enabled: false
        // The splitter moves under the pointer, so the distance is measured in the window.
        readonly property real distance: centroid.scenePosition.x - centroid.scenePressPosition.x
        onActiveChanged: if (active) startSize = splitter.size
        onDistanceChanged: if (active) splitter.ask(startSize + distance)
    }

    TapHandler {
        objectName: "splitterTaps"
        gesturePolicy: TapHandler.DragThreshold
        onDoubleTapped: splitter.ask(splitter.initial)
    }

    Keys.onPressed: (event) => {
        if (event.key === Qt.Key_Left)
            splitter.ask(splitter.size - Theme.splitterStep)
        else if (event.key === Qt.Key_Right)
            splitter.ask(splitter.size + Theme.splitterStep)
        else if (event.key === Qt.Key_Home)
            splitter.ask(splitter.minimum)
        else if (event.key === Qt.Key_End)
            splitter.ask(splitter.maximum)
        else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
            splitter.ask(splitter.initial)
        else
            return
        event.accepted = true
        Qt.callLater(splitter.saySize)
    }
    signal announced(string text)
    function saySize() {
        Accessible.announce(spokenSize)
        announced(spokenSize)
    }
    readonly property string spokenSize: Math.round(size) + " wide"

    Accessible.role: Accessible.Splitter
    Accessible.name: name
    Accessible.description: spokenSize + ". Left and Right change it, Enter resets it"
    Accessible.focusable: true
}
