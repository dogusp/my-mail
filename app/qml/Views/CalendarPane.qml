pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import MyMail

// The calendar's left pane (DESIGN §3.27), in the folder pane's place: New event, the small month, the calendars of each account with
// what is shown of them, and the pane's end as in mail. What there is and what may be done with it is the core's.
//
// The list is one Tab stop: Up, Down, Home and End move, Space shows or hides a calendar, Left and Right close and open an account, F2
// renames, Delete deletes after its question, Menu or Shift+F10 opens the menu (§4.4).
FocusScope {
    id: pane

    // The core's `SmallMonth` and `Calendars`.
    required property var month
    required property var calendars
    required property var commands
    required property var nextMeeting
    // What can be done with a reminder on the card.
    property var meetingReminder: null
    // The row an event is being dragged over, if that calendar can take it; -1 for none.
    property int dropRow: -1
    // There is a calendar for a new event.
    property bool canAdd: true

    signal newEventRequested()
    signal signInRequested()
    // A day was chosen in the small month.
    signal dayChosen(bool byKeyboard)

    // Its first part that takes the keyboard.
    function focusStart(reason: int) {
        if (canAdd)
            newEvent.forceActiveFocus(reason)
        else
            smallMonth.focusDays(reason)
    }
    function focusCalendars(reason: int) {
        listControl.forceActiveFocus(reason)
    }

    // The row under a point of the pane, -1 for none: where a drag is.
    function rowAt(point: point): int {
        const at = rows.contentItem.mapFromItem(pane, point.x, point.y)
        const inside = rows.mapFromItem(pane, point.x, point.y)
        return inside.y >= 0 && inside.y < rows.height ? rows.indexAt(at.x, at.y) : -1
    }
    function rowItem(row: int): CalendarRow {
        rows.forceLayout()
        return rows.itemAtIndex(row) as CalendarRow
    }

    // This row is wanted: it comes into sight and has the keyboard.
    function goToRow(row: int) {
        rows.forceLayout()
        rows.currentIndex = row
        rows.positionViewAtIndex(row, ListView.Contain)
        listControl.forceActiveFocus(Qt.TabFocusReason)
        listControl.focusReason = Qt.TabFocusReason
    }

    // A calendar is shown or hidden, an account opened or closed.
    function press(row: int) {
        const item = rowItem(row)
        if (item?.account)
            calendars.setExpanded(row, !item.expanded)
        else if (item)
            calendars.setShown(row, !item.shown)
    }

    function openMenu(row: int, point: var, byKeyboard: bool) {
        const item = rowItem(row)
        if (!item)
            return
        rows.currentIndex = row
        calendars.openMenu(row)
        menu.show(calendars.menu, item.body, point, byKeyboard, false)
    }

    // The name being typed belongs to its row and not to a number, which changes while calendars come in.
    property CalendarRow namedRow: null
    function showNaming() {
        const at = calendars.editRow
        if (at >= 0) {
            rows.forceLayout()
            rows.currentIndex = at
            rows.positionViewAtIndex(at, ListView.Contain)
        }
        const row = at >= 0 ? rows.itemAtIndex(at) as CalendarRow : null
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
    // Its row was made anew, as other calendars came in.
    function keepNaming() {
        if (calendars.editRow >= 0 && rowItem(calendars.editRow) !== namedRow)
            showNaming()
    }
    function focusAfterNaming() {
        if (calendars.editProblem.length === 0 && pane.activeFocus)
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
        spacing: Theme.space8

        Button {
            id: newEvent

            objectName: "newEvent"
            enabled: pane.canAdd
            Layout.fillWidth: true
            Layout.leftMargin: Theme.space2
            Layout.rightMargin: Theme.space2
            variant: Button.Primary
            iconName: "plus"
            text: "New event"
            shortcut: Session.placeKey("calendar", "new-event")
            onClicked: pane.newEventRequested()
        }

        // In a low window, or with large words, the month scrolls and leaves the list its rows.
        Flickable {
            id: monthView

            objectName: "smallMonthView"
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.preferredHeight: contentHeight
            Layout.maximumHeight: contentHeight
            Layout.minimumHeight: Math.min(contentHeight, 3 * Theme.smallMonthRow)
            contentHeight: smallMonth.implicitHeight
            clip: height < contentHeight
            acceptedButtons: Qt.NoButton
            boundsBehavior: Flickable.StopAtBounds
            onHeightChanged: showFocused()

            // What the keyboard is on stays in sight.
            function showFocused() {
                if (smallMonth.activeFocus)
                    contentY = Math.max(0, Math.min(Math.max(contentY, smallMonth.focusBottom - height), smallMonth.focusTop))
            }

            CalendarSmallMonth {
                id: smallMonth

                objectName: "smallMonth"
                width: monthView.width
                month: pane.month
                onChosen: (byKeyboard) => pane.dayChosen(byKeyboard)
                onActiveFocusChanged: monthView.showFocused()
                onFocusTopChanged: monthView.showFocused()
                // It may follow a moment after the top.
                onFocusBottomChanged: monthView.showFocused()
            }

            T.ScrollBar.vertical: ScrollBar {}
        }

        T.Control {
            id: listControl

            objectName: "calendarList"
            Layout.fillWidth: true
            Layout.fillHeight: true
            Layout.minimumHeight: 3 * Theme.smallMonthRow
            focusPolicy: rows.count > 0 ? Qt.StrongFocus : Qt.NoFocus
            focus: true
            padding: 0
            clip: true

            contentItem: ListView {
                id: rows

                model: pane.calendars
                acceptedButtons: Qt.NoButton
                boundsBehavior: Flickable.StopAtBounds
                keyNavigationEnabled: false
                highlightFollowsCurrentItem: false
                currentIndex: 0
                onCurrentIndexChanged: if (currentIndex >= 0) positionViewAtIndex(currentIndex, ListView.Contain)
                onCountChanged: if (currentIndex < 0 && count > 0) currentIndex = 0

                delegate: CalendarRow {
                    objectName: "calendarRow" + index
                    width: ListView.view.width
                    cursor: ListView.isCurrentItem
                    focusShown: ListView.isCurrentItem && listControl.visualFocus
                    nameText: naming ? pane.calendars.editText : ""
                    nameProblem: naming ? pane.calendars.editProblem : ""
                    dropMarked: index >= 0 && pane.dropRow === index
                    onPressed: {
                        rows.currentIndex = index
                        listControl.forceActiveFocus(Qt.MouseFocusReason)
                        listControl.focusReason = Qt.MouseFocusReason
                        pane.press(index)
                    }
                    onMenuRequested: (point) => pane.openMenu(index, point, false)
                    onSignInRequested: {
                        pane.calendars.signInAgain(index)
                        pane.signInRequested()
                    }
                    onNamed: (name) => {
                        pane.calendars.acceptName(name)
                        pane.focusAfterNaming()
                    }
                    onNamingCancelled: {
                        pane.calendars.cancelName()
                        pane.focusAfterNaming()
                    }
                }

                T.ScrollBar.vertical: ScrollBar {
                    objectName: "calendarListScrollBar"
                }
            }

            // Here these keys are the calendar's, not the chosen event's.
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
                else if (event.key === Qt.Key_Space || item.account && [Qt.Key_Return, Qt.Key_Enter].includes(event.key))
                    pane.press(row)
                else if (event.key === Qt.Key_Left && item.account && item.expanded
                         || event.key === Qt.Key_Right && item.account && !item.expanded)
                    pane.press(row)
                else if (event.key === Qt.Key_F2)
                    pane.calendars.rename(row)
                else if (event.key === Qt.Key_Delete || OwnKeys.deletes(event)) {
                    // What it may ask is asked of the keyboard.
                    listControl.focusReason = Qt.TabFocusReason
                    pane.calendars.deleteRow(row)
                } else
                    return
                event.accepted = true
                listControl.focusReason = Qt.TabFocusReason
            }

            Accessible.role: Accessible.Tree
            Accessible.name: "Calendars"
        }

        PaneFoot {
            Layout.fillWidth: true
            commands: pane.commands
            nextMeeting: pane.nextMeeting
            meetingReminder: pane.meetingReminder
            calendar: true
        }
    }

    CalendarMenu {
        id: menu

        objectName: "calendarRowMenu"
        name: "Calendar"
        swatches: pane.calendars.swatches
        swatch: pane.calendars.swatch
        onColourChosen: (colour) => pane.calendars.setColour(colour)
        // The list has the keyboard again: with its ring, if the menu was opened with the keyboard.
        onChosen: (id) => pane.calendars.runMenu(id, listControl.visualFocus)
    }

    ConfirmDialog {
        id: question

        objectName: "calendarDeleteQuestion"
        property bool answered: false

        title: pane.calendars.questionTitle
        message: pane.calendars.questionText
        details: pane.calendars.questionDetails
        remark: pane.calendars.questionRemark
        actionText: "Delete calendar"
        onAboutToShow: answered = false
        onConfirmed: {
            answered = true
            pane.calendars.answer(true)
        }
        // Cancel, Esc, or the window took it away: nothing is deleted. `confirmed` comes after it has begun to close.
        onClosed: if (!answered) pane.calendars.answer(false)
    }

    Connections {
        target: pane.calendars

        function onEditRowChanged() {
            pane.showNaming()
        }
        function onRowsInserted() {
            Qt.callLater(pane.keepNaming)
        }
        function onQuestionAsked() {
            if (listControl.visualFocus)
                question.openFromKeyboard()
            else
                question.openFromPointer()
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Calendar list"
}
