pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import MyMail

// The folder pane (DESIGN §3.1): New mail, the favourites and accounts as one tree, the next meeting, and
// the Mail, Calendar and Settings buttons. The tree is the core's `Folders` model (ARCHITECTURE
// §9.3), already in order and without what is collapsed; this view reports what was opened.
//
// Keys (§4.1): the tree is one Tab stop. Up/Down, Home/End move without opening; Enter or Space
// opens the folder (Enter also moves on to the list); Right expands, then goes to the first
// child; Left collapses, then goes to the parent; Menu or Shift+F10 opens the row's menu.
FocusScope {
    id: pane

    required property var folders
    required property var commands
    required property var signIn
    required property var nextMeeting
    // Renames, menus and what a drag may do (ARCHITECTURE §9.6).
    required property var actions
    // The row that would take the messages being dragged, -1 for none.
    property int dropRow: -1
    // The window shows the agenda, not mail.
    property bool calendar: false

    readonly property bool windowActive: Window.active

    // A folder was chosen: `byKeyboard` when the focus should go on to the list.
    signal folderOpened(bool byKeyboard)
    signal signInRequested()
    // The menu of a row, -1 for the space under them: at a point of `item`, or under it.
    signal menuRequested(int row, Item item, var at, bool byKeyboard)

    function can(command: string): bool {
        return pane.commands.available.includes(command)
    }

    function focusTree(reason: int) {
        treeControl.forceActiveFocus(reason)
    }

    // The item of `row`, with the changes the model has just made laid out first.
    function rowItem(row: int): FolderRow {
        rows.forceLayout()
        return rows.itemAtIndex(row) as FolderRow
    }

    function openMenu(row: int, point: var, fromKeyboard: bool) {
        const item = pane.rowItem(row)
        if (!item || item.loading)
            return
        rows.currentIndex = row
        pane.menuRequested(row, item.body, point, fromKeyboard)
    }

    // The row under a point of the pane, -1 for none: where a drag is.
    function rowAt(point: point): int {
        const at = rows.contentItem.mapFromItem(pane, point.x, point.y)
        const inside = rows.mapFromItem(pane, point.x, point.y)
        return inside.y >= 0 && inside.y < rows.height ? rows.indexAt(at.x, at.y) : -1
    }

    // What `F2`, `Delete`, `Alt+Up` and `Alt+Down` do to the row the keys are on: only what its menu
    // offers too. Delete is never the messages' here, even where a folder cannot be deleted.
    function folderCommand(event: var): string {
        const none = event.modifiers === Qt.NoModifier || event.modifiers === Qt.KeypadModifier
        const alt = event.modifiers === Qt.AltModifier
        return none && event.key === Qt.Key_F2 ? "rename-folder"
             : none && event.key === Qt.Key_Delete ? "delete-folder"
             : alt && event.key === Qt.Key_Up ? "move-up"
             : alt && event.key === Qt.Key_Down ? "move-down" : ""
    }

    // The name of a row is typed now, or none is. The row comes on screen, and the keys are on it: a
    // list gives the focus to its current row whenever that moves, which would end the typing. The
    // field belongs to the row and not to its number, which changes while folders come in.
    property FolderRow namedRow: null

    function showNaming() {
        const at = pane.actions.editRow
        if (at >= 0) {
            rows.forceLayout()
            rows.currentIndex = at
            rows.positionViewAtIndex(at, ListView.Contain)
        }
        const row = at >= 0 ? rows.itemAtIndex(at) as FolderRow : null
        if (row === namedRow) {
            // Moved by folders that came in above; the list took the focus from it on the way.
            if (row)
                row.rename.input.forceActiveFocus(Qt.OtherFocusReason)
            return
        }
        if (namedRow)
            namedRow.naming = false
        namedRow = row
        if (row)
            row.naming = true
    }

    // The field goes with its row's name; the keys go on from there, unless the user went elsewhere.
    function focusAfterNaming() {
        if (pane.actions.editProblem.length === 0 && pane.activeFocus)
            treeControl.forceActiveFocus(Qt.TabFocusReason)
    }

    function open(row: int, byKeyboard: bool) {
        pane.folders.openRow(row)
        pane.folderOpened(byKeyboard)
    }

    function toggle(row: int) {
        const item = pane.rowItem(row)
        if (!item || !item.expandable)
            return
        // Its rows are about to go: the focus must not go with them.
        rows.currentIndex = row
        pane.folders.setExpanded(row, !item.expanded)
    }

    function signInAgain(row: int) {
        pane.signIn.signInAgain(pane.folders.accountOf(row))
        pane.signInRequested()
    }

    function moveTo(row: int) {
        if (row >= 0)
            rows.currentIndex = row
    }

    Rectangle {
        anchors.fill: parent
        color: Theme.window
    }

    ColumnLayout {
        anchors.fill: parent
        anchors.topMargin: Theme.space12
        anchors.leftMargin: Theme.space8
        anchors.rightMargin: Theme.space8
        anchors.bottomMargin: Theme.space8
        spacing: Theme.space2

        Button {
            id: newMailButton

            objectName: "newMail"
            Layout.fillWidth: true
            Layout.leftMargin: Theme.space2
            Layout.rightMargin: Theme.space2
            Layout.bottomMargin: Theme.space10
            variant: Button.Primary
            iconName: "pencil"
            text: "New mail"
            shortcut: pane.commands.keysOf("new-mail")
            enabled: pane.can("new-mail")
            onClicked: pane.commands.run("new-mail")
        }

        T.Control {
            id: treeControl

            objectName: "folderTree"
            Layout.fillWidth: true
            Layout.fillHeight: true
            focusPolicy: Qt.StrongFocus
            focus: true
            padding: 0
            clip: true

            contentItem: ListView {
                id: rows

                model: pane.folders
                spacing: Theme.space2
                acceptedButtons: Qt.NoButton
                boundsBehavior: Flickable.StopAtBounds
                keyNavigationEnabled: false
                highlightFollowsCurrentItem: false
                // The row the keys are on. It starts at the open folder, and again whenever the
                // whole tree is a new one; a tree with rows always has one.
                currentIndex: 0
                property bool fresh: true
                onCurrentIndexChanged: if (currentIndex >= 0) positionViewAtIndex(currentIndex, ListView.Contain)
                onCountChanged: {
                    if (count === 0)
                        fresh = true
                    Qt.callLater(rows.placeKeys)
                }

                function placeKeys() {
                    if (rows.count === 0 || (!rows.fresh && rows.currentIndex >= 0))
                        return
                    rows.fresh = false
                    rows.currentIndex = Math.max(0, pane.folders.currentRow)
                }

                header: Item {
                    width: ListView.view.width
                    // One line, known without asking the text: the list asks while it is laid out, and a text
                    // that is measured then says that it changed.
                    height: pane.folders.hasFavourites ? Theme.textSmLine + 2 * Theme.space4 + Theme.space2 : 0
                    visible: pane.folders.hasFavourites

                    Label {
                        id: heading

                        width: parent.width
                        leftPadding: Theme.space10
                        rightPadding: Theme.space10
                        topPadding: Theme.space4
                        bottomPadding: Theme.space4
                        textStyle: Label.Sm
                        weight: Theme.weightMedium
                        tone: Label.Muted
                        text: "Favourites"
                        elide: Text.ElideRight
                        Accessible.role: Accessible.Heading
                    }
                }

                delegate: FolderRow {
                    width: ListView.view.width
                    windowActive: pane.windowActive
                    cursor: ListView.isCurrentItem
                    focusShown: ListView.isCurrentItem && treeControl.visualFocus
                    nameText: naming ? pane.actions.editText : ""
                    nameProblem: naming ? pane.actions.editProblem : ""
                    dropMarked: index >= 0 && pane.dropRow === index
                    onNamed: (name) => {
                        pane.actions.acceptEdit(name)
                        pane.focusAfterNaming()
                    }
                    onNamingCancelled: {
                        pane.actions.cancelEdit()
                        pane.focusAfterNaming()
                    }
                    onPressed: {
                        rows.currentIndex = index
                        treeControl.forceActiveFocus(Qt.MouseFocusReason)
                        // Already focused, the control keeps its old reason; a click never shows
                        // the ring.
                        treeControl.focusReason = Qt.MouseFocusReason
                        pane.open(index, false)
                    }
                    onToggled: pane.toggle(index)
                    onMenuRequested: (point) => pane.openMenu(index, point, false)
                    onSignInRequested: pane.signInAgain(index)
                }

                T.ScrollBar.vertical: ScrollBar {
                    objectName: "folderScrollBar"
                }
            }

            Connections {
                target: pane.folders

                function onModelReset() {
                    rows.fresh = true
                    Qt.callLater(rows.placeKeys)
                }

                // Another folder was opened from elsewhere ("Go to Inbox"): the keys go there.
                function onRevealRequested(row: int) {
                    rows.currentIndex = row
                }
            }

            // The space under the folders has a menu of its own.
            TapHandler {
                acceptedButtons: Qt.RightButton
                onTapped: (eventPoint) => {
                    const at = rows.contentItem.mapFromItem(treeControl, eventPoint.position)
                    if (rows.indexAt(at.x, at.y) < 0)
                        pane.menuRequested(-1, treeControl, eventPoint.position, false)
                }
            }

            Component.onCompleted: rows.placeKeys()

            // On a folder these keys are the folder's (§4.1), not the selected messages'.
            Keys.onShortcutOverride: (event) => {
                event.accepted = pane.folderCommand(event).length > 0
            }

            Keys.onPressed: (event) => {
                const row = rows.currentIndex
                const item = pane.rowItem(row)
                if (event.key === Qt.Key_F10 && event.modifiers === Qt.ShiftModifier) {
                    pane.openMenu(row, null, true)
                    event.accepted = true
                    return
                }
                const command = pane.folderCommand(event)
                if (command.length > 0) {
                    pane.actions.runOnFolder(command, row)
                    event.accepted = true
                    return
                }
                if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
                    return
                if (event.key === Qt.Key_Up)
                    pane.moveTo(pane.folders.nextRow(row, -1))
                else if (event.key === Qt.Key_Down)
                    pane.moveTo(pane.folders.nextRow(row, 1))
                else if (event.key === Qt.Key_Home)
                    pane.moveTo(pane.folders.nextRow(-1, 1))
                else if (event.key === Qt.Key_End)
                    pane.moveTo(pane.folders.nextRow(rows.count, -1))
                else if (event.key === Qt.Key_Menu)
                    pane.openMenu(row, null, true)
                else if (event.key === Qt.Key_Right && item && item.expandable && !item.expanded)
                    pane.toggle(row)
                else if (event.key === Qt.Key_Right && item && item.expandable)
                    pane.moveTo(pane.folders.nextRow(row, 1))
                else if (event.key === Qt.Key_Left && item && item.expandable && item.expanded)
                    pane.toggle(row)
                else if (event.key === Qt.Key_Left)
                    pane.moveTo(pane.folders.parentRow(row))
                else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                          || event.key === Qt.Key_Space) && item && item.account)
                    pane.toggle(row)
                else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && item)
                    pane.open(row, true)
                else if (event.key === Qt.Key_Space && item)
                    pane.open(row, false)
                else
                    return
                event.accepted = true
            }

            Accessible.role: Accessible.Tree
            Accessible.name: "Folders"
        }

        NextMeetingCard {
            objectName: "nextMeetingCard"
            Layout.fillWidth: true
            Layout.leftMargin: Theme.space2
            Layout.rightMargin: Theme.space2
            Layout.topMargin: Theme.space8 - Theme.space2
            Layout.bottomMargin: Theme.space8 - Theme.space2
            nextMeeting: pane.nextMeeting
        }

        Rectangle {
            Layout.fillWidth: true
            implicitHeight: Theme.borderWidth
            color: Theme.border
        }

        RowLayout {
            Layout.fillWidth: true
            Layout.topMargin: Theme.space8 - Theme.space2
            Layout.leftMargin: Theme.space2
            Layout.rightMargin: Theme.space2
            spacing: Theme.space4

            SegmentButton {
                objectName: "showMail"
                iconName: "mail"
                text: "Mail"
                shortcut: pane.commands.keysOf("show-mail")
                current: !pane.calendar
                onClicked: pane.commands.run("show-mail")
            }

            SegmentButton {
                objectName: "showCalendar"
                iconName: "calendar"
                text: "Calendar"
                shortcut: pane.commands.keysOf("show-calendar")
                current: pane.calendar
                enabled: pane.can("show-calendar")
                onClicked: pane.commands.run("show-calendar")
            }

            Item {
                Layout.fillWidth: true
            }

            IconButton {
                objectName: "openSettings"
                iconName: "settings"
                text: "Settings"
                shortcut: pane.commands.keysOf("open-settings")
                enabled: pane.can("open-settings")
                onClicked: pane.commands.run("open-settings")
            }
        }
    }

    Connections {
        target: pane.actions

        function onEditRowChanged() {
            pane.showNaming()
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Folder list"
}
