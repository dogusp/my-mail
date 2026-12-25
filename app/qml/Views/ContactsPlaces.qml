pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import MyMail

// The contacts' left pane (DESIGN §3.37), in the folder pane's place: New contact, everybody, the favourites, those one wrote to, and what
// each account has; at its end the next meeting and the switch between the places. What there is is the core's.
//
// The list is one Tab stop: Up, Down, Home and End move, Enter and Space show what the row is, Left and Right close and open an account, F2
// renames a group, Delete deletes one, Menu or Shift+F10 opens the menu.
FocusScope {
    id: pane

    // The core's `ContactsPane`.
    required property var places
    required property var commands
    required property var nextMeeting
    // What can be done with a reminder on the card.
    property var meetingReminder: null

    readonly property bool windowActive: Window.active

    signal newContactRequested()
    signal signInRequested()
    // The list shows something else now.
    signal placeChosen(bool byKeyboard)

    function focusPlaces(reason: int) {
        listControl.forceActiveFocus(reason)
    }
    function rowItem(row: int): ContactsPlace {
        rows.forceLayout()
        return rows.itemAtIndex(row) as ContactsPlace
    }

    // An account opens or closes, everything else is shown.
    function press(row: int, byKeyboard: bool) {
        const item = rowItem(row)
        if (item?.account)
            places.setExpanded(row, !item.expanded)
        else if (item) {
            places.choose(row)
            placeChosen(byKeyboard)
        }
    }
    function openMenu(row: int, point: var, byKeyboard: bool) {
        const item = rowItem(row)
        if (!item)
            return
        rows.currentIndex = row
        places.openMenu(row)
        menu.show(places.menu, item.body, point, byKeyboard, false)
    }

    // The name being typed belongs to its row and not to a number, which changes while contacts come in.
    property ContactsPlace namedRow: null
    function showNaming() {
        const at = places.editRow
        if (at >= 0) {
            rows.forceLayout()
            rows.currentIndex = at
            rows.positionViewAtIndex(at, ListView.Contain)
        }
        const row = at >= 0 ? rows.itemAtIndex(at) as ContactsPlace : null
        if (row === namedRow) {
            row?.rename.input.forceActiveFocus(Qt.OtherFocusReason)
            return
        }
        if (namedRow)
            namedRow.naming = false
        namedRow = row
        if (row)
            row.naming = true
    }
    function focusAfterNaming() {
        if (places.editProblem.length === 0 && pane.activeFocus)
            listControl.forceActiveFocus(Qt.TabFocusReason)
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
            objectName: "newContact"
            Layout.fillWidth: true
            Layout.leftMargin: Theme.space2
            Layout.rightMargin: Theme.space2
            Layout.bottomMargin: Theme.space10
            variant: Button.Primary
            iconName: "plus"
            text: "New contact"
            shortcut: Session.placeKey("contacts", "new-contact")
            onClicked: pane.newContactRequested()
        }

        T.Control {
            id: listControl

            objectName: "contactPlaces"
            Layout.fillWidth: true
            Layout.fillHeight: true
            focusPolicy: Qt.StrongFocus
            focus: true
            padding: 0
            clip: true

            contentItem: ListView {
                id: rows

                model: pane.places
                acceptedButtons: Qt.NoButton
                boundsBehavior: Flickable.StopAtBounds
                keyNavigationEnabled: false
                highlightFollowsCurrentItem: false
                currentIndex: 0
                onCurrentIndexChanged: if (currentIndex >= 0) positionViewAtIndex(currentIndex, ListView.Contain)
                onCountChanged: if (currentIndex < 0 && count > 0) currentIndex = 0

                delegate: ContactsPlace {
                    objectName: "place" + index
                    width: ListView.view.width
                    cursor: ListView.isCurrentItem
                    focusShown: ListView.isCurrentItem && listControl.visualFocus
                    windowActive: pane.windowActive
                    nameText: naming ? pane.places.editText : ""
                    nameProblem: naming ? pane.places.editProblem : ""
                    // What is shown from elsewhere takes the keys with it.
                    onCurrentChanged: if (current && !listControl.activeFocus) rows.currentIndex = index
                    onPressed: {
                        rows.currentIndex = index
                        listControl.forceActiveFocus(Qt.MouseFocusReason)
                        listControl.focusReason = Qt.MouseFocusReason
                        pane.press(index, false)
                    }
                    onMenuRequested: (point) => pane.openMenu(index, point, false)
                    onSignInRequested: {
                        pane.places.signInAgain(index)
                        pane.signInRequested()
                    }
                    onNamed: (name) => {
                        pane.places.acceptName(name)
                        pane.focusAfterNaming()
                    }
                    onNamingCancelled: {
                        pane.places.cancelName()
                        pane.focusAfterNaming()
                    }
                }

                T.ScrollBar.vertical: ScrollBar {
                    objectName: "placesScrollBar"
                }
            }

            // Here these keys are the group's, not the chosen contact's.
            Keys.onShortcutOverride: (event) => {
                event.accepted = event.modifiers === Qt.NoModifier && (event.key === Qt.Key_F2 || event.key === Qt.Key_Delete)
                                 || OwnKeys.deletes(event)
            }
            Keys.onPressed: (event) => {
                const row = rows.currentIndex
                const item = pane.rowItem(row)
                const plain = event.modifiers === Qt.NoModifier || event.modifiers === Qt.KeypadModifier
                if (event.key === Qt.Key_F10 && event.modifiers === Qt.ShiftModifier || plain && event.key === Qt.Key_Menu
                    || OwnKeys.opensMenu(event))
                    pane.openMenu(row, null, true)
                else if (!plain || !item)
                    return
                else if (event.key === Qt.Key_Up)
                    rows.currentIndex = Math.max(0, row - 1)
                else if (event.key === Qt.Key_Down)
                    rows.currentIndex = Math.min(rows.count - 1, row + 1)
                else if (event.key === Qt.Key_Home)
                    rows.currentIndex = 0
                else if (event.key === Qt.Key_End)
                    rows.currentIndex = rows.count - 1
                else if ([Qt.Key_Return, Qt.Key_Enter, Qt.Key_Space].includes(event.key))
                    pane.press(row, event.key !== Qt.Key_Space)
                else if (event.key === Qt.Key_Left && item.account && item.expanded
                         || event.key === Qt.Key_Right && item.account && !item.expanded)
                    pane.press(row, false)
                else if (event.key === Qt.Key_F2)
                    pane.places.rename(row)
                else if (event.key === Qt.Key_Delete || OwnKeys.deletes(event))
                    pane.places.deleteRow(row)
                else
                    return
                event.accepted = true
                listControl.focusReason = Qt.TabFocusReason
            }

            Accessible.role: Accessible.Tree
            Accessible.name: "Contacts and groups"
        }

        PaneFoot {
            Layout.fillWidth: true
            commands: pane.commands
            nextMeeting: pane.nextMeeting
            meetingReminder: pane.meetingReminder
            contacts: true
        }
    }

    ActionsMenu {
        id: menu

        objectName: "placeMenu"
        name: "Group"
        onChosen: (id) => pane.places.runMenu(id)
    }

    Connections {
        target: pane.places

        function onEditRowChanged() {
            pane.showNaming()
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Contacts and groups"
}
