pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The results, in the message list's place while a search is open (DESIGN §3.16): what was looked for and
// how many there are, the filters, people above messages, and at the end what was searched and the
// way to the server. The rows are the core's (`search`, ARCHITECTURE §9.10), a window onto what was
// found: it is told what is on screen and reads the rest later.
//
// Keys: Up, Down, Page Up, Page Down, Home and End move; Up on the first row goes back to the box;
// Enter goes to the message, or takes "Mail from Mara"; Menu or Shift+F10 opens the message's menu; Esc
// closes the search.
FocusScope {
    id: pane

    required property var search
    required property var dates
    required property var mainView

    readonly property bool windowActive: Window.active
    readonly property alias filters: filterRow
    // The first control the keyboard reaches here.
    readonly property alias start: sortButton

    signal boxRequested()
    // The keyboard wants to go to the message.
    signal messageRequested()
    // A click opened the message of a row, here in the window.
    signal rowClicked(point at)
    // The menu of the chosen message, at a point of `item`.
    signal menuRequested(Item item, var at, bool byKeyboard)
    // The search was closed: the folder is back, and the keyboard with it.
    signal backRequested()

    function focusResults(reason: int) {
        if (!listControl.visible) {
            if (empty.button.visible)
                empty.button.forceActiveFocus(reason)
            else
                filterRow.forceActiveFocus(reason)
            return
        }
        listControl.forceActiveFocus(reason)
        if (search.currentRow < 0)
            go(0)
    }

    function go(row: int) {
        const target = Math.max(0, Math.min(rows.count - 1, row))
        if (rows.count === 0)
            return
        search.selectRow(target)
        rows.show(target)
    }

    // Where the menu goes that was asked for.
    property var menuAt: null
    property bool menuByKeyboard: false

    function openMenu(row: int, at: var, byKeyboard: bool) {
        menuAt = at
        menuByKeyboard = byKeyboard
        search.openMenu(row)
    }

    Keys.onEscapePressed: (event) => {
        event.accepted = true
        pane.search.close()
        pane.backRequested()
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.pane
    }

    // The last result was deleted, or the server is asked: the keyboard goes to what is there now.
    KeyboardKeeper {
        id: keeper

        place: pane
        nearby: false
        onLeft: (reason) => {
            if (!pane.visible)
                return
            pane.focusResults(reason)
            parked = listControl.visible ? null : pane.Window.activeFocusItem
        }

        // Where the keyboard waits while there is no result, until the user takes it elsewhere.
        property Item parked: null
        onFocusedChanged: if (focused !== parked) parked = null
    }

    Item {
        id: titleRow

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.space18
        anchors.rightMargin: Theme.space12
        y: Theme.space12
        height: Math.max(Theme.control, title.implicitHeight)

        AnyScriptLabel {
            id: title

            objectName: "resultsTitle"
            // The count is never pushed out by a long search.
            width: Math.min(Math.ceil(implicitWidth),
                            sortButton.x - Theme.space8 - (countLabel.implicitWidth > 0 ? countLabel.implicitWidth + Theme.space8 : 0))
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Title
            text: pane.search.title
            elide: Text.ElideRight
            maximumLineCount: 1
            Accessible.role: Accessible.Heading
        }
        Label {
            id: countLabel

            objectName: "resultsCount"
            anchors.left: title.right
            anchors.leftMargin: Theme.space8
            anchors.baseline: title.baseline
            textStyle: Label.Md
            tone: Label.Muted
            text: pane.search.countText
        }
        IconButton {
            id: sortButton

            objectName: "resultsSort"
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            iconName: "sort"
            text: "Sort and view"
            onClicked: visualFocus ? sortMenu.openFromKeyboard() : sortMenu.open()

            Menu {
                id: sortMenu

                objectName: "resultsMenu"
                name: sortButton.text
                x: parent ? parent.width - width : 0
                y: parent ? parent.height + Theme.space4 : 0

                MenuLabel { text: "Sort by" }
                MenuItem {
                    objectName: "sortNewest"
                    text: "Newest first"
                    markable: true
                    marked: !pane.search.bestFirst
                    onTriggered: pane.search.setBestFirst(false)
                }
                MenuItem {
                    objectName: "sortBest"
                    text: "Best match first"
                    markable: true
                    marked: pane.search.bestFirst
                    onTriggered: pane.search.setBestFirst(true)
                }
                MenuSeparator {}
                MenuItem {
                    objectName: "resultsPreviews"
                    text: "Show previews"
                    markable: true
                    marked: pane.mainView.previews
                    enabled: !Theme.compact
                    onTriggered: pane.mainView.setPreviews(!pane.mainView.previews)
                }
            }
        }
    }

    SearchFilters {
        id: filterRow

        objectName: "searchFilters"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.space18
        anchors.rightMargin: Theme.space18
        anchors.top: titleRow.bottom
        anchors.topMargin: Theme.space8
        search: pane.search
        dates: pane.dates
    }

    EmptyPicture {
        id: empty

        objectName: "resultsEmpty"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: filterRow.bottom
        anchors.topMargin: Theme.space10
        anchors.bottom: parent.bottom
        visible: pane.search.state === "empty"
        glyph: "empty-search"
        title: pane.search.emptyTitle
        note: pane.search.emptyNote
        action: pane.search.serverText
        actionIcon: "cloud"
        actionSize: Button.Small
        onActed: pane.search.searchServer()
    }

    T.Control {
        id: listControl

        objectName: "resultsControl"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: filterRow.bottom
        anchors.topMargin: Theme.space10
        anchors.bottom: parent.bottom
        visible: pane.search.state === "rows"
        // They are back, as after Undo: so is the keyboard.
        onVisibleChanged: {
            if (visible && keeper.parked?.activeFocus)
                listControl.forceActiveFocus(Qt.TabFocusReason)
        }
        focusPolicy: Qt.StrongFocus
        focus: true
        padding: 0
        clip: true

        readonly property int focusRow: Math.max(0, pane.search.currentRow)
        readonly property int pageRows: Math.max(1, Math.floor(rows.height / Theme.messageRowHeight) - 1)

        contentItem: ListView {
            id: rows

            objectName: "resultsRows"
            model: pane.search
            clip: true
            currentIndex: -1
            highlightFollowsCurrentItem: false
            keyNavigationEnabled: false
            boundsBehavior: Flickable.StopAtBounds
            acceptedButtons: Qt.NoButton
            reuseItems: true
            cacheBuffer: Theme.messageRowHeight * 8

            property int firstRow: -1
            property int lastRow: -1

            // Tells the core what is on screen, once for each change.
            function look() {
                if (!visible || count === 0 || height <= 0) {
                    firstRow = -1
                    lastRow = -1
                    return
                }
                const first = indexAt(width / 2, contentY + 0.5)
                if (first < 0)
                    return
                let last = indexAt(width / 2, contentY + height - 1)
                if (last < 0)
                    last = count - 1
                if (first === firstRow && last === lastRow)
                    return
                firstRow = first
                lastRow = last
                pane.search.showRows(first, last)
            }

            function show(row: int) {
                positionViewAtIndex(row, ListView.Contain)
                look()
            }

            onContentYChanged: look()
            onHeightChanged: look()
            onVisibleChanged: look()
            onCountChanged: Qt.callLater(rows.look)
            Component.onCompleted: Qt.callLater(rows.look)

            delegate: SearchRow {
                objectName: "result" + index
                width: ListView.view.width
                previews: pane.mainView.previews
                windowActive: pane.windowActive
                listFocused: listControl.activeFocus
                focusShown: listControl.visualFocus && index === listControl.focusRow
                onPressed: (at) => {
                    listControl.forceActiveFocus(Qt.MouseFocusReason)
                    listControl.focusReason = Qt.MouseFocusReason
                    pane.rowClicked(at)
                    pane.search.clickRow(index)
                }
                onMenuRequested: (at) => {
                    listControl.forceActiveFocus(Qt.MouseFocusReason)
                    listControl.focusReason = Qt.MouseFocusReason
                    pane.openMenu(index, at, false)
                }
                onActionRequested: pane.search.mailFrom(index)
            }

            footer: Column {
                objectName: "resultsFoot"
                width: ListView.view.width
                visible: pane.search.footText.length > 0 || pane.search.serverText.length > 0
                height: visible ? implicitHeight : 0
                topPadding: Theme.space14
                bottomPadding: Theme.space14
                spacing: Theme.space8

                Label {
                    objectName: "resultsFootText"
                    visible: text.length > 0
                    x: Theme.space18
                    width: parent.width - 2 * x
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    textStyle: Label.Md
                    tone: Label.Muted
                    text: pane.search.footText
                }
                Button {
                    objectName: "searchServer"
                    visible: text.length > 0
                    anchors.horizontalCenter: parent.horizontalCenter
                    size: Button.Small
                    iconName: "cloud"
                    text: pane.search.serverText
                    onClicked: {
                        // It goes away: the keyboard stays with the results.
                        const focused = visualFocus
                        pane.search.searchServer()
                        if (focused)
                            listControl.forceActiveFocus(Qt.TabFocusReason)
                    }
                    onActiveFocusChanged: if (activeFocus) rows.positionViewAtEnd()
                }
            }

            T.ScrollBar.vertical: ScrollBar {
                objectName: "resultsScrollBar"
            }
        }

        Keys.onPressed: (event) => {
            if (OwnKeys.opensMenu(event) || (event.key === Qt.Key_Menu && event.modifiers === Qt.NoModifier)
                    || (event.key === Qt.Key_F10 && event.modifiers === Qt.ShiftModifier)) {
                const row = pane.search.currentRow
                if (row >= 0) {
                    rows.show(row)
                    const shown = rows.itemAtIndex(row) as SearchRow
                    if (shown)
                        pane.openMenu(row, Qt.point(Theme.avatarSm, shown.body.height), true)
                }
                event.accepted = true
                return
            }
            if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
                return
            const at = pane.search.currentRow
            const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
            if (event.key === Qt.Key_Up && at <= 0)
                pane.boxRequested()
            else if (event.key === Qt.Key_Up)
                pane.go(at - 1)
            else if (event.key === Qt.Key_Down)
                pane.go(at + 1)
            else if (event.key === Qt.Key_PageUp)
                pane.go(at - pageRows)
            else if (event.key === Qt.Key_PageDown)
                pane.go(at + pageRows)
            else if (event.key === Qt.Key_Home)
                pane.go(0)
            else if (event.key === Qt.Key_End)
                pane.go(rows.count - 1)
            else if (enter && at >= 0)
                pane.open(at)
            else
                return
            event.accepted = true
            listControl.focusReason = Qt.TabFocusReason
        }

        Accessible.role: Accessible.List
        Accessible.name: pane.search.title
    }

    function open(row: int) {
        const item = rows.itemAtIndex(row) as SearchRow
        if (item && item.person)
            pane.search.mailFrom(row)
        else if (!pane.search.openDraft(row))
            pane.messageRequested()
    }

    Connections {
        target: pane.search

        // Another search starts at its top (-1); the core moved to a row itself.
        function onRevealRequested(row: int) {
            if (row < 0)
                rows.positionViewAtBeginning()
            else
                rows.positionViewAtIndex(row, ListView.Contain)
            rows.look()
        }
        // The message is there: it may have come from the server first, and the keys gone elsewhere since.
        function onMenuReady(row: int) {
            const shown = rows.itemAtIndex(row) as SearchRow
            if (shown && listControl.activeFocus)
                pane.menuRequested(shown.body, pane.menuAt, pane.menuByKeyboard)
        }
        function onAnnouncement(text: string) {
            pane.Accessible.announce(text)
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Search results"
}
