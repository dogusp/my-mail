pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The words that were searched for, marked in a text that is read (DESIGN §3.16): bands in `selection`
// behind them. It is put under a read-only TextEdit (`target`) at the same place, so the text itself
// stays plain, selectable and untouched. `marks` are positions as the core gives them, `start+length`
// pairs in UTF-16 units ("4+6 20+6"); a match that runs over a line end has a band on each line.
Item {
    id: bands

    required property TextEdit target
    property string marks

    readonly property var pairs: {
        const found = []
        for (const pair of marks.split(" ")) {
            const [start, length] = pair.split("+").map(Number)
            if (start >= 0 && length > 0)
                found.push({ start: start, length: length })
        }
        return found
    }

    // Changes when the lines may have moved.
    property int layout: 0

    // The lines a match is on, each as a rectangle.
    function lines(start: int, length: int): var {
        const found = []
        const end = Math.min(start + length, target.length)
        for (let at = start; at < end; ++at) {
            const from = target.positionToRectangle(at)
            const to = target.positionToRectangle(at + 1)
            // The last letter of a line ends where the next line begins: it reaches to the line's end.
            const sameLine = Math.abs(to.y - from.y) < from.height / 2
            const left = sameLine ? Math.min(from.x, to.x) : from.x
            const right = sameLine ? Math.max(from.x, to.x)
                                   : Math.min(target.width, from.x + metrics.advanceWidth(target.getText(at, at + 1)))
            const last = found[found.length - 1]
            if (last && Math.abs(last.y - from.y) < from.height / 2) {
                last.x = Math.min(last.x, left)
                last.right = Math.max(last.right, right)
            } else {
                found.push({ x: left, right: right, y: from.y, height: from.height })
            }
        }
        return found
    }

    readonly property var rects: measured(layout)

    // `layout` is only there to have it measured again.
    function measured(layout: int): var {
        const all = []
        for (const pair of pairs)
            all.push(...lines(pair.start, pair.length))
        return all
    }

    // Not at once: measuring can lay the text out, and what changes then would have it measured again while it is.
    function again() {
        bands.layout += 1
    }

    Connections {
        target: bands.target

        function onContentSizeChanged() {
            Qt.callLater(bands.again)
        }
        function onWidthChanged() {
            Qt.callLater(bands.again)
        }
        function onTextChanged() {
            Qt.callLater(bands.again)
        }
    }

    FontMetrics {
        id: metrics

        font: bands.target.font
    }

    Repeater {
        model: bands.rects

        Rectangle {
            required property var modelData

            objectName: "markBand"
            x: modelData.x
            y: modelData.y
            width: modelData.right - modelData.x
            height: modelData.height
            color: Theme.selection
            border.width: Theme.contrast ? Theme.borderWidth : 0
            border.color: Theme.accent
        }
    }

    Accessible.ignored: true
}
