pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A plain-text body (DESIGN §3.1): 15 `textSoft` at line height 1.6, at most 600 wide, quoted lines
// indented behind 2 px `borderStrong` bars in `muted`, links in `link` and underlined. It is one
// text, so it is selected and copied as one; nothing in it is markup. The core found the quotes and
// the links (positions in the text); `BodyText` (C++, ARCHITECTURE §9.5) gives them their look.
Item {
    id: body

    required property string bodyText
    required property var quotes
    required property var links
    property real zoom: 1
    // The words that were searched for, as MarkBands takes them.
    property string marks

    signal linkActivated(string url)
    // The link under the pointer or the keyboard; empty when there is none any more.
    signal linkPointed(string url)

    readonly property real quoteStep: Theme.quoteBarWidth + Theme.space10
    readonly property real lineHeight: Math.round(Theme.textLgLine * zoom)
    property string pointedUrl

    onPointedUrlChanged: linkPointed(pointedUrl)
    Component.onDestruction: if (pointedUrl.length > 0) linkPointed("")

    implicitHeight: content.implicitHeight

    // Positions and depths, three numbers each, as BodyText takes them.
    function quoteRanges(): list<int> {
        const ranges = []
        for (let at = 0; at < quoteBars.count; ++at) {
            const quote = quoteBars.itemAt(at) as QuoteBar
            if (quote)
                ranges.push(quote.start, quote.length, quote.depth)
        }
        return ranges
    }

    function linkRanges(): list<int> {
        const ranges = []
        for (let at = 0; at < linkItems.count; ++at) {
            const link = linkItems.itemAt(at) as TextLink
            if (link)
                ranges.push(link.start, link.length)
        }
        return ranges
    }

    function applyStyle() {
        BodyText.style(content.textDocument, lineHeight, quoteStep, Theme.muted, Theme.link,
                       quoteRanges(), linkRanges())
        geometry += 1
        bands.layout += 1
    }

    // Where the character at `position` is.
    function place(position: int): rect {
        return geometry < 0 ? Qt.rect(0, 0, 0, 0) : content.positionToRectangle(Math.min(position, content.length))
    }

    // Changes whenever the lines may have moved, so what is placed over them is placed again.
    property int geometry: 0
    // Everything the look depends on: any change of it styles the text again, once.
    readonly property var styleInputs: [bodyText, lineHeight, Theme.muted, Theme.link,
                                        quoteBars.count, linkItems.count]

    onStyleInputsChanged: styling.restart()
    Component.onCompleted: applyStyle()

    // Once for all the changes of one moment, and never after the text is gone.
    Timer {
        id: styling

        interval: 0
        onTriggered: body.applyStyle()
    }
    Timer {
        id: placing

        interval: 0
        onTriggered: body.geometry += 1
    }

    function linkAt(x: real, y: real): TextLink {
        const position = content.positionAt(x, y)
        const line = content.positionToRectangle(position)
        // positionAt answers with the nearest character, however far away it is.
        if (y < line.y || y > line.y + line.height || Math.abs(x - line.x) > line.height)
            return null
        for (let at = 0; at < linkItems.count; ++at) {
            const link = linkItems.itemAt(at) as TextLink
            if (link && position >= link.start && position <= link.start + link.length)
                return link
        }
        return null
    }

    component QuoteBar: Repeater {
        id: bars

        required property int start
        required property int length
        required property int depth
        readonly property rect first: {
            return body.place(start)
        }
        readonly property rect last: {
            return body.place(start + length)
        }

        model: depth
        delegate: Rectangle {
            required property int index

            objectName: "quoteBar"
            x: index * body.quoteStep
            y: bars.first.y
            width: Theme.quoteBarWidth
            height: bars.last.y + bars.last.height - bars.first.y
            color: Theme.borderStrong
        }
    }

    component TextLink: Item {
        id: link

        required property int start
        required property int length
        required property string url
        readonly property rect from: {
            return body.place(start)
        }
        readonly property rect to: {
            return body.place(start + length)
        }
        readonly property bool wraps: to.y > from.y

        objectName: "textLink"
        x: wraps ? 0 : from.x
        y: from.y
        width: wraps ? content.width : to.x - from.x
        height: to.y + to.height - from.y
        activeFocusOnTab: true
        onActiveFocusChanged: body.pointedUrl = activeFocus ? url : ""

        FocusRing {
            shown: link.activeFocus
            targetRadius: Theme.radiusSmall
        }

        Keys.onReturnPressed: body.linkActivated(url)
        Keys.onEnterPressed: body.linkActivated(url)

        Accessible.role: Accessible.Link
        Accessible.name: body.bodyText.substring(start, start + length)
        Accessible.description: url
        Accessible.focusable: true
        Accessible.onPressAction: body.linkActivated(url)
    }

    Repeater {
        id: quoteBars

        model: body.quotes
        delegate: QuoteBar {}
    }

    MarkBands {
        id: bands

        target: content
        marks: body.marks
    }

    TextEdit {
        id: content

        objectName: "bodyText"
        width: Math.min(parent.width, Math.round(Theme.bodyMaxWidth * Theme.textScale * Math.max(1, body.zoom)))
        text: body.bodyText
        textFormat: Text.PlainText
        readOnly: true
        selectByMouse: true
        activeFocusOnPress: true
        wrapMode: TextEdit.Wrap
        color: Theme.textSoft
        selectionColor: Theme.textMarked
        selectedTextColor: Theme.textMarkedOn
        font.family: Theme.fontFamily
        font.pixelSize: Math.round(Theme.textLg * body.zoom)
        onWidthChanged: placing.restart()
        onContentHeightChanged: placing.restart()

        HoverHandler {
            id: hover

            cursorShape: body.pointedUrl.length > 0 ? Qt.PointingHandCursor : Qt.IBeamCursor
            onPointChanged: {
                const link = hovered ? body.linkAt(point.position.x, point.position.y) : null
                body.pointedUrl = link ? link.url : ""
            }
            onHoveredChanged: if (!hovered) body.pointedUrl = ""
        }

        TapHandler {
            acceptedButtons: Qt.LeftButton
            onTapped: (eventPoint) => {
                const link = content.selectedText.length === 0
                    ? body.linkAt(eventPoint.position.x, eventPoint.position.y) : null
                if (link)
                    body.linkActivated(link.url)
            }
        }

        Accessible.role: Accessible.StaticText
        Accessible.name: body.bodyText
    }

    // Over the text, so that Tab and screen readers find the links; the pointer goes through to it.
    Repeater {
        id: linkItems

        model: body.links
        delegate: TextLink {}
    }
}
