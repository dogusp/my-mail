pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// What can be done with a group's chip while writing (DESIGN §3.38): "Show the 11 people", "Leave somebody out…", "Open the group" and
// Remove, as the core gives them, and the people of the group under the same chip.
Item {
    id: place

    // The core's `GroupPeople`, or null.
    property var people: null

    // The `Recipients` and the chip that had the menu last.
    property var recipients: null
    property Item chip: null
    property bool byKeyboard: false

    function showFor(recipients: var, row: int, chip: Item, byKeyboard: bool) {
        place.recipients = recipients
        place.chip = chip
        place.byKeyboard = byKeyboard
        recipients.openMenu(row)
        menu.show(recipients.menu, chip, null, byKeyboard, false)
    }

    ActionsMenu {
        id: menu

        objectName: "groupChipMenu"
        name: "Group"
        leastWidth: Theme.viewMenuWidth
        onChosen: (command) => place.recipients.runMenu(command)
    }

    Connections {
        target: place.recipients

        function onPeopleRequested() {
            (panel.item as ContactPeoplePanel)?.show(place.chip, place.byKeyboard)
        }
    }

    Loader {
        id: panel

        active: place.people !== null
        sourceComponent: ContactPeoplePanel {
            picker: place.people
        }
    }
}
