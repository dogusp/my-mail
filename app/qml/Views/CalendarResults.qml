import QtQuick
import MyMail

// What a search found among the events (DESIGN §3.30), in the agenda's list: what was looked for and how many there are, the filters
// Calendar and Date, what is coming up (the soonest first) and what was earlier (the latest first), and at the end how far was
// searched. The core (`CalendarSearch`) finds, sorts and writes.
//
// Keys: as in the agenda; Up on the first row goes back to the box, Esc closes the search.
FocusScope {
    id: pane

    required property var search
    required property var dates

    readonly property alias start: filterRow

    signal boxRequested()
    // The search was closed: the view is back, and the keyboard with it.
    signal backRequested()
    signal detailsRequested()
    // One was clicked: in a narrow window its event comes.
    signal rowClicked()

    function focusList(reason: int) {
        list.focusList(reason)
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

    Item {
        id: titleRow

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.space18
        anchors.rightMargin: Theme.space18
        y: Theme.space12
        height: Math.max(Theme.control, title.implicitHeight)

        AnyScriptLabel {
            id: title

            objectName: "calendarResultsTitle"
            // The number is never pushed out by a long search.
            width: Math.min(Math.ceil(implicitWidth), parent.width - (countLabel.implicitWidth > 0 ? countLabel.implicitWidth + Theme.space8 : 0))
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

            objectName: "calendarResultsCount"
            anchors.left: title.right
            anchors.leftMargin: Theme.space8
            anchors.baseline: title.baseline
            textStyle: Label.Md
            tone: Label.Muted
            text: pane.search.countText
        }
    }

    SearchFilters {
        id: filterRow

        objectName: "calendarFilters"
        anchors.left: titleRow.left
        anchors.right: titleRow.right
        anchors.top: titleRow.bottom
        anchors.topMargin: Theme.space8
        search: pane.search
        dates: pane.dates
        amongEvents: true
    }

    AgendaList {
        id: list

        objectName: "calendarResults"
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: filterRow.bottom
        anchors.bottom: parent.bottom
        focus: true
        barred: true
        agenda: pane.search
        name: pane.search.title
        footText: pane.search.footText
        onTopLeft: pane.boxRequested()
        onDetailsRequested: pane.detailsRequested()
        onRowClicked: pane.rowClicked()
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Search results"
}
