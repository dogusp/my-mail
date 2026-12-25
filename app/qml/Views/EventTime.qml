import QtQuick
import QtQuick.Templates as T
import MyMail

// A time of the form (DESIGN §3.29): typed, or chosen from the half hours of the day. The core reads what is typed. Down opens the
// half hours.
Item {
    id: time

    // "Start" or "End".
    required property string name
    required property string value
    // The half hours, and what each of them would mean ("1 h").
    required property var times
    property var notes: []
    property bool invalid: false
    property string problem

    signal typed(string text)

    readonly property alias input: field

    function openTimes(byKeyboard: bool) {
        menu.show(times.map((one, index) => ({
            command: one, text: one, note: notes[index] ?? "", keys: "", destructive: false, group: "", marked: one === value
        })), field, null, byKeyboard, false)
        const at = times.indexOf(value)
        if (byKeyboard && at >= 0)
            menu.startAt(at)
        else
            menu.showRow(at < 0 ? Math.floor(times.length / 3) : at)
    }

    implicitWidth: Math.max(Theme.scaled(Theme.eventTimeWidth), field.implicitWidth)
    implicitHeight: field.implicitHeight

    TimeField {
        id: field

        width: parent.width
        rightPadding: arrow.width + Theme.space2
        value: time.value
        invalid: time.invalid
        problem: time.problem
        onTyped: (text) => time.typed(text)
        Accessible.name: time.name

        Keys.onDownPressed: time.openTimes(true)

        IconButton {
            id: arrow

            anchors.right: parent.right
            anchors.rightMargin: Theme.space2
            anchors.verticalCenter: parent.verticalCenter
            implicitWidth: Theme.controlSm
            implicitHeight: Theme.controlSm
            focusPolicy: Qt.NoFocus
            iconName: "chevron-down"
            iconSize: Theme.iconSm
            text: time.name + ": choose a time"
            onClicked: time.openTimes(false)
        }
    }

    ActionsMenu {
        id: menu

        // Opened at the time there is, not at midnight.
        property int first: -1

        function startAt(row: int) {
            first = row
        }
        function showRow(row: int) {
            (contentItem as ListView).positionViewAtIndex(row, ListView.Center)
        }

        objectName: "eventTimes"
        name: time.name
        height: Math.min(time.times.length, Theme.eventMenuRows) * (Theme.menuRowHeight + Theme.menuGap) + topPadding + bottomPadding
        onOpened: {
            if (first >= 0)
                focusItem(first, itemAt(first) as T.MenuItem)
            first = -1
        }
        onChosen: (text) => time.typed(text)
        Component.onCompleted: (contentItem as ListView).interactive = true
    }
}
