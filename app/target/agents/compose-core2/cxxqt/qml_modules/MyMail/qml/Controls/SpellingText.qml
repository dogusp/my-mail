import QtQuick
import QtQuick.Templates as T
import MyMail

// Has the text of a `RichTextArea` checked while it is written, and draws the lines under misspelt words
// (DESIGN §3.2). Only paragraphs that changed are asked about, a moment after the last key, and never
// twice at a time. The word at the cursor waits until it is written.
Item {
    id: spelling

    required property T.TextArea target
    // Where the text scrolls: lines are drawn for what is seen of it, and a screen more on both sides.
    property Flickable view: null
    readonly property alias lines: waves.lines

    property int ticket: 0
    property bool again: false
    // The end of what is being typed; -1 when the cursor went elsewhere.
    property int typing: -1
    property bool touched: false

    // The user changed the text.
    function edited() {
        touched = true
        pause.restart()
        Qt.callLater(draw)
    }

    // Another text, or other rules.
    function check() {
        if (ticket > 0) {
            again = true
            return
        }
        again = false
        ticket = Spelling.check(target.textDocument)
        draw()
    }

    function draw() {
        if (touched)
            typing = target.cursorPosition
        else if (target.cursorPosition !== typing)
            typing = -1
        touched = false
        let top = 0
        let bottom = target.height
        if (view) {
            const start = target.mapFromItem(view, 0, 0).y
            top = start - view.height
            bottom = start + 2 * view.height
        }
        // (Qt 6.12 makes [0] of an empty list a function returns.)
        waves.lines = Array.from(Spelling.lines(target.textDocument, typing, top, bottom))
    }

    anchors.fill: parent
    Component.onCompleted: {
        let owner = target.parent
        while (owner && !(owner instanceof Flickable))
            owner = owner.parent
        view = owner as Flickable
        check()
    }

    Timer {
        id: pause

        interval: Theme.searchDebounce
        onTriggered: spelling.check()
    }

    Connections {
        target: Spelling

        function onChecked(ticket: int) {
            if (ticket !== spelling.ticket)
                return
            spelling.ticket = 0
            Spelling.mark(spelling.target.textDocument, ticket)
            spelling.draw()
            if (spelling.again)
                spelling.check()
        }

        function onOutdated() {
            Spelling.forget(spelling.target.textDocument)
            spelling.check()
        }
    }

    Connections {
        target: spelling.target

        function onCursorPositionChanged() {
            Qt.callLater(spelling.draw)
        }
        function onWidthChanged() {
            Qt.callLater(spelling.draw)
        }
        function onContentHeightChanged() {
            Qt.callLater(spelling.draw)
        }
    }

    Connections {
        target: spelling.view

        function onContentYChanged() {
            Qt.callLater(spelling.draw)
        }
        function onHeightChanged() {
            Qt.callLater(spelling.draw)
        }
    }

    SpellingWaves {
        id: waves

        objectName: "spellingWaves"
        x: spelling.target.leftPadding
        y: spelling.target.topPadding + Theme.space2
    }
}
