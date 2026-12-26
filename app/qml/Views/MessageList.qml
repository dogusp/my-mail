pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import MyMail

// The message list pane (DESIGN §3.1, §3.6, §3.7): the title row, the needs-sign-in bar, Focused
// and Other, the filter chips, then the rows, the first load or what an empty list says.
//
// The rows are the core's `Messages` model (ARCHITECTURE §9.3): it has a row for every message
// and reads only those near the ones shown (`showRows`); the others are placeholders. What is
// selected, sorted, filtered or expanded is the core's; this view reports keys and clicks, and
// keeps the scroll position: rows that come or go above never move what is on screen.
//
// Keys (§4.1): Up/Down, Page Up/Page Down, Home/End move; Right opens a conversation (then goes
// to its first message), Left closes it (from a message inside, it goes to the conversation).
FocusScope {
    id: pane

    required property var messages
    required property var mainView
    required property var commands
    required property var signIn
    // What is selected and what can be done with it (ARCHITECTURE §9.6).
    required property var actions
    // The selected messages are being dragged.
    property bool dragging: false
    // What the main window reminds of (ARCHITECTURE §9.13); null where nothing does.
    property var notices: null
    // The arrows are on "Show 29 more", under the current row.
    property bool onMore: false


    readonly property list<string> filters: ["all", "unread", "flagged", "to-me", "has-files"]
    readonly property bool windowActive: Window.active

    // Asks for the sign-in card in a dialog; the sign-in itself has been started.
    signal signInRequested()
    // The servers of the account; the card opens by itself.
    signal serversRequested(string accountId)
    // "Show me how" for links to addresses.
    signal mailLinkHelpRequested()

    // Enter: the keyboard goes to the selected message.
    signal readRequested()
    // A click opened the message of a row, here in the window.
    signal rowClicked(point at)
    // Space and Shift+Space read on in it, without leaving the list.
    signal pageRequested(int pages)
    // The menu of the selected messages: at a point of `item`, or under it.
    signal menuRequested(Item item, var at, bool byKeyboard)
    // They are dragged: where the pointer is, in the window's own coordinates.
    signal dragStarted(point at)
    signal dragMoved(point at)
    signal dragEnded()

    // The keyboard is on the filters only until the first rows come; choosing one or going
    // elsewhere ends it.
    property bool awaitingRows: false
    property int awaitingReason: Qt.OtherFocusReason

    // Settings and the other popups give the keyboard back to the pane itself while the list they took it from is
    // not shown (a mailbox that loads). Nothing on the pane takes keys, so it goes on to what is there.
    readonly property bool restsOnPane: Window.activeFocusItem === pane
    onRestsOnPaneChanged: if (restsOnPane) Qt.callLater(pane.passKeysOn)

    function passKeysOn() {
        // Meanwhile it may have gone elsewhere, or the pane is being put away: a Loader hides it first, and its
        // functions are gone.
        if (pane.visible && pane.restsOnPane)
            pane.focusList(Qt.OtherFocusReason)
    }

    // Gives the list the keyboard focus, or what stands in its place.
    function focusList(reason: int) {
        if (listControl.visible) {
            listControl.forceActiveFocus(reason)
            return
        }
        chips.forceActiveFocus(reason)
        awaitingReason = reason
        awaitingRows = messages.state === "loading"
    }

    // Another row is gone to: with `extend` it and all up to it are selected.
    function select(row: int, extend: bool) {
        const target = Math.max(0, Math.min(rows.count - 1, row))
        if (rows.count === 0)
            return
        if (extend) {
            pane.actions.extendTo(target)
            rows.reveal(target)
            return
        }
        pane.messages.selectRow(target)
        rows.reveal(target)
    }

    // Brings the rest of the conversation that ends in this row. The keys stay on the row.
    function showMore(row: int) {
        pane.onMore = false
        pane.messages.showMore(row)
    }

    // The menu is about what is selected: a click on another row selects that one first.
    function openMenu(row: int, item: Item, at: var, byKeyboard: bool) {
        const shown = rows.itemAtIndex(row) as MessageRow
        if (!shown || !shown.loaded)
            return
        if (!shown.filled)
            pane.takeRow(row)
        pane.menuRequested(item, at, byKeyboard)
    }

    // This row alone is meant now.
    function takeRow(row: int) {
        if (pane.actions.selecting)
            pane.actions.clearSelection()
        pane.messages.selectRow(row)
    }

    // The list has the keys, without a ring: the pointer brought them.
    function takeKeys() {
        listControl.forceActiveFocus(Qt.MouseFocusReason)
        // Already focused, the control keeps its old reason.
        listControl.focusReason = Qt.MouseFocusReason
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.pane
    }

    // What is said over the list goes once it is answered, and Focused and Other with the folder.
    KeyboardKeeper {
        place: signInBar
        nearby: false
        onLeft: (reason) => pane.focusList(reason)
    }
    KeyboardKeeper {
        place: noticesPlace
        onLeft: (reason) => pane.focusList(reason)
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        // --- Title row ---------------------------------------------------------------------
        Item {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.space18
            Layout.rightMargin: Theme.space12
            Layout.topMargin: Theme.space12
            Layout.bottomMargin: Theme.space8
            implicitHeight: Math.max(Theme.control, listTitle.implicitHeight)

            Label {
                id: listTitle

                objectName: "listTitle"
                // The folder's name comes first; its account takes what is left.
                width: Math.min(implicitWidth, buttons.x - Theme.space8)
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Title
                horizontalAlignment: Text.AlignLeft
                text: pane.messages.title
                elide: Text.ElideRight
                Accessible.role: Accessible.Heading
            }

            Label {
                objectName: "listAccount"
                anchors.left: listTitle.right
                anchors.leftMargin: Theme.space8
                anchors.baseline: listTitle.baseline
                width: Math.max(0, Math.min(implicitWidth, buttons.x - Theme.space8 - x))
                textStyle: Label.Md
                tone: Label.Muted
                horizontalAlignment: Text.AlignLeft
                text: pane.messages.account
                elide: Text.ElideRight
            }

            Row {
                id: buttons

                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                spacing: Theme.space8

                IconButton {
                    objectName: "selectMessages"
                    iconName: "select"
                    text: "Select messages"
                    enabled: pane.commands.available.includes("select-messages")
                    onClicked: pane.commands.run("select-messages")
                }

                IconButton {
                    id: optionsButton

                    objectName: "sortAndView"
                    iconName: "sort"
                    text: "Sort and view"
                    onClicked: {
                        if (visualFocus)
                            optionsMenu.openFromKeyboard()
                        else
                            optionsMenu.open()
                    }

                    ListOptionsMenu {
                        id: optionsMenu

                        objectName: "listOptions"
                        // Under the button, right edges aligned (§3.10).
                        x: parent ? parent.width - width : 0
                        y: parent ? parent.height + Theme.space4 : 0
                        messages: pane.messages
                        mainView: pane.mainView
                    }
                }
            }
        }

        // --- The account needs signing in again ----------------------------------------------
        Rectangle {
            id: signInBar

            objectName: "signInBar"
            visible: pane.messages.signInText.length > 0
            Layout.fillWidth: true
            Layout.leftMargin: Theme.space12
            Layout.rightMargin: Theme.space12
            Layout.bottomMargin: Theme.space10
            implicitHeight: Math.max(signInButton.implicitHeight, signInText.implicitHeight) + 2 * Theme.space4
            radius: Theme.radiusControl
            color: Theme.selectionInactive

            Icon {
                id: signInIcon

                x: Theme.space12
                anchors.verticalCenter: parent.verticalCenter
                glyph: "warning"
                size: Theme.iconRow
                color: Theme.warning
            }

            Label {
                id: signInText

                objectName: "signInText"
                anchors.left: signInIcon.right
                anchors.leftMargin: Theme.space10
                anchors.right: signInButton.visible ? signInButton.left : parent.right
                anchors.rightMargin: Theme.space10
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Md
                tone: Label.Soft
                wrapMode: Text.Wrap
                text: pane.messages.signInText
            }

            Button {
                id: signInButton

                objectName: "signInButton"
                anchors.right: parent.right
                anchors.rightMargin: Theme.space4
                anchors.verticalCenter: parent.verticalCenter
                size: Button.Compact
                readonly property bool forServers: pane.messages.serversAccount.length > 0
                visible: forServers || pane.messages.signInAccount.length > 0
                text: forServers ? "Server settings"
                    : AddAccount.signInWord(pane.messages.signInAccount) === "Enter password" ? "Enter password" : "Sign in"
                onClicked: {
                    if (forServers) {
                        pane.serversRequested(pane.messages.serversAccount)
                        return
                    }
                    pane.signIn.signInAgain(pane.messages.signInAccount)
                    pane.signInRequested()
                }
            }

            Accessible.role: Accessible.StatusBar
            Accessible.name: pane.messages.signInText
        }

        // --- The keyring, automatic replies, keys, and links to addresses (DESIGN §3.23, §3.48) ---
        Loader {
            id: noticesPlace

            objectName: "listNotices"
            active: pane.notices !== null
            visible: (item as ListNotices)?.speaks ?? false
            Layout.fillWidth: true
            Layout.leftMargin: Theme.space12
            Layout.rightMargin: Theme.space12
            Layout.bottomMargin: Theme.space10
            sourceComponent: ListNotices {
                notices: pane.notices
                onMailLinkHelpRequested: pane.mailLinkHelpRequested()
            }
        }

        // --- Focused and Other -----------------------------------------------------------------
        TabGroup {
            id: tabs

            objectName: "focusTabs"
            visible: pane.messages.focus.length > 0
            Layout.fillWidth: true
            Layout.bottomMargin: Theme.space10
            labels: ["Focused", pane.messages.otherLabel]
            currentIndex: pane.messages.focus === "other" ? 1 : 0
            onChosen: (index) => pane.messages.setFocus(index === 1 ? "other" : "focused")
            Accessible.name: "Focused and Other"
        }

        // --- Filters ---------------------------------------------------------------------------
        ChipGroup {
            id: chips

            objectName: "filterChips"
            visible: !pane.actions.selecting
            Layout.fillWidth: true
            Layout.leftMargin: Theme.space18
            Layout.rightMargin: Theme.space18
            Layout.bottomMargin: Theme.space10
            labels: ["All", "Unread", "Flagged", "To me", "Has files"]
            currentIndex: pane.filters.indexOf(pane.messages.filter)
            onChosen: (index) => {
                pane.awaitingRows = false
                inPlace = false
                pane.messages.setFilter(pane.filters[index])
            }
            // They have the keyboard only because the rows went.
            property bool inPlace: false
            onActiveFocusChanged: {
                // The window losing the keyboard is not the user going elsewhere.
                if (!activeFocus && pane.windowActive) {
                    pane.awaitingRows = false
                    inPlace = false
                }
            }
            Accessible.name: "Show"
        }

        // --- Several messages, in place of the filters -------------------------------------------
        ActionsSelectionBar {
            objectName: "selectionBar"
            visible: pane.actions.selecting
            Layout.fillWidth: true
            actions: pane.actions
            // Gone with the selection: the keys go on in the list.
            onVisibleChanged: if (!visible && activeFocus) pane.focusList(Qt.OtherFocusReason)
        }

        // --- Rows, first load, or empty -----------------------------------------------------------
        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            Column {
                objectName: "firstLoad"
                anchors.left: parent.left
                anchors.right: parent.right
                visible: pane.messages.state === "loading"
                clip: true
                height: parent.height

                Repeater {
                    model: 6

                    Item {
                        id: ghostRow

                        readonly property bool avatarShown: Theme.messageRowAvatar > 0
                        readonly property real lead: Theme.space18
                                                     + (avatarShown ? Theme.avatarSm + Theme.space10 : 0)
                        readonly property real space: width - lead - Theme.space18

                        width: parent.width
                        height: avatarShown ? Theme.placeholderRowHeight : Theme.messageRowHeight

                        Rectangle {
                            visible: ghostRow.avatarShown
                            x: Theme.space18
                            y: Theme.messageRowPadding
                            width: Theme.avatarSm
                            height: Theme.avatarSm
                            radius: width / 2
                            color: Theme.selectionInactive
                        }

                        Column {
                            x: ghostRow.lead
                            anchors.verticalCenter: parent.verticalCenter
                            spacing: Theme.space8

                            PlaceholderBar {
                                height: Theme.placeholderBar
                                part: Theme.placeholderSender
                                space: ghostRow.space
                            }
                            PlaceholderBar {
                                part: Theme.placeholderSubject
                                space: ghostRow.space
                            }
                            PlaceholderBar {
                                visible: ghostRow.avatarShown
                                part: Theme.placeholderPreview
                                space: ghostRow.space
                            }
                        }
                    }
                }

                Accessible.role: Accessible.StaticText
                Accessible.name: "Getting your mail…"
            }

            EmptyState {
                objectName: "emptyState"
                anchors.fill: parent
                visible: pane.messages.state === "empty"
                kind: pane.messages.emptyKind
                title: pane.messages.emptyTitle
                note: pane.messages.emptyNote
                action: pane.messages.emptyAction
                onActed: pane.messages.runEmptyAction()
            }

            // The list is one Tab stop: this control takes the focus and the keys, the rows draw it.
            T.Control {
                id: listControl

                objectName: "messageList"
                anchors.fill: parent
                visible: pane.messages.state === "rows"
                onVisibleChanged: {
                    if (visible && pane.awaitingRows) {
                        pane.awaitingRows = false
                        forceActiveFocus(pane.awaitingReason)
                    } else if (!visible && activeFocus && pane.visible) {
                        // The keyboard is never left on a list that has gone.
                        pane.focusList(focusReason)
                        chips.inPlace = true
                    }
                }
                focusPolicy: Qt.StrongFocus
                focus: true
                padding: 0

                // The row the keys start from: the current one, or the first while there is none.
                readonly property int focusRow: rows.currentRow >= 0 ? rows.currentRow : 0
                readonly property int pageRows: Math.max(1, Math.floor(rows.height / Theme.messageRowHeight) - 1)

                contentItem: ListView {
                    id: rows

                    clip: true
                    model: pane.messages
                    // The current row is the core's; the view's own index would move by itself.
                    currentIndex: -1
                    readonly property int currentRow: pane.messages.currentRow
                    onCurrentRowChanged: pane.onMore = false
                    reuseItems: true
                    // A screen's worth of rows is kept ready on each side.
                    cacheBuffer: Theme.messageRowHeight * 8
                    // The mouse selects, the wheel and the scroll bar scroll; touch still flicks.
                    acceptedButtons: Qt.NoButton
                    boundsBehavior: Flickable.StopAtBounds
                    keyNavigationEnabled: false
                    highlightFollowsCurrentItem: false
                    highlightMoveDuration: 0

                    // --- What is on screen ---
                    // The first and last rows shown, reported to the core when they change, and how
                    // far the first one is scrolled out.
                    property int firstRow: -1
                    property int lastRow: -1
                    property real firstOffset: 0
                    // Whether the current row is on screen, to keep it there when heights change.
                    property bool currentShown: false

                    function rowAt(y: real): int {
                        return rows.indexAt(rows.width / 2, y)
                    }

                    // Not while it is hidden: nothing is on screen then. (A Loader hides what it
                    // puts away before the deferred calls run, when its functions are gone.)
                    function look() {
                        if (!rows.visible)
                            return
                        if (rows.count === 0 || rows.height <= 0) {
                            rows.firstRow = -1
                            rows.lastRow = -1
                            stickyHeading.update()
                            return
                        }
                        const first = rows.rowAt(rows.contentY + 0.5)
                        if (first < 0)
                            return
                        let last = rows.rowAt(rows.contentY + rows.height - 1)
                        if (last < 0)
                            last = rows.count - 1
                        const top = rows.itemAtIndex(first)
                        rows.firstOffset = top ? rows.contentY - top.y : 0
                        rows.currentShown = rows.currentRow >= first && rows.currentRow <= last
                        const moved = first !== rows.firstRow || last !== rows.lastRow
                        rows.firstRow = first
                        rows.lastRow = last
                        stickyHeading.update()
                        if (moved)
                            pane.messages.showRows(first, last)
                    }

                    // Brings `row` on screen whole, under the heading that sticks to the top.
                    function reveal(row: int) {
                        rows.positionViewAtIndex(row, ListView.Contain)
                        const item = rows.itemAtIndex(row) as MessageRow
                        if (item && item.headingHeight === 0) {
                            const under = item.y - Theme.groupHeaderHeight
                            if (item.section.length > 0 && rows.contentY > under)
                                rows.contentY = Math.max(rows.originY, under)
                        }
                        rows.look()
                    }

                    // Rows changed height (density, previews, text size): what was on screen
                    // stays there, the current row if it was, otherwise the first one. The place
                    // is taken before the rows are laid out again, and found again after.
                    property int heldRow: -1
                    property bool heldCurrent: false

                    function holdPlace() {
                        if (heldRow >= 0 || !rows.visible)
                            return
                        heldCurrent = currentShown
                        heldRow = currentShown ? currentRow : firstRow
                        Qt.callLater(rows.restorePlace)
                    }

                    function restorePlace() {
                        if (!rows.visible)
                            return
                        const row = heldRow
                        heldRow = -1
                        if (row < 0 || row >= rows.count)
                            return
                        rows.forceLayout()
                        if (heldCurrent)
                            rows.reveal(row)
                        else
                            rows.positionViewAtIndex(row, ListView.Beginning)
                        rows.look()
                    }

                    onContentYChanged: look()
                    onHeightChanged: look()
                    onVisibleChanged: {
                        if (visible) {
                            heldRow = -1
                            look()
                        }
                    }
                    onCountChanged: Qt.callLater(rows.look)
                    Component.onCompleted: Qt.callLater(rows.look)

                    delegate: MessageRow {
                        width: ListView.view.width
                        rowCount: ListView.view.count
                        previews: pane.mainView.previews
                        windowActive: pane.windowActive
                        listFocused: listControl.activeFocus
                        focusShown: listControl.visualFocus && index === listControl.focusRow
                        selecting: pane.actions.selecting
                        dragged: pane.dragging && filled
                        quickActions: () => pane.actions.quickActions(index)
                        onToggleRequested: {
                            pane.takeKeys()
                            pane.actions.toggleRow(index)
                        }
                        onExtendRequested: {
                            pane.takeKeys()
                            pane.actions.extendTo(index)
                        }
                        onActionChosen: (command) => pane.actions.runOnRow(command, index)
                        onMenuRequested: (item, at) => pane.openMenu(index, item, at, false)
                        onDragStarted: (at) => {
                            if (!filled)
                                pane.takeRow(index)
                            pane.dragStarted(at)
                        }
                        onDragMoved: (at) => pane.dragMoved(at)
                        onDragEnded: pane.dragEnded()
                        onPressed: (at) => {
                            pane.takeKeys()
                            // While selecting, a click is one more; otherwise it opens the message, or
                            // the draft that can only be written on.
                            if (pane.actions.selecting) {
                                pane.actions.toggleRow(index)
                                return
                            }
                            pane.rowClicked(at)
                            pane.messages.clickRow(index)
                        }
                        onOpenRequested: {
                            // A draft is written on; anything else opens in its own window.
                            if (!pane.actions.selecting && !pane.messages.openDraft(index))
                                pane.commands.run("open-window")
                        }
                        moreCurrent: pane.onMore && index === listControl.focusRow
                        onMoreRequested: pane.showMore(index)
                        onExpandRequested: pane.messages.setExpanded(index, !expanded)
                    }

                    T.ScrollBar.vertical: ScrollBar {
                        objectName: "listScrollBar"
                    }
                }

                // The heading of the first row's section sticks to the top while its rows scroll,
                // and the next one pushes it out.
                Rectangle {
                    id: stickyHeading

                    objectName: "stickyHeading"

                    property string section

                    function update() {
                        const item = rows.itemAtIndex(rows.firstRow) as MessageRow
                        if (!item || item.section.length === 0) {
                            section = ""
                            return
                        }
                        // The heading of the section itself, until it reaches the top.
                        const own = item.y + item.headingHeight - Theme.groupHeaderHeight
                        if (item.sectionStart && own >= rows.contentY) {
                            section = ""
                            return
                        }
                        section = item.section
                        const next = rows.itemAtIndex(rows.firstRow + 1) as MessageRow
                        const push = next && next.sectionStart
                            ? next.y + next.headingHeight - Theme.groupHeaderHeight - rows.contentY - height
                            : 0
                        y = Math.min(0, push)
                    }

                    visible: section.length > 0
                    width: parent.width
                    height: Theme.groupHeaderHeight
                    color: Theme.pane

                    Label {
                        anchors.left: parent.left
                        anchors.right: parent.right
                        anchors.leftMargin: Theme.space18
                        anchors.rightMargin: Theme.space18
                        anchors.verticalCenter: parent.verticalCenter
                        textStyle: Label.Sm
                        weight: Theme.weightMedium
                        tone: Label.Muted
                        text: stickyHeading.section
                        elide: Text.ElideRight
                    }

                    // The rows' own headings are read; this copy is not.
                    Accessible.ignored: true
                }

                clip: true

                Keys.onPressed: (event) => {
                    if (event.key === Qt.Key_Space && event.modifiers === Qt.NoModifier && pane.onMore) {
                        pane.showMore(rows.currentRow)
                        event.accepted = true
                        return
                    }
                    if (event.key === Qt.Key_Space && (event.modifiers === Qt.NoModifier
                                                       || event.modifiers === Qt.ShiftModifier)) {
                        pane.pageRequested(event.modifiers === Qt.ShiftModifier ? -1 : 1)
                        event.accepted = true
                        return
                    }
                    const none = rows.currentRow < 0
                    const row = rows.currentRow
                    if (OwnKeys.opensMenu(event) || (event.key === Qt.Key_Menu && event.modifiers === Qt.NoModifier)
                            || (event.key === Qt.Key_F10 && event.modifiers === Qt.ShiftModifier)) {
                        if (!none) {
                            rows.reveal(row)
                            const shown = rows.itemAtIndex(row) as MessageRow
                            if (shown)
                                pane.openMenu(row, shown.body, Qt.point(Theme.avatarSm, shown.body.height), true)
                        }
                        event.accepted = true
                        return
                    }
                    if (event.key === Qt.Key_Space && event.modifiers === Qt.ControlModifier || OwnKeys.chooses(event)) {
                        pane.actions.toggleRow(listControl.focusRow)
                        event.accepted = true
                        return
                    }
                    if (event.key === Qt.Key_Escape && event.modifiers === Qt.NoModifier
                            && pane.actions.selecting) {
                        pane.actions.clearSelection()
                        event.accepted = true
                        return
                    }
                    if (event.key === Qt.Key_A && event.modifiers === Qt.ControlModifier) {
                        pane.actions.selectAll()
                        event.accepted = true
                        return
                    }
                    const extend = (event.modifiers & ~Qt.KeypadModifier) === Qt.ShiftModifier
                    const plain = event.modifiers === Qt.NoModifier || event.modifiers === Qt.KeypadModifier
                    const last = rows.itemAtIndex(row) as MessageRow
                    if (pane.onMore && plain) {
                        // On "Show 29 more": it is pressed, or gone past.
                        if ([Qt.Key_Return, Qt.Key_Enter, Qt.Key_Right].includes(event.key)) {
                            pane.showMore(row)
                            event.accepted = true
                            return
                        }
                        pane.onMore = false
                        if (event.key === Qt.Key_Up) {
                            event.accepted = true
                            return
                        }
                    } else if (plain && event.key === Qt.Key_Down && last && last.moreText.length > 0) {
                        pane.onMore = true
                        rows.reveal(row)
                        last.announceMore()
                        event.accepted = true
                        return
                    }
                    if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier && !extend)
                        return
                    if (extend && ![Qt.Key_Up, Qt.Key_Down, Qt.Key_PageUp, Qt.Key_PageDown, Qt.Key_Home,
                                    Qt.Key_End].includes(event.key))
                        return
                    if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter) {
                        // A draft is written on; anything else is read.
                        if (rows.currentRow >= 0 && !pane.messages.openDraft(rows.currentRow))
                            pane.readRequested()
                        event.accepted = true
                        return
                    }
                    rows.forceLayout()
                    if (!none && (event.key === Qt.Key_Left || event.key === Qt.Key_Right))
                        rows.reveal(row)
                    const item = rows.itemAtIndex(row) as MessageRow
                    // Counted for "Faster with the keyboard".
                    if (!extend && pane.notices && (event.key === Qt.Key_Up || event.key === Qt.Key_Down))
                        pane.notices.keyUsed("next-message")
                    if (event.key === Qt.Key_Up)
                        pane.select(none ? 0 : row - 1, extend)
                    else if (event.key === Qt.Key_Down)
                        pane.select(none ? 0 : row + 1, extend)
                    else if (event.key === Qt.Key_PageUp)
                        pane.select(none ? 0 : row - listControl.pageRows, extend)
                    else if (event.key === Qt.Key_PageDown)
                        pane.select(none ? 0 : row + listControl.pageRows, extend)
                    else if (event.key === Qt.Key_Home)
                        pane.select(0, extend)
                    else if (event.key === Qt.Key_End)
                        pane.select(rows.count - 1, extend)
                    else if (event.key === Qt.Key_Right && item && item.conversation && !item.expanded)
                        pane.messages.setExpanded(row, true)
                    else if (event.key === Qt.Key_Right && item && item.conversation)
                        pane.select(row + 1, false)
                    else if (event.key === Qt.Key_Left && item && item.expanded)
                        pane.messages.setExpanded(row, false)
                    else if (event.key === Qt.Key_Left && item && item.child)
                        pane.select(pane.messages.conversationRow(row), false)
                    else
                        return
                    event.accepted = true
                }

                Accessible.role: Accessible.List
                Accessible.name: "Messages"
            }
        }
    }

    Connections {
        target: pane.actions

        // Everything was deleted, and that is undone: the keyboard comes back with the rows.
        function onTakenBack() {
            pane.awaitingRows = pane.awaitingRows || chips.inPlace
        }
    }

    Connections {
        target: pane.messages

        // Rows read since: the heading at the top may be known only now.
        function onDataChanged() {
            Qt.callLater(rows.look)
        }

        // The core moved to a row itself (another list, "next message"), or shows a new list from
        // its top (-1).
        function onRevealRequested(row: int) {
            if (row < 0) {
                rows.positionViewAtBeginning()
                rows.look()
            } else {
                rows.reveal(row)
            }
        }

        function onAnnouncement(text: string) {
            pane.Accessible.announce(text)
        }
    }

    Connections {
        target: Theme

        function onMessageRowHeightChanged() {
            rows.holdPlace()
        }
    }

    Connections {
        target: pane.mainView

        function onPreviewsChanged() {
            rows.holdPlace()
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Messages"
}
