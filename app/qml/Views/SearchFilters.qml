pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The filters over the results (DESIGN §3.16): From, Date and Folder open their choices, the others go on
// and off; one that is set shows its value and is cleared with a click. They combine. Which there are,
// what they say and what they offer is the core's (`search`, ARCHITECTURE §9.10), also when a filter
// was typed instead of chosen.
//
// One Tab stop: Left, Right, Home and End go from chip to chip.
FocusScope {
    id: filters

    required property var search
    required property var dates
    // Those of the search among the events.
    property bool amongEvents: false

    // The filters that open choices before they are set.
    readonly property list<string> choosing: ["from", "date", "folder", "calendar"]
    // The chip the keyboard is on, or was last.
    property int stop: 0

    readonly property alias datesPanel: datesPanel

    function chipAt(index: int): FilterChip {
        return chips.itemAt(index) as FilterChip
    }

    function go(index: int) {
        if (index < 0 || index >= chips.count)
            return
        chipAt(index).forceActiveFocus(Qt.TabFocusReason)
    }

    function act(chip: FilterChip, id: string) {
        if (chip.active) {
            search.clearFilter(id)
        } else if (choosing.includes(id)) {
            search.openFilter(id)
            choiceMenu.filter = id
            choiceMenu.parent = chip
            if (chip.visualFocus)
                choiceMenu.openFromKeyboard()
            else
                choiceMenu.open()
        } else {
            search.setFilter(id)
        }
    }

    implicitHeight: flow.implicitHeight
    implicitWidth: flow.implicitWidth

    Flow {
        id: flow

        width: parent.width
        spacing: Theme.space6

        Repeater {
            id: chips

            model: filters.search.filterIds

            FilterChip {
                id: chip

                required property int index
                required property string modelData

                objectName: "filter-" + modelData
                width: Math.min(implicitWidth, flow.width)
                focusPolicy: index === filters.stop ? Qt.TabFocus : Qt.NoFocus
                focus: index === filters.stop
                active: filters.search.filtersSet.includes(modelData)
                opens: filters.choosing.includes(modelData)
                open: (choiceMenu.visible && choiceMenu.filter === modelData) || (datesPanel.visible && modelData === "date")
                text: filters.search.filterTexts[index] ?? ""
                onActiveFocusChanged: if (activeFocus) filters.stop = index
                onClicked: filters.act(chip, modelData)
                onCleared: filters.search.clearFilter(modelData)
            }
        }
    }

    Keys.onPressed: (event) => {
        if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
            return
        if (event.key === Qt.Key_Left)
            go(stop - 1)
        else if (event.key === Qt.Key_Right)
            go(stop + 1)
        else if (event.key === Qt.Key_Home)
            go(0)
        else if (event.key === Qt.Key_End)
            go(chips.count - 1)
        else
            return
        event.accepted = true
    }

    Menu {
        id: choiceMenu

        // The filter it is for.
        property string filter

        objectName: "filterMenu"
        name: (parent as FilterChip)?.text ?? ""
        y: parent ? parent.height + Theme.space4 : 0
        width: Math.min(implicitWidth, Theme.searchWidth)
        margins: Theme.space6

        MenuLabel {
            objectName: "filterNothing"
            visible: filters.search.choiceTexts.length === 0
            height: visible ? implicitHeight : 0
            text: choiceMenu.filter === "from" ? "Nobody in these results"
                : choiceMenu.filter === "calendar" ? "No calendar" : "No folder in these results"
        }

        Instantiator {
            model: filters.search.choiceTexts
            onObjectAdded: (index, object) => choiceMenu.insertItem(index + 1, object as Item)
            onObjectRemoved: (index, object) => choiceMenu.removeItem(object as Item)

            delegate: MenuItem {
                required property int index
                required property string modelData

                objectName: "choice" + index
                text: modelData
                note: filters.search.choiceNotes[index] ?? ""
                onTriggered: filters.search.chooseFilter(choiceMenu.filter, index)
            }
        }

        MenuSeparator {
            visible: choiceMenu.filter === "date"
            height: visible ? implicitHeight : 0
        }
        MenuItem {
            objectName: "betweenDates"
            visible: choiceMenu.filter === "date"
            enabled: visible
            height: visible ? implicitHeight : 0
            text: "Between two dates…"
            onTriggered: datesPanel.openFrom(choiceMenu.parent, choiceMenu)
        }
    }

    SearchDatesPanel {
        id: datesPanel

        objectName: "datesPanel"
        dates: filters.dates
        amongEvents: filters.amongEvents
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: "Filters"
}
