import QtQuick
import MyMail

// A row of the core's `CalendarView`: an event or a part of it, and where it stands in days, rows, columns and minutes.
CalendarPiece {
    required property int week
    required property int day
    required property int days
    required property int lane
    required property int column
    required property int wide
    required property int columns
    // Beside it, or beside one it overlaps with, stands "+2".
    required property bool crowded
    required property int topMinute
    required property int bottomMinute
    required property int from
    required property int until
    required property string moreText
    // While it is dragged: `lifted` is where it was, `new` where it would be.
    required property string held
    // What a drag does to it: `move`, `propose`, or nothing.
    required property string movable

    z: held === "new" ? 1 : 0
    opacity: held === "lifted" ? Theme.draggedOpacity : 1
}
