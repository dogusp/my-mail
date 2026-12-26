pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import MyMail

// The contacts in the middle pane (DESIGN §3.37): the title with its number, Select and Sort, then the people under their letters, or
// what there is to say where nobody is. The rows are the core's (`contacts`); it is told which of them are in sight and reads them.
//
// The list is one Tab stop: the arrows, Page Up and Page Down, Home and End move, a letter goes to the first name with it, Enter goes
// to the person, Delete deletes, Menu or Shift+F10 opens the menu. With Ctrl+Space, or a click with Ctrl or Shift, several are chosen.
FocusScope {
    id: pane

    // The core's `Contacts`.
    required property var contacts

    readonly property bool windowActive: Window.active
    readonly property bool hasRows: rows.count > 0 && contacts.state !== "loading"

    // The person is asked for: with the keyboard, or with a click.
    signal personRequested(bool byKeyboard)
    // The menu of a row, or of those that are ticked.
    signal menuRequested(Item item, var at, bool byKeyboard)

    // What the keyboard reaches first: the people, or what stands in their place.
    readonly property T.Control start: listControl.visible ? listControl : page.visible && page.button.visible ? page.button : restingPlace

    function focusList(reason: int) {
        start.forceActiveFocus(reason)
        // It may have had it from the moment it was shown, for another reason.
        start.focusReason = reason
    }

    // What had the keyboard is hidden (Qt leaves it there), or it stands on nothing: it goes on to what is there now, with the ring if it
    // had that.
    readonly property Item focusItem: Window.activeFocusItem
    readonly property bool focusHidden: visible && activeFocus && (focusItem === pane || !(focusItem?.visible ?? true))
    property bool byKeyboard: false

    onFocusItemChanged: {
        if (focusItem === listControl || focusItem === restingPlace || focusItem === page.button)
            byKeyboard = (focusItem as T.Control).visualFocus
    }
    onFocusHiddenChanged: if (focusHidden) Qt.callLater(pane.passKeysOn)
    function passKeysOn() {
        if (pane.focusHidden)
            pane.focusList(pane.byKeyboard ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }

    function openMenu(row: int, item: Item, at: var, byKeyboard: bool) {
        // About those that are ticked, or about this one, which is chosen first.
        const several = contacts.selecting && contacts.markedCount > 0
        if (!several && row !== contacts.currentRow)
            contacts.choose(row)
        contacts.openMenu(several ? -1 : row)
        menuRequested(item, at, byKeyboard)
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.pane
    }

    // What the bar over the rows says and does while several are chosen, as in mail.
    QtObject {
        id: picking

        readonly property bool everything: pane.contacts.everything
        readonly property int count: pane.contacts.markedCount
        readonly property string selectedText: pane.contacts.markedText
        readonly property string selectAllText: pane.contacts.selectAllText

        function clearSelection() {
            pane.contacts.setSelecting(false)
        }
        function selectAll() {
            pane.contacts.toggleAll()
        }
    }

    // Its button goes with the banner.
    KeyboardKeeper {
        place: banner
        nearby: false
        onLeft: (reason) => pane.focusList(reason)
    }

    ColumnLayout {
        anchors.fill: parent
        spacing: 0

        Item {
            Layout.fillWidth: true
            Layout.leftMargin: Theme.space18
            Layout.rightMargin: Theme.space12
            Layout.topMargin: Theme.space12
            Layout.bottomMargin: Theme.space8
            implicitHeight: Math.max(Theme.control, listTitle.implicitHeight)

            AnyScriptLabel {
                id: listTitle

                objectName: "contactsTitle"
                width: Math.min(Math.ceil(implicitWidth), buttons.x - Theme.space8)
                anchors.verticalCenter: parent.verticalCenter
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Title
                text: pane.contacts.title
                elide: Text.ElideRight
                maximumLineCount: 1
                Accessible.role: Accessible.Heading
            }
            Label {
                objectName: "contactsCount"
                anchors.left: listTitle.right
                anchors.leftMargin: Theme.space8
                anchors.baseline: listTitle.baseline
                width: Math.max(0, Math.min(implicitWidth, buttons.x - Theme.space8 - x))
                textStyle: Label.Md
                tone: Label.Muted
                horizontalAlignment: Text.AlignLeft
                text: pane.contacts.countText
                elide: Text.ElideRight
            }
            Row {
                id: buttons

                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                spacing: Theme.space8

                IconButton {
                    id: selectButton

                    objectName: "selectContacts"
                    iconName: "select"
                    text: "Select contacts"
                    // Nothing to choose from, and nothing to sort.
                    enabled: pane.hasRows
                    onClicked: pane.contacts.setSelecting(!pane.contacts.selecting)
                }
                IconButton {
                    id: sortButton

                    objectName: "sortContacts"
                    iconName: "sort"
                    text: "Sort"
                    enabled: pane.hasRows && pane.contacts.sorts.length > 0
                    onClicked: sortMenu.show(pane.contacts.sorts.map(one => ({
                        command: one.id, text: one.text, keys: "", destructive: false, group: "", marked: one.chosen
                    })), sortButton, null, visualFocus, true)
                    Accessible.role: Accessible.ButtonMenu

                    ActionsMenu {
                        id: sortMenu

                        objectName: "sortMenu"
                        name: "Sort"
                        onChosen: (id) => pane.contacts.setSort(id)
                    }
                }
            }
        }

        CalendarNotice {
            id: banner

            objectName: "contactsBanner"
            Layout.fillWidth: true
            Layout.leftMargin: Theme.space12
            Layout.rightMargin: Theme.space12
            Layout.bottomMargin: Theme.space10
            onPane: true
            notice: pane.contacts.banner
            onChosen: (id) => pane.contacts.bannerActed(id)
        }

        ActionsSelectionBar {
            objectName: "contactsSelection"
            visible: pane.contacts.selecting
            Layout.fillWidth: true
            actions: picking
            onVisibleChanged: if (!visible && activeFocus) pane.focusList(Qt.OtherFocusReason)
        }

        Item {
            Layout.fillWidth: true
            Layout.fillHeight: true

            // --- The first load ---
            Column {
                objectName: "contactsLoading"
                visible: pane.contacts.state === "loading"
                width: parent.width
                height: parent.height
                clip: true

                Repeater {
                    // So much of the row each of its two bars takes, as drawn.
                    model: [[0.42, 0.66], [0.55, 0.50], [0.38, 0.72], [0.50, 0.60]]

                    Item {
                        id: ghost

                        required property var modelData
                        readonly property real lead: Theme.space18 + Theme.avatarSm + Theme.space10

                        width: parent.width
                        height: Theme.contactRow

                        Rectangle {
                            x: Theme.space18
                            anchors.verticalCenter: parent.verticalCenter
                            width: Theme.avatarSm
                            height: Theme.avatarSm
                            radius: width / 2
                            color: Theme.selectionInactive
                        }
                        Column {
                            x: ghost.lead
                            anchors.verticalCenter: parent.verticalCenter
                            spacing: Theme.space8

                            Repeater {
                                model: ghost.modelData

                                PlaceholderBar {
                                    required property real modelData

                                    height: Theme.placeholderBar
                                    part: modelData
                                    space: ghost.width - ghost.lead - Theme.space18
                                }
                            }
                        }
                    }
                }

                Accessible.role: Accessible.StaticText
                Accessible.name: pane.contacts.pageText
            }

            // --- Nobody ---
            EmptyPicture {
                id: page

                readonly property bool asked: pane.contacts.state === "directory" || pane.contacts.searchText.length > 0

                objectName: "contactsPage"
                anchors.fill: parent
                visible: pane.contacts.state !== "loading" && rows.count === 0
                glyph: pane.contacts.state === "offline" ? "empty-offline" : asked ? "empty-search" : "empty-people"
                title: pane.contacts.pageTitle
                note: pane.contacts.pageText
                action: pane.contacts.pageAction
                actionIcon: pane.contacts.state === "empty" ? "plus" : ""
                actionSize: Button.Small
                onActed: pane.contacts.pageActed()
            }

            RestingPlace {
                id: restingPlace

                objectName: "contactsWords"
                anchors.fill: parent
                visible: !pane.hasRows && !(page.visible && page.button.visible)
                focusPolicy: Qt.TabFocus
                words: page.visible ? [page.title, page.note].filter(part => part.length > 0).join(". ") : pane.contacts.pageText
            }

            // --- The people ---
            T.Control {
                id: listControl

                objectName: "contactsList"
                anchors.fill: parent
                visible: pane.hasRows
                focusPolicy: Qt.StrongFocus
                focus: true
                padding: 0
                clip: true

                readonly property int pageRows: Math.max(1, Math.floor(rows.height / Theme.contactRow) - 1)

                // The keys begin at the first one while nobody is chosen.
                onActiveFocusChanged: if (activeFocus && pane.contacts.currentRow < 0) pane.contacts.moveTo("first")

                contentItem: ListView {
                    id: rows

                    model: pane.contacts
                    // The chosen row is the core's; the view's own index would move by itself.
                    currentIndex: -1
                    reuseItems: true
                    cacheBuffer: Theme.contactRow * 8
                    acceptedButtons: Qt.NoButton
                    boundsBehavior: Flickable.StopAtBounds
                    keyNavigationEnabled: false
                    highlightFollowsCurrentItem: false
                    highlightMoveDuration: 0

                    property int firstRow: -1
                    property int lastRow: -1

                    // Which rows are in sight, said when that changes.
                    function look() {
                        if (!rows.visible || rows.count === 0 || rows.height <= 0) {
                            firstRow = -1
                            lastRow = -1
                            return
                        }
                        const first = Math.max(0, indexAt(width / 2, contentY + 1))
                        const end = indexAt(width / 2, contentY + height - 1)
                        const last = end < 0 ? count - 1 : end
                        if (first === firstRow && last === lastRow)
                            return
                        firstRow = first
                        lastRow = last
                        pane.contacts.wants(first, last)
                    }
                    // The row whole, and the letter over it where it is the first one with it.
                    function reveal(row: int) {
                        if (row < 0 || row >= count)
                            return
                        forceLayout()
                        if (row > 0) {
                            const before = contentY
                            positionViewAtIndex(row - 1, ListView.Contain)
                            forceLayout()
                            if ((itemAtIndex(row - 1) as ContactsRow)?.piece !== "letter")
                                contentY = before
                        }
                        positionViewAtIndex(row, ListView.Contain)
                        look()
                    }

                    onContentYChanged: look()
                    onHeightChanged: look()
                    onVisibleChanged: look()
                    onCountChanged: Qt.callLater(rows.look)
                    Component.onCompleted: Qt.callLater(rows.look)

                    delegate: ContactsRow {
                        objectName: "contact" + index
                        width: ListView.view.width
                        current: index === pane.contacts.currentRow
                        selecting: pane.contacts.selecting
                        windowActive: pane.windowActive
                        listFocused: listControl.activeFocus
                        focusShown: listControl.visualFocus && current
                        onPressed: (modifiers) => {
                            listControl.forceActiveFocus(Qt.MouseFocusReason)
                            // Already focused, the control keeps its old reason.
                            listControl.focusReason = Qt.MouseFocusReason
                            if (modifiers & Qt.ShiftModifier)
                                pane.contacts.toggleTo(index)
                            else if (pane.contacts.selecting || modifiers & Qt.ControlModifier)
                                pane.contacts.toggle(index)
                            else {
                                pane.contacts.choose(index)
                                pane.personRequested(false)
                            }
                        }
                        onToggleRequested: pane.contacts.toggle(index)
                        onMenuRequested: (at) => pane.openMenu(index, body, at, false)
                    }

                    T.ScrollBar.vertical: ScrollBar {
                        objectName: "contactsScrollBar"
                    }
                }

                Keys.onPressed: (event) => {
                    if (pane.pressKey(event)) {
                        event.accepted = true
                        focusReason = Qt.TabFocusReason
                    }
                }

                Accessible.role: Accessible.List
                Accessible.name: "Contacts"
            }
        }
    }

    function pressKey(event: var): bool {
        const contacts = pane.contacts
        const held = event.modifiers & ~Qt.KeypadModifier
        const row = contacts.currentRow
        const step = { [Qt.Key_Up]: -1, [Qt.Key_Down]: 1, [Qt.Key_PageUp]: -listControl.pageRows,
                       [Qt.Key_PageDown]: listControl.pageRows }[event.key]
        const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
        const own = Session.placeAction("contacts", event.key, event.modifiers)
        if (held === Qt.NoModifier && step !== undefined)
            contacts.move(step)
        else if (held === Qt.ShiftModifier && step !== undefined)
            contacts.extend(step)
        else if (held === Qt.NoModifier && event.key === Qt.Key_Home)
            contacts.moveTo("first")
        else if (held === Qt.NoModifier && event.key === Qt.Key_End)
            contacts.moveTo("last")
        else if (held === Qt.NoModifier && enter && row >= 0)
            pane.personRequested(true)
        else if (OwnKeys.chooses(event) && row >= 0 || event.key === Qt.Key_Space && row >= 0 && (held === Qt.ControlModifier || held === Qt.NoModifier && contacts.selecting))
            contacts.toggle(row)
        else if (held === Qt.ControlModifier && event.key === Qt.Key_A)
            contacts.toggleAll()
        else if (held === Qt.NoModifier && event.key === Qt.Key_Escape && contacts.selecting)
            contacts.setSelecting(false)
        else if (own === "delete")
            contacts.deleteChosen()
        else if (row >= 0 && (held === Qt.NoModifier && event.key === Qt.Key_Menu || held === Qt.ShiftModifier && event.key === Qt.Key_F10
                             || OwnKeys.opensMenu(event))) {
            rows.reveal(row)
            const item = rows.itemAtIndex(row) as ContactsRow
            if (item)
                pane.openMenu(row, item.body, Qt.point(Theme.avatarSm, item.body.height), true)
        } else
            // A letter of any script: the core knows them, and leaves the others to their keys.
            return (held & ~Qt.ShiftModifier) === Qt.NoModifier && event.text !== "" && contacts.goToLetter(event.text)
        return true
    }

    Connections {
        target: pane.contacts

        function onRevealRequested(row: int) {
            rows.reveal(row)
        }
        function onAnnouncement(text: string) {
            if (pane.visible)
                pane.Accessible.announce(text)
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Contacts"
}
