import QtQuick
import MyMail

// The sign of a calendar (DESIGN §3.27): one of six shapes in the calendar's colour, mixed with the colour of the words so that
// it stands out on an event's fill. `shape` and `colour` are the core's names for them. Never the only thing that says
// something: the calendar's or the event's name stands beside it.
Icon {
    id: mark

    property string shape
    property string colour
    // On the fill of what is chosen.
    property bool onAccent: false

    glyph: shape.length > 0 ? "calendar-" + shape : ""
    size: Theme.eventMark
    color: onAccent ? Theme.accentOn : Theme.mix(Theme.calendarColour(colour), Theme.text, Theme.eventMarkMix)
}
