import QtQuick
import MyMail

// The calendar an event is in (DESIGN §3.29): its sign and "Work · Calendar", and a menu of those that can take it.
SelectButton {
    id: choice

    // The core's object with `calendars` `[{ text, shape, colour, chosen }]`, `calendarText`, `shape`, `colour` and `chooseCalendar(index)`.
    required property var source

    // How far in its sign stands: nothing where it is in line with other values.
    property real inset: Theme.space10

    flat: true
    small: true
    text: source.calendarText
    spokenName: "Calendar: " + text
    leftPadding: inset + sign.width + Theme.space8
    open: menu.visible
    onClicked: {
        if (resting)
            return
        menu.show(source.calendars.map((one, index) => ({
            command: String(index), text: one.text, keys: "", destructive: false, group: "", marked: one.chosen
        })), choice, null, visualFocus, false)
    }

    CalendarMark {
        id: sign

        x: choice.inset
        anchors.verticalCenter: parent.verticalCenter
        shape: choice.source.shape
        colour: choice.source.colour
    }
    ActionsMenu {
        id: menu

        name: "Calendar"
        onChosen: (index) => choice.source.chooseCalendar(Number(index))
    }
}
