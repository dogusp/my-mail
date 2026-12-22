pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The reading pane (DESIGN §3.1): the toolbar, and under it the message or the conversation the list
// has selected, or what to do when there is none. The core's `Reading` says what is shown
// (ARCHITECTURE §9.5); this keeps only how far it is scrolled and where the keyboard is.
//
// Keys: the arrows, Page Up and Page Down, Space and Shift+Space, Home and End scroll from anywhere
// in the pane that does not use them itself; Tab walks the toolbar, the sender, and what follows;
// Esc goes back to the list. What takes the focus is brought on screen.
FocusScope {
    id: pane

    required property var reading
    required property var commands
    // The search whose words are marked in what is read; null where there is none.
    property var search: null
    // What was done with the message and can be changed over it (ARCHITECTURE §9.6); null where there is none.
    property var actions: null
    // What the main window teaches in the first days (ARCHITECTURE §9.13); null elsewhere.
    property var notices: null
    // Draws an HTML body (ARCHITECTURE §9.5).
    required property Component htmlView

    // Several messages are selected: this stands in the pane's place.
    property alias severalSlot: several.sourceComponent
    // A place for what a later milestone brings, empty until then: the reply written above the
    // message (M5), as high as it says it is.
    property alias replySlot: replySlot.sourceComponent
    readonly property alias reply: replySlot.item
    // How much of it can be seen at once.
    readonly property alias visibleHeight: scroller.height
    property alias menuSlot: bar.menuSlot
    readonly property alias toolbar: bar

    // Brings the reply on screen from its start.
    function showReply() {
        scroller.contentY = Math.max(0, Math.min(scroller.end, content.y + replySlot.y - Theme.space16))
    }

    // Esc: the focus goes back to the list.
    signal leaveRequested()
    // The toolbar's More menu, and the dates of its flag, are to open under this button.
    signal moreRequested(Item button, bool byKeyboard)
    signal datesRequested(Item button, bool byKeyboard)
    signal snoozeRequested(Item button, bool byKeyboard)
    // "Propose a new time" on the invitation of this row.
    signal proposeRequested(int row)

    readonly property bool hasMessage: bar.hasMessage && !hasSeveral
    readonly property bool hasSeveral: several.item !== null
    readonly property bool conversation: reading.state === "conversation"

    // Puts the keyboard on the message, where the arrows scroll at once (Enter in the list, F6).
    function focusReading(reason: int) {
        byKeyboard = reason === Qt.TabFocusReason || reason === Qt.BacktabFocusReason
                     || reason === Qt.ShortcutFocusReason
        if (hasMessage)
            scroller.forceActiveFocus(reason)
        else if (hasSeveral)
            several.item.nextItemInFocusChain(true).forceActiveFocus(reason)
        else if (bar.stop)
            bar.stop.forceActiveFocus(reason)
        else
            pane.forceActiveFocus(reason)
    }

    // Space and Shift+Space in the list read on here without leaving it: false at the end.
    function pageBy(pages: int): bool {
        return hasMessage && scroller.scrollBy(pages * scroller.page)
    }

    property var notes: actions?.notes ?? ({ junk: false, flag: "", snooze: "", categories: [] })

    ReadingToolbar {
        id: bar

        objectName: "readingToolbar"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        commands: pane.commands
        reading: pane.reading
        visible: !pane.hasSeveral
        onMoreRequested: (button, byKeyboard) => pane.moreRequested(button, byKeyboard)
        onDatesRequested: (button, byKeyboard) => pane.datesRequested(button, byKeyboard)
    }

    Loader {
        id: several

        objectName: "severalLoader"
        anchors.fill: parent
        focus: pane.hasSeveral
    }

    Loader {
        objectName: "nothingLoader"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: bar.bottom
        anchors.bottom: parent.bottom
        active: !pane.hasMessage && !pane.hasSeveral
        sourceComponent: ReadingNothing {
            objectName: "readingNothing"
            reading: pane.reading
            commands: pane.commands
            notices: pane.notices
            onShortcutsRequested: pane.commands.run("shortcuts")
        }
    }

    Flickable {
        id: scroller

        // A page keeps a line of the one before in sight.
        readonly property real line: Theme.textLgLine
        readonly property real page: Math.max(line, height - 2 * line)
        readonly property real end: Math.max(0, contentHeight - height)

        // --- A long conversation: only the folded messages near the screen are built. ---

        // Which screenful this is: it changes once for each screen that is scrolled.
        readonly property int screenful: height > 0 ? Math.floor(contentY / height) : 0

        onScreenfulChanged: build()
        onHeightChanged: build()

        // Builds what is less than a screen away, so that Tab always finds the next message, and the
        // last one for Shift+Tab from behind the pane. What is built stays: the keyboard may be on it.
        function build() {
            const from = (screenful - 1) * height
            const to = (screenful + 3) * height
            for (let at = 0; at < messages.count; ++at) {
                const message = messages.itemAt(at) as ReadingMessage
                if (!message || message.near)
                    continue
                const top = content.y + message.y
                message.near = (top < to && top + message.height > from) || at === messages.count - 1
            }
        }

        // --- Messages that come or go above what is being read leave it where it is. ---

        property Item held: null
        property real heldTop: 0

        function hold() {
            held = null
            for (let at = 0; at < messages.count; ++at) {
                const message = messages.itemAt(at)
                if (!message)
                    continue
                const top = content.y + message.y
                if (top >= contentY)
                    break
                held = message
                heldTop = top
            }
        }

        // The line in place of messages that was opened with the keyboard: it is on the first of them next.
        property int unfolded: -1

        function placed() {
            if (held) {
                const moved = content.y + held.y - heldTop
                held = null
                contentY = Math.max(0, Math.min(end, contentY + moved))
            }
            build()
            const first = unfolded >= 0 ? messages.itemAt(unfolded) as ReadingMessage : null
            if (first && !first.isMore) {
                unfolded = -1
                first.takeFocus()
            }
        }

        // The HTML pages higher than the window, which scroll in their own view as well.
        function tallPages(): var {
            const pages = []
            for (let at = 0; at < messages.count; ++at) {
                const page = (messages.itemAt(at) as ReadingMessage)?.pageView
                if (page?.scrolls)
                    pages.push(page)
            }
            return pages
        }

        // Whether anything moved. A tall page is brought to the pane's edge, read to its end, and then
        // left behind, so nothing of it is passed over.
        function scrollBy(distance: real): bool {
            const from = contentY
            const down = distance > 0
            let to = Math.max(0, Math.min(end, from + distance))
            const pages = tallPages()
            for (const page of down ? pages : pages.reverse()) {
                const top = page.mapToItem(contentItem, 0, 0).y
                const bottom = top + page.height
                if (down ? top <= from && bottom > from : bottom >= from + height && top < from + height) {
                    if (page.scrollPage(distance))
                        return true
                } else if (down ? top > from && top < to : bottom < from + height && bottom - height > to) {
                    to = down ? top : bottom - height
                    break
                }
            }
            contentY = to
            return contentY !== from
        }

        function scrollToEdge(down: bool) {
            for (const page of tallPages())
                page.scrollPage(down ? page.contentHeight : -page.contentHeight)
            contentY = down ? end : 0
        }

        // Something higher than the pane is being read already: it stays where it is.
        function reads(item: Item): bool {
            const top = item.mapToItem(contentItem, 0, 0).y
            return item.height > height && top < contentY + height && top + item.height > contentY
        }

        function show(item: Item) {
            const top = item.mapToItem(content, 0, 0).y
            const bottom = top + item.height
            const room = Theme.space20
            if (top < contentY + room || item.height > height)
                contentY = Math.max(0, Math.min(end, top - room))
            else if (bottom > contentY + height - room)
                contentY = Math.max(0, Math.min(end, bottom - height + room))
        }

        objectName: "readingScroller"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: bar.bottom
        anchors.bottom: parent.bottom
        visible: pane.hasMessage
        focus: true
        clip: true
        contentWidth: width
        contentHeight: content.implicitHeight + 2 * Theme.space20
        // The mouse selects text, the wheel and the scroll bar scroll; touch still flicks.
        acceptedButtons: Qt.NoButton
        boundsBehavior: Flickable.StopAtBounds
        // Shorter now (a message folded, a picture gone): never past its end.
        onEndChanged: if (contentY > end && !moving) contentY = end

        // The message itself is not a Tab stop (§4.3), so Qt would start Tab at the window's first
        // one: it goes on from here, or from the text that was clicked.
        function step(forward: bool) {
            pane.focusItem.nextItemInFocusChain(forward)
                .forceActiveFocus(forward ? Qt.TabFocusReason : Qt.BacktabFocusReason)
        }

        Keys.onTabPressed: (event) => {
            // Ctrl+Tab and Alt+Tab are not this.
            event.accepted = (event.modifiers & ~Qt.ShiftModifier) === Qt.NoModifier
            if (event.accepted)
                step(!(event.modifiers & Qt.ShiftModifier))
        }
        Keys.onBacktabPressed: step(false)

        T.ScrollBar.vertical: ScrollBar {
            objectName: "readingScrollBar"
        }

        Column {
            id: content

            x: Theme.space28
            y: Theme.space20
            width: scroller.width - 2 * Theme.space28
            spacing: Theme.space14
            onPositioningComplete: scroller.placed()

            ReadingSubject {
                objectName: "readingSubject"
                width: parent.width
                text: pane.reading.subject
                // Asked again whenever what is marked changes.
                marks: pane.search && pane.search.marking >= 0 ? pane.search.marksOf("subject", text) : ""
            }

            ActionsCategories {
                objectName: "messageCategories"
                visible: pane.notes.categories.length > 0
                width: parent.width
                categories: pane.notes.categories
                onRemoveRequested: (name) => pane.actions.removeCategory(name)
            }

            ActionsNote {
                objectName: "snoozeNote"
                visible: text.length > 0
                width: parent.width
                iconName: "snooze"
                text: pane.notes.snooze
                endText: "Unsnooze"
                onChangeRequested: (button, byKeyboard) => pane.snoozeRequested(button, byKeyboard)
                onEndRequested: pane.commands.run("unsnooze")
            }

            ActionsNote {
                objectName: "flagNote"
                visible: text.length > 0
                width: parent.width
                iconName: "flag"
                iconColor: Theme.warning
                text: pane.notes.flag
                endText: "Clear flag"
                onChangeRequested: (button, byKeyboard) => pane.datesRequested(button, byKeyboard)
                onEndRequested: pane.commands.run("toggle-flag")
            }

            ActionsJunkBar {
                objectName: "junkBar"
                visible: pane.notes.junk
                width: parent.width
                onNotJunkRequested: pane.commands.run("not-junk")
            }

            ConversationLine {
                objectName: "conversationCount"
                visible: pane.conversation
                width: parent.width
                text: pane.reading.countText
            }

            // It keeps its own keys and its own cursor in sight; the pane leaves both alone.
            Loader {
                id: replySlot

                objectName: "replySlot"
                visible: item !== null
                width: parent.width
            }

            Repeater {
                id: messages

                objectName: "readingMessages"
                model: pane.reading
                delegate: ReadingMessage {
                    width: content.width
                    reading: pane.reading
                    search: pane.search
                    card: pane.conversation
                    proposing: pane.commands.available.includes("propose-time")
                    htmlView: pane.htmlView
                    onProposeRequested: pane.proposeRequested(index)
                    onUnfoldMoreRequested: (byKeyboard) => {
                        scroller.unfolded = byKeyboard ? index : -1
                        pane.reading.showMore(index)
                    }
                }
            }

            ConversationMissing {
                objectName: "conversationMissing"
                width: parent.width
                text: pane.reading.missingText
            }
        }

        Accessible.role: Accessible.Document
        Accessible.name: pane.reading.subject
        Accessible.focusable: true
    }

    // The keyboard is on the message itself.
    FocusRing {
        objectName: "readingFocus"
        anchors.fill: scroller
        inside: true
        targetRadius: 0
        shown: scroller.activeFocus && pane.byKeyboard
    }

    // --- The keyboard ------------------------------------------------------------------------------

    // Whether the focus came to the message from the keyboard; a press of the mouse is not.
    property bool byKeyboard: false
    readonly property Item focusItem: Window.activeFocusItem

    onFocusItemChanged: {
        for (let at = focusItem; at; at = at.parent) {
            if (at === replySlot)
                return
            if (at === content && focusItem.objectName !== "bodyText" && !scroller.reads(focusItem)) {
                scroller.show(focusItem)
                return
            }
        }
    }

    Keys.onPressed: (event) => {
        if (replySlot.activeFocus)
            return
        if (event.key === Qt.Key_Escape && event.modifiers === Qt.NoModifier) {
            pane.leaveRequested()
            event.accepted = true
            return
        }
        const shift = event.modifiers === Qt.ShiftModifier
        if (!hasMessage || (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier
                            && !(shift && event.key === Qt.Key_Space)))
            return
        switch (event.key) {
        case Qt.Key_Up: scroller.scrollBy(-2 * scroller.line); break
        case Qt.Key_Down: scroller.scrollBy(2 * scroller.line); break
        case Qt.Key_PageUp: scroller.scrollBy(-scroller.page); break
        case Qt.Key_PageDown: scroller.scrollBy(scroller.page); break
        case Qt.Key_Space: scroller.scrollBy(shift ? -scroller.page : scroller.page); break
        case Qt.Key_Home: scroller.scrollToEdge(false); break
        case Qt.Key_End: scroller.scrollToEdge(true); break
        default: return
        }
        event.accepted = true
    }

    TapHandler {
        // A press on the message takes the keyboard there; what is under it still gets the press.
        target: scroller
        onPressedChanged: if (pressed) pane.byKeyboard = false
        onTapped: if (pane.hasMessage && !pane.activeFocus) scroller.forceActiveFocus(Qt.MouseFocusReason)
    }

    Connections {
        target: pane.reading

        function onRowsAboutToBeInserted() {
            scroller.hold()
        }

        function onRowsAboutToBeRemoved() {
            scroller.hold()
        }

        // Another message starts at its top; a row of this one comes on screen.
        function onRevealRequested(row: int) {
            if (row < 0) {
                scroller.held = null
                scroller.unfolded = -1
                scroller.contentY = 0
                return
            }
            const item = messages.itemAt(row)
            if (item)
                scroller.show(item)
        }

        function onAnnouncement(text: string) {
            pane.Accessible.announce(text)
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Message"
}
