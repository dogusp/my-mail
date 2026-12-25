pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The agenda, in the message list's place (DESIGN §3.15): today and the next 7 days from top to bottom.
// What is in it, which row is the present time and which meeting is chosen are the core's (`agenda`,
// ARCHITECTURE §9.10), which changes them as time goes by; there is no timer here.
//
// Keys: Up, Down, Page Up, Page Down, Home and End move between what can be chosen; Enter goes to the
// details, and on "2 more" shows them.
FocusScope {
    id: pane

    required property var agenda
    // Under the calendar's view bar, which has the title.
    property bool barred: false

    readonly property bool windowActive: Window.active

    // What the list is, for screen readers, and what stands under its last row.
    property string name: "Agenda, " + agenda.dateText
    property string footText

    // Up on the first row.
    signal topLeft()
    // The keyboard wants to go to the details.
    signal detailsRequested()
    // One was clicked: where the details take the list's place, they come.
    signal rowClicked()

    // Gives the list the keyboard focus, or what stands in its place.
    function focusList(reason: int) {
        const target = listControl.visible ? listControl : page.button.visible ? page.button : restingPlace
        byKeyboard = [Qt.TabFocusReason, Qt.BacktabFocusReason, Qt.ShortcutFocusReason].includes(reason)
        target.forceActiveFocus(reason)
    }

    // What had the keyboard is not shown any more (the agenda has loaded, or its last meeting is gone): it goes on
    // to what is there now, with the ring if it had that. Qt leaves it on what is hidden.
    readonly property Item focusItem: Window.activeFocusItem
    readonly property bool focusHidden: visible && activeFocus && (focusItem === pane || !(focusItem?.visible ?? true))
    property bool byKeyboard: false

    onFocusItemChanged: {
        if (focusItem === listControl || focusItem === restingPlace || focusItem === page.button)
            byKeyboard = (focusItem as T.Control).visualFocus
    }
    onFocusHiddenChanged: if (focusHidden) Qt.callLater(pane.passKeysOn)

    function passKeysOn() {
        // Meanwhile it may have gone elsewhere, or the pane is being put away: its functions are gone then.
        if (pane.focusHidden)
            pane.focusList(pane.byKeyboard ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }

    // The core tells the time only while somebody sees it.
    onVisibleChanged: agenda.setShown(visible)
    Component.onCompleted: if (visible) agenda.setShown(true)
    Component.onDestruction: if (visible) agenda.setShown(false)

    Rectangle {
        anchors.fill: parent
        color: Theme.pane
    }

    Item {
        id: titleRow

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.space18
        anchors.rightMargin: Theme.space12
        visible: !pane.barred
        y: visible ? Theme.space12 : 0
        height: visible ? Math.max(Theme.control, title.implicitHeight) : 0

        Label {
            id: title

            objectName: "agendaHeading"
            width: Math.min(implicitWidth, parent.width)
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Title
            text: "Agenda"
            elide: Text.ElideRight
            Accessible.role: Accessible.Heading
        }
        Label {
            objectName: "agendaDate"
            anchors.left: title.right
            anchors.leftMargin: Theme.space8
            anchors.baseline: title.baseline
            width: Math.max(0, Math.min(implicitWidth, parent.width - x))
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Md
            tone: Label.Muted
            // Under a bar the title is hidden, and what was found by a search has no day.
            text: pane.barred ? "" : pane.agenda.dateText
            elide: Text.ElideRight
        }
    }

    EmptyPicture {
        id: page

        objectName: "agendaPage"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: titleRow.bottom
        anchors.topMargin: Theme.space8
        anchors.bottom: parent.bottom
        visible: pane.agenda.state !== "rows"
        glyph: pane.agenda.state === "offline" ? "empty-offline" : pane.agenda.state === "empty" ? "empty-search" : "empty-agenda"
        title: pane.agenda.pageTitle
        note: pane.agenda.pageNote
        action: pane.agenda.pageAction
        onActed: pane.agenda.tryAgain()
    }

    RestingPlace {
        id: restingPlace

        objectName: "agendaWords"
        anchors.fill: page
        visible: page.visible && !page.button.visible
        focusPolicy: Qt.TabFocus
        words: [page.title, page.note].filter(part => part.length > 0).join(". ")
    }

    // The longest time of this clock, so that every row has the same column.
    TextMetrics {
        id: startMetrics

        font.family: Theme.fontFamily
        font.pixelSize: Theme.textMd
        font.weight: Theme.weightMedium
        font.features: { "tnum": 1 }
        text: pane.agenda.widestTime
    }
    TextMetrics {
        id: allDayMetrics

        font.family: Theme.fontFamily
        font.pixelSize: Theme.textSm
        text: "All day"
    }

    T.Control {
        id: listControl

        objectName: "agendaControl"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: titleRow.bottom
        anchors.topMargin: Theme.space8
        anchors.bottom: parent.bottom
        visible: pane.agenda.state === "rows"
        focusPolicy: Qt.StrongFocus
        focus: true
        padding: 0
        clip: true

        // The first row that can be chosen is looked for again when rows come or go.
        property int changes: 0
        readonly property int focusRow: pane.agenda.currentRow >= 0 ? pane.agenda.currentRow
                                                                   : changes >= 0 ? pane.agenda.nextRow(-1, 1) : -1

        Connections {
            target: pane.agenda
            function onRowsInserted() { ++listControl.changes }
            function onRowsRemoved() { ++listControl.changes }
        }

        contentItem: ListView {
            id: rows

            objectName: "agendaRows"
            model: pane.agenda
            clip: true
            currentIndex: -1
            highlightFollowsCurrentItem: false
            keyNavigationEnabled: false
            boundsBehavior: Flickable.StopAtBounds
            acceptedButtons: Qt.NoButton
            // A week is some dozens of rows of different heights: keeping them makes every jump exact.
            cacheBuffer: Theme.windowHeight * 4
            bottomMargin: Theme.space12

            readonly property real timeWidth: Math.max(Theme.agendaTimeWidth, Math.ceil(startMetrics.advanceWidth),
                                                       Math.ceil(allDayMetrics.advanceWidth))

            function clamp(y: real): real {
                const end = originY + contentHeight + bottomMargin - height
                return Math.max(originY, Math.min(end, y))
            }

            // Puts a row a third from the top: the present time, or a meeting the card opened.
            function place(row: int) {
                if (row < 0 || row >= count)
                    return
                forceLayout()
                positionViewAtIndex(row, ListView.Beginning)
                const item = itemAtIndex(row)
                if (item)
                    contentY = clamp(item.y - height * Theme.nowLinePlace)
            }

            function show(row: int) {
                forceLayout()
                positionViewAtIndex(row, ListView.Contain)
                // The heading of the day comes along with its first row.
                if (pane.agenda.nextRow(row, -1) < 0)
                    contentY = originY
            }

            delegate: AgendaRow {
                objectName: "agendaRow" + index
                width: ListView.view.width
                timeWidth: rows.timeWidth
                windowActive: pane.windowActive
                listFocused: listControl.activeFocus
                focusShown: listControl.visualFocus && index === listControl.focusRow
                onPressed: {
                    listControl.forceActiveFocus(Qt.MouseFocusReason)
                    listControl.focusReason = Qt.MouseFocusReason
                    pane.byKeyboard = false
                    pane.act(index)
                }
                onJoinRequested: pane.agenda.join(index)
            }

            footer: Item {
                width: ListView.view.width
                implicitHeight: foot.visible ? foot.implicitHeight + Theme.space14 : 0

                Label {
                    id: foot

                    objectName: "agendaFoot"
                    visible: text.length > 0
                    x: Theme.space18
                    y: Theme.space14
                    width: parent.width - 2 * x
                    horizontalAlignment: Text.AlignHCenter
                    wrapMode: Text.Wrap
                    tone: Label.Muted
                    text: pane.footText
                }
            }

            T.ScrollBar.vertical: ScrollBar {
                objectName: "agendaScrollBar"
            }
        }

        Keys.onPressed: (event) => {
            if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
                return
            const at = pane.agenda.currentRow
            if (event.key === Qt.Key_Up && at >= 0 && pane.agenda.nextRow(at, -1) < 0)
                pane.topLeft()
            else if (event.key === Qt.Key_Up)
                pane.go(at < 0 ? focusRow : pane.agenda.nextRow(at, -1))
            else if (event.key === Qt.Key_Down)
                pane.go(at < 0 ? focusRow : pane.agenda.nextRow(at, 1))
            else if (event.key === Qt.Key_PageUp)
                pane.go(pane.pageFrom(at, -1))
            else if (event.key === Qt.Key_PageDown)
                pane.go(pane.pageFrom(at, 1))
            else if (event.key === Qt.Key_Home)
                pane.go(pane.agenda.nextRow(-1, 1))
            else if (event.key === Qt.Key_End)
                pane.go(pane.agenda.nextRow(rows.count, -1))
            else if (event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
                pane.act(focusRow, true)
            else
                return
            event.accepted = true
            listControl.focusReason = Qt.TabFocusReason
            pane.byKeyboard = true
        }

        Accessible.role: Accessible.List
        Accessible.name: pane.name
    }

    function go(row: int) {
        if (row < 0)
            return
        pane.agenda.selectRow(row)
        rows.show(row)
    }

    // The row a screen away, or the last one on the way there.
    function pageFrom(row: int, step: int): int {
        let at = row < 0 ? listControl.focusRow : row
        const from = rows.itemAtIndex(at)?.y ?? 0
        for (let next = pane.agenda.nextRow(at, step); next >= 0; next = pane.agenda.nextRow(at, step)) {
            at = next
            if (Math.abs((rows.itemAtIndex(at)?.y ?? 0) - from) > rows.height * 0.8)
                break
        }
        return at
    }

    // A click or Enter: "2 more" opens, anything else is chosen.
    function act(row: int, byKeyboard: bool) {
        if (row < 0)
            return
        if (pane.agenda.isMore(row)) {
            pane.agenda.showMore(row)
            return
        }
        pane.agenda.selectRow(row)
        if (byKeyboard)
            pane.detailsRequested()
        else
            pane.rowClicked()
    }

    Connections {
        target: pane.agenda

        function onRevealRequested(row: int) {
            Qt.callLater(rows.place, row)
        }
        function onAnnouncement(text: string) {
            pane.Accessible.announce(text)
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Agenda"
}
