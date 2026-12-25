import QtQuick

// What a row of the calendar's models says of an event, for the `CalendarEvent` it loads. The words, colours and forms are the
// core's; the event reads them from here (`piece`), as this outlives it when the row goes.
Loader {
    required property int index
    required property string piece
    required property string title
    required property string timeText
    required property string rangeText
    required property string placeText
    required property string shape
    required property string colour
    required property string meaning
    required property bool over
    required property string signs
    required property bool current
    required property bool fromEarlier
    required property bool goesOn
    required property string spokenName
}
