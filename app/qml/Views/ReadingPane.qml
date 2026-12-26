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

    // Of its two lower corners, where they are the window's own.
    property real cornerRadius: 0

    // In the list's place: what the arrow back says, and the name of what one goes back to; empty where the
    // list stands beside it.
    property string backText
    property string placeName

    // Several messages are selected: this stands in the pane's place.
    property alias severalSlot: several.sourceComponent
    // A place for what a later milestone brings, empty until then: the reply written above the
    // message (M5), as high as it says it is.
    property alias replySlot: replyPlace.sourceComponent
    readonly property alias reply: replyPlace.item
    // How much of it can be seen at once.
    readonly property alias visibleHeight: scroller.height
    property alias menuSlot: bar.menuSlot
    readonly property alias toolbar: bar

    // Brings the reply on screen from its start.
    function showReply() {
        scroller.contentY = Math.max(0, Math.min(scroller.end, content.y + replyPlace.y - Theme.space16))
    }

    // Esc: the focus goes back to the list.
    signal leaveRequested()
    // The toolbar's More menu, and the dates of its flag, are to open under this button.
    signal moreRequested(Item button, bool byKeyboard)
    signal datesRequested(Item button, bool byKeyboard)
    signal snoozeRequested(Item button, bool byKeyboard)
    // "Propose a new time" on the invitation of this row.
    // Whether somebody's name opens the small card (DESIGN §3.38): the window has one to show. `asker` gets the keyboard back.
    property bool opensPeople: false
    signal personRequested(int row, string address, string name, Item place, Item asker, bool byKeyboard)
    signal proposeRequested(int row, Item button, bool byKeyboard)

    readonly property bool hasMessage: bar.hasMessage && !hasSeveral
    readonly property bool hasSeveral: several.item !== null
    readonly property bool conversation: reading.state === "conversation"

    // Puts the keyboard on the message, where the arrows scroll at once (Enter in the list, F6).
    function focusReading(reason: int) {
        byKeyboard = reason === Qt.TabFocusReason || reason === Qt.BacktabFocusReason
                     || reason === Qt.ShortcutFocusReason
        opening = null
        if (hasMessage)
            scroller.stop.forceActiveFocus(reason)
        else if (hasSeveral)
            focusSeveral(reason)
        else if (bar.stop)
            bar.stop.forceActiveFocus(reason)
        else
            pane.forceActiveFocus(reason)
        if (!hasMessage && !hasSeveral) {
            opening = Window.activeFocusItem
            openingReason = reason
        }
    }

    // The first button acts on all that are chosen: the second press of a quick pair does not.
    function focusSeveral(reason: int) {
        const first = (several.item as Item).nextItemInFocusChain(true)
        const button = first as Button
        if (button)
            button.takeKeys(reason)
        else
            first.forceActiveFocus(reason)
    }

    // A message that was just opened is still being read: what has the keyboard until it is here. It goes on
    // to the message then, unless it was taken elsewhere meanwhile.
    property Item opening: null
    property int openingReason: Qt.OtherFocusReason

    onHasMessageChanged: {
        if (hasMessage && opening?.activeFocus)
            focusReading(openingReason)
        opening = null
    }

    // Space and Shift+Space in the list read on here without leaving it: false at the end.
    function pageBy(pages: int): bool {
        return hasMessage && scroller.scrollBy(pages * scroller.page)
    }

    // The panel of a mark (DESIGN §3.39) or a question about an answer (§3.40) has the keys.
    readonly property bool engaged: protectionPanel.engaged || answerQuestion.engaged

    // An answer to an invitation would go readable to somebody the user always encrypts to. Closing it in any way but its button sends
    // nothing.
    ConfirmDialog {
        id: answerQuestion

        property bool answered: false

        objectName: "answerQuestion"
        title: "Send this without encryption?"
        actionText: "Send anyway"
        cancelText: "Don't send"
        rest: Theme.questionRest
        onConfirmed: {
            answered = true
            pane.reading.settleAnswer(true)
        }
        // `confirmed` comes after it has begun to close, so this waits until it has.
        onClosed: {
            if (!answered)
                pane.reading.settleAnswer(false)
            // Another question may stand here by now.
            if (visible)
                return
            for (let at = 0; at < messages.count; ++at)
                (messages.itemAt(at) as ReadingMessage)?.takeKeyboardBack()
        }
    }
    Connections {
        target: pane.reading

        function onAnswerAsked(words: string) {
            answerQuestion.answered = false
            answerQuestion.message = words
            answerQuestion.begin()
            // The one before may still be fading away, and is opened again then.
            const wasThere = answerQuestion.visible
            answerQuestion.openFromKeyboard()
            if (wasThere)
                answerQuestion.takeFocus()
        }
    }

    ProtectionPanel {
        id: protectionPanel

        // The message it is about.
        property ReadingMessage message: null

        objectName: "protectionPanel"
        protection: message?.protection ?? ({})
        onMessageChanged: if (!message) close()
        onProtectionChanged: if (visible && (protection.marks ?? []).length === 0) close()
        onChosen: (action) => {
            const about = message
            if (action !== "look-up")
                close()
            about?.actOnProtection("", action, openedFromKeyboard)
        }
    }

    function explainProtection(message: ReadingMessage, mark: Item, byKeyboard: bool) {
        protectionPanel.message = message
        protectionPanel.openUnder(mark, byKeyboard)
    }

    property var notes: actions?.notes ?? ({ junk: false, flag: "", snooze: "", labels: false, categories: [] })

    Rectangle {
        objectName: "readingGround"
        anchors.fill: parent
        color: Theme.pane
        bottomLeftRadius: pane.cornerRadius
        bottomRightRadius: pane.cornerRadius
    }

    ReadingToolbar {
        id: bar

        objectName: "readingToolbar"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        commands: pane.commands
        reading: pane.reading
        backText: pane.backText
        placeName: pane.placeName
        visible: !pane.hasSeveral
        onBackRequested: pane.leaveRequested()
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

        // The view of an HTML message is a process with everything it shows, so there are only those on
        // screen and some of the nearest: `viewsAhead`, less than a screen away. They go when they are
        // two screens away, or when nearer ones take their place; one with the keyboard or a selection
        // stays. It is looked at with every quarter of a screen.
        readonly property int viewsAhead: 4
        readonly property int quarter: height > 0 ? Math.floor(4 * contentY / height) : 0
        // A view that went has left room for the pictures of one that had to do without.
        property bool roomLeft: false
        // Its pictures were asked for: the other messages wait until it has them.
        property ReadingMessage favoured: null

        onQuarterChanged: buildViews()

        function buildViews() {
            const pages = []
            for (let at = 0; at < messages.count; ++at) {
                const message = messages.itemAt(at) as ReadingMessage
                if (!message?.hasPage)
                    continue
                const top = content.y + message.y
                pages.push({ message: message,
                             away: Math.max(0, top - contentY - height, contentY - top - message.height) })
            }
            pages.sort((one, other) => one.away - other.away)
            const starved = pages.filter((page) => page.away === 0 && page.message.pageView?.starved)
            let ahead = 0
            const live = pages.filter((page) => {
                if (page.message.pageView?.inUse)
                    return true
                if (favoured)
                    return page.message === favoured
                if (page.away === 0)
                    return true
                // What is on screen gets the room first.
                return starved.length === 0 && page.away < (page.message.live ? 2 : 1) * height
                    && ++ahead <= viewsAhead
            })
            for (const page of pages) {
                if (page.message.live && !live.includes(page)) {
                    page.message.live = false
                    roomLeft = true
                }
            }
            if (roomLeft && starved.length > 0)
                feeding.restart()
            for (const page of live)
                page.message.live = true
        }

        // Once for all the views that go while it is scrolled: each time the page is loaded again.
        Timer {
            id: feeding

            interval: 100
            onTriggered: {
                if (scroller.favoured)
                    return
                scroller.roomLeft = false
                for (let at = 0; at < messages.count; ++at) {
                    const message = messages.itemAt(at) as ReadingMessage
                    const top = message ? content.y + message.y : 0
                    if (message?.starved && top < scroller.contentY + scroller.height
                            && top + message.height > scroller.contentY)
                        message.pageView.feed(false)
                }
            }
        }

        // The others give up their room for the pictures of this one, and come back when it is drawn.
        function favour(message: ReadingMessage) {
            favoured = message
            buildViews()
            roomLeft = false
            message.pageView?.feed(true)
            if (!message.isDrawing)
                favoured = null
            Qt.callLater(buildViews)
        }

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

        // While the messages are being placed it can move as well (it is rounded): what is held stays.
        onContentYChanged: if (!held || content.y + held.y === heldTop) hold()

        // The message at the top edge; while that is not drawn yet it grows upwards, and the one after it
        // is held.
        function hold() {
            let item = null
            let next = null
            for (let at = 0; at < messages.count && !next; ++at) {
                const message = messages.itemAt(at) as ReadingMessage
                if (message && content.y + message.y < contentY)
                    item = message
                else if (message)
                    next = message
            }
            // Drawn, but what is under it has not made way yet.
            const growing = item && next
                && (item.waiting || Math.abs(next.y - item.y - item.height - content.spacing) > 1)
            if (growing && content.y + next.y < contentY + height)
                item = next
            heldTop = item ? content.y + item.y : 0
            held = item
        }

        // The line in place of messages that was opened with the keyboard: it is on the first of them next.
        property int unfolded: -1

        // Where the last message ended when it was gone to: while the pages there are drawn it stays at the
        // end, until it is scrolled away.
        property real atEnd: -1

        function placed() {
            if (atEnd >= 0 && Math.abs(contentY - atEnd) <= 1) {
                contentY = end
                atEnd = end
            } else if (held) {
                const moved = content.y + held.y - heldTop
                held = null
                contentY = Math.max(0, Math.min(end, contentY + moved))
                atEnd = -1
            }
            build()
            buildViews()
            hold()
            const first = unfolded >= 0 ? messages.itemAt(unfolded) as ReadingMessage : null
            if (first && !first.isMore) {
                unfolded = -1
                // It went with the line, unless it was taken elsewhere meanwhile.
                if (pane.activeFocus && !replyPlace.activeFocus)
                    first.takeFocus()
            }
        }

        // The keyboard goes to another message: false when there is none.
        function goTo(row: int): bool {
            const next = messages.itemAt(row) as ReadingMessage
            next?.takeFocus()
            return next !== null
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
            atEnd = down ? contentY : -1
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

        // Where the keyboard is when it is on the message: on its text for a screen reader while one runs.
        readonly property Item stop: aloud.item as Item ?? scroller

        readonly property point nowhere: Qt.point(-1, 0)
        property point awaited: nowhere

        function followAwaited() {
            if (awaited.x >= 0)
                follow(awaited.x, awaited.y)
        }

        // What the screen reader says is on screen, about: a row is as far along as its text is.
        function follow(row: int, part: real) {
            const message = messages.itemAt(row) as ReadingMessage
            // A message that is not laid out yet has no such place: it is gone to when it is.
            awaited = message?.isUnmeasured ? Qt.point(row, part) : nowhere
            if (!message)
                return
            const page = message.pageView
            const inner = page?.scrolls ? page.contentHeight - page.height : 0
            let to = content.y + message.y + part * (message.height + inner)
            if (inner > 0) {
                const top = page.mapToItem(contentItem, 0, 0).y
                const within = Math.max(0, Math.min(inner, to - top - height / 2))
                page.scrollTo(within)
                to -= within
            }
            if (to < contentY + line || to > contentY + height - 2 * line)
                contentY = Math.max(0, Math.min(end, to - Theme.space20))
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
            // The text for a screen reader is behind the whole message, and stands for the pane.
            const from = pane.focusItem === aloud.item ? scroller : pane.focusItem
            from.nextItemInFocusChain(forward)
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

        // A button that went ("Clear flag", "Show once") leaves the keyboard to the message, where `Space` reads on. The reply looks
        // after its own.
        KeyboardKeeper {
            place: content
            nearby: false
            onLeft: (reason) => {
                if (!replyPlace.activeFocus)
                    pane.focusReading(reason)
            }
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

            NoticeBar {
                objectName: "fileNotice"
                visible: message.length > 0
                width: parent.width
                iconName: "file"
                iconColor: Theme.textSoft
                message: pane.reading.fileText
            }

            ActionsCategories {
                objectName: "messageCategories"
                visible: pane.notes.categories.length > 0 || pane.notes.labels
                width: parent.width
                categories: pane.notes.categories
                labels: pane.notes.labels
                onAddRequested: pane.commands.run("categories")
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
                orderText: pane.reading.orderText
                onOrderRequested: pane.reading.turnRound()
            }

            // It keeps its own keys and its own cursor in sight; the pane leaves both alone.
            Loader {
                id: replyPlace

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
                    htmlView: pane.htmlView
                    gap: content.spacing
                    onHasPageChanged: {
                        if (!hasPage)
                            scroller.roomLeft = true
                        Qt.callLater(scroller.buildViews)
                    }
                    onStarvedChanged: Qt.callLater(scroller.buildViews)
                    onIsDrawingChanged: {
                        if (!isDrawing && scroller.favoured === this) {
                            scroller.favoured = null
                            Qt.callLater(scroller.buildViews)
                        }
                    }
                    onIsUnmeasuredChanged: {
                        if (!isUnmeasured && scroller.awaited.x === index)
                            Qt.callLater(scroller.followAwaited)
                    }
                    openMark: protectionPanel.visible && protectionPanel.message === this ? protectionPanel.parent : null
                    onProtectionRequested: (mark, byKeyboard) => pane.explainProtection(this, mark, byKeyboard)
                    onLackingPicturesRequested: scroller.favour(this)
                    onProposeRequested: (button, byKeyboard) => pane.proposeRequested(index, button, byKeyboard)
                    opensPeople: pane.opensPeople
                    onPersonRequested: (address, name, place, asker, byKeyboard) =>
                        pane.personRequested(index, address, name, place, asker, byKeyboard)
                    // Up and Down go through the lines; in a message that is open they scroll.
                    Keys.onPressed: (event) => event.accepted = !open && event.modifiers === Qt.NoModifier
                        && (event.key === Qt.Key_Up && scroller.goTo(index - 1)
                            || event.key === Qt.Key_Down && scroller.goTo(index + 1))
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

        // The last thing in it, so that reading on ends with it and nothing is read twice.
        Loader {
            id: aloud

            // Another object: a screen reader reads what the keyboard comes to.
            function begin() {
                active = false
                active = Qt.binding(() => pane.reading.readAloud && pane.hasMessage)
            }

            // It takes the keyboard from the pane when it comes, and leaves it there when it goes.
            onItemChanged: {
                const item = this.item as Item
                if (item ? scroller.activeFocus : activeFocus)
                    (item ?? scroller).forceActiveFocus(Qt.OtherFocusReason)
            }

            objectName: "aloudLoader"
            y: scroller.contentY
            width: content.width
            active: pane.reading.readAloud && pane.hasMessage
            sourceComponent: ReadingAloud {
                reading: pane.reading
                keyItems: [scroller, pane]
                onPlaced: (row, part) => scroller.follow(row, part)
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
        shown: (scroller.activeFocus || aloud.activeFocus) && pane.byKeyboard
    }

    // --- The keyboard ------------------------------------------------------------------------------

    // Whether the focus came to the message from the keyboard; a press of the mouse is not.
    property bool byKeyboard: false
    readonly property Item focusItem: Window.activeFocusItem

    onFocusItemChanged: {
        for (let at = focusItem; at; at = at.parent) {
            if (at === replyPlace)
                return
            if (at === content && focusItem.objectName !== "bodyText" && !scroller.reads(focusItem)) {
                scroller.show(focusItem)
                return
            }
        }
    }

    Keys.onPressed: (event) => {
        if (replyPlace.activeFocus)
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
        onTapped: if (pane.hasMessage && !pane.activeFocus) scroller.stop.forceActiveFocus(Qt.MouseFocusReason)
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
                scroller.atEnd = -1
                scroller.unfolded = -1
                scroller.awaited = scroller.nowhere
                scroller.contentY = 0
                return
            }
            const item = messages.itemAt(row)
            if (item)
                scroller.show(item)
        }

        function onAloudAnew() {
            aloud.begin()
        }

        function onAnnouncement(text: string) {
            pane.Accessible.announce(text)
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Message"
}
