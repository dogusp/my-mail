import QtQuick
import MyMail

// "Between two dates…" (DESIGN §3.16): the first and the last day, chosen in the month of §3.13. The core
// (`dates`, ARCHITECTURE §9.10) goes on to the last day once the first is chosen, keeps the two in
// order and writes out what was chosen.
PickerPopup {
    id: panel

    required property var dates
    // For the search among the events: a year ahead can be chosen too (§3.30).
    property bool amongEvents: false

    // Opens it under the chip in place of the menu that offered it: the focus goes back to what had it
    // before the menu.
    function openFrom(chip: Item, menu: Menu) {
        const byKeyboard = menu.openedFromKeyboard
        returnFocusTo = menu.returnFocusTo
        menu.returnFocusTo = null
        if (amongEvents)
            dates.openForEvents()
        else
            dates.open()
        openUnder(chip, byKeyboard)
    }

    name: "Between two dates"
    width: Theme.datePickerWidth
    padding: Theme.space14
    initialFocusItem: month

    contentItem: Column {
        spacing: Theme.space12

        Label {
            objectName: "datesTitle"
            width: parent.width
            textStyle: Label.Base
            weight: Theme.weightSemiBold
            text: panel.name
            wrapMode: Text.Wrap
            Accessible.role: Accessible.Heading
        }

        ChipGroup {
            objectName: "datesEnds"
            width: parent.width
            labels: [panel.dates.firstText, panel.dates.lastText]
            currentIndex: panel.dates.end === "last" ? 1 : 0
            onChosen: (index) => panel.dates.setEnd(index === 1 ? "last" : "first")
            Accessible.name: "Which day to choose"
        }

        DatePicker {
            id: month

            objectName: "datesMonth"
            width: parent.width
            dates: panel.dates
            onConfirmed: panel.dates.takeDay()
        }

        PickersButtons {
            width: parent.width
            actionText: "Show results"
            ready: panel.dates.ready
            onCancelled: panel.close()
            onConfirmed: panel.dates.confirm()
        }
    }

    Connections {
        target: panel.dates

        function onFinished() {
            panel.close()
        }
    }
}
