import QtQuick

// Files with mail dragged over the folders (DESIGN §3.43): the folder that takes them is outlined, and beside the pointer stands what a drop
// does. The core says which it takes (`MailFiles.canDrop`).
DropArea {
    id: area

    required property var files
    // function(point in this item): int
    required property var folderAt
    // Messages that were dragged out of the window (ActionsDrag) can come back: then they move as if they had never left it.
    property var messages: null
    property bool areMessages: false
    property var urls: []
    property int targetRow: -1
    property point at
    readonly property string text: targetRow >= 0 ? files.dropText(urls, targetRow) : ""

    keys: ["text/uri-list"]

    function follow(event: var) {
        if (areMessages) {
            event.accepted = messages.comeBack(area, mapToItem(messages, event.x, event.y))
            return
        }
        at = Qt.point(event.x, event.y)
        const row = folderAt(at)
        targetRow = row >= 0 && files.canDrop(urls, row) ? row : -1
        event.accepted = targetRow >= 0
    }

    function over() {
        if (areMessages)
            messages.leaveAgain(area)
        areMessages = false
        urls = []
        targetRow = -1
    }

    // Whether the folder under the pointer took them.
    function take(): bool {
        const [row, dropped] = [targetRow, urls]
        over()
        if (row >= 0)
            files.dropOn(dropped, row)
        return row >= 0
    }

    onEntered: (drag) => {
        areMessages = messages !== null && drag.formats.includes(messages.messagesFormat)
        if (areMessages) {
            messages.comeBack(area, mapToItem(messages, drag.x, drag.y))
            // As below: the folders change as it moves.
            return
        }
        urls = drag.urls.map(url => url.toString())
        follow(drag)
        // The folders under it change as it moves: what isn't taken here may be there.
        drag.accepted = urls.length > 0
    }
    onPositionChanged: (drag) => follow(drag)
    onExited: over()
    onDropped: (drop) => {
        follow(drop)
        if (areMessages) {
            if (drop.accepted) {
                messages.dropBack()
                drop.accept(Qt.CopyAction)
            }
            over()
            return
        }
        // The files stay where they are, whatever the file manager offers.
        if (take())
            drop.accept(Qt.CopyAction)
    }
}
