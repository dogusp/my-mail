pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The menu of an event, of free time or of a calendar (DESIGN §3.27, §3.28): the core's lines, and for a calendar the eight colours in
// the place of the line `colour`.
ActionsMenu {
    id: calendarMenu

    // `[{ colour, name }]` and the one in use.
    property var swatches: []
    property string swatch

    signal colourChosen(string colour)

    leastWidth: Theme.viewMenuWidth
    special: CalendarSwatches {
        swatches: calendarMenu.swatches
        current: calendarMenu.swatch
        onColourChosen: (colour) => calendarMenu.colourChosen(colour)
    }
}
