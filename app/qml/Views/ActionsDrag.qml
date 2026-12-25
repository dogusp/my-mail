import QtQuick
import MyMail

// Dragging messages to a folder (DESIGN §3.12): the label that follows the pointer and names what a
// drop would do. It lies over the whole window and only draws; whoever starts the drag moves it
// with `follow`, and `folderAt` says which row of the folder pane is under a point (-1 for none).
// The core decides whether the row takes the messages and what is said (`actions.dropText`).
//
// For other programs the messages are files (DESIGN §3.43): once all of them are there (`actions.dragFiles`) the drag becomes the
// system's own, and any program can take a copy. That is not left until the pointer is outside of the window, as nobody can say here whether
// another window lies over it. Over our own window (FilesDrop, and the area in MainScreen) it stays the messages.
Item {
    id: drag

    required property var actions
    // function(point in this item): int
    required property var folderAt

    property bool active: false
    property point at
    // The folder row that would take them, -1 for none; FolderRow lights up with it.
    property int targetRow: -1
    // Where the pointer is, no longer the window's.
    readonly property bool outside: active && !gone && (at.x < 0 || at.y < 0 || at.x >= width || at.y >= height)
    // The system has the drag.
    property bool gone: false
    // Which area of our window the system's drag is over, and the folder it was let go on, -1 for none.
    property var over: null
    property int rowTaken: -1
    // Says to our own windows that these are messages.
    readonly property string messagesFormat: "application/x-my-mail-messages"

    // Runs the system's drag until the files are let go, and answers whether somebody took them. The tests have their own.
    property var hand: (files) => {
        const data = { "text/uri-list": files.join("\r\n") + "\r\n" }
        data[messagesFormat] = "messages"
        carrier.Drag.mimeData = data
        // Qt starts it only for what is being dragged already; `Drag.None` leaves the beginning to us.
        carrier.Drag.active = true
        const taken = carrier.Drag.startDrag(Qt.CopyAction) !== Qt.IgnoreAction
        carrier.Drag.active = false
        return taken
    }

    readonly property bool leaves: active && !gone && actions.dragFiles.length > 0

    // Not in the middle of the pointer's move: the system's drag has its own loop.
    onLeavesChanged: if (leaves) Qt.callLater(goOut)

    function goOut() {
        if (!leaves)
            return
        gone = true
        rowTaken = -1
        const taken = hand(actions.dragFiles)
        const row = rowTaken
        gone = false
        over = null
        // On a folder of ours nobody else has the files.
        end(taken && row < 0 ? "out" : "")
        if (row >= 0)
            actions.dropOn(row)
    }

    // The system's drag is over the folders, in this area: whether the one there takes them.
    function comeBack(area: Item, point: point): bool {
        if (!gone)
            return false
        over = area
        moveTo(point)
        return targetRow >= 0
    }

    // It is over anything else of our window, which takes no messages.
    function passBy(area: Item, point: point) {
        if (!gone)
            return
        over = area
        at = point
        targetRow = -1
    }

    // It left the area. The next one may have it already.
    function leaveAgain(area: Item) {
        if (over !== area)
            return
        over = null
        targetRow = -1
    }

    // Let go there. They move when the system's drag is over.
    function dropBack() {
        rowTaken = targetRow
    }

    function end(went: string) {
        if (!active)
            return
        active = false
        targetRow = -1
        actions.endDrag(went)
    }
    readonly property string text: active ? (targetRow >= 0 ? actions.dropText(targetRow) : actions.dragText) : ""

    function begin(point: point) {
        actions.beginDrag()
        active = true
        follow(point)
    }

    function follow(point: point) {
        if (!active || gone)
            return
        moveTo(point)
    }

    function moveTo(point: point) {
        at = point
        const row = outside ? -1 : folderAt(point)
        targetRow = row >= 0 && actions.canDrop(row) ? row : -1
    }

    // The button was let go: the messages move, or nothing happens when no folder takes them.
    function drop() {
        if (!active || gone)
            return
        const row = targetRow
        end(outside ? "outside" : "")
        if (row >= 0)
            actions.dropOn(row)
    }

    // Esc, or the drag was taken away.
    function cancel() {
        if (!gone)
            end("")
    }

    Item {
        id: carrier

        Drag.dragType: Drag.None
    }

    DragLabel {
        anchors.fill: parent
        at: drag.at
        text: drag.gone && drag.over === null ? "" : drag.text
        marks: drag.targetRow >= 0 ? drag.actions.dropMarks(drag.targetRow) : ""
    }

    // The keys move messages with "Move to…"; dragging is the pointer's.
    Accessible.ignored: true
}
