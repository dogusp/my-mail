import QtQuick
import MyMail

// What a small dialog says, over its buttons (DESIGN §5): in a window that is lower than its words the words scroll and the buttons stay, so
// what has the keyboard is always in sight. The keys that scroll do so from any of the buttons, and the scroll bar shows that there is
// more. With room for everything it is a column like any other.
FocusScope {
    id: body

    default property alias words: column.data
    // Its buttons.
    property alias foot: place.data
    property alias spacing: column.spacing
    property real topPadding: Theme.space20
    property real sidePadding: Theme.space24
    property real bottomPadding: Theme.space24
    // Between the words and the buttons.
    property real footGap: Theme.space20
    readonly property alias view: page
    // How wide a line of it is.
    readonly property real room: Math.max(0, width - 2 * sidePadding)

    implicitHeight: topPadding + column.height + footGap + place.height + bottomPadding

    Keys.onPressed: (event) => event.accepted = page.scrollWith(event)

    ScrollPage {
        id: page

        objectName: "dialogWords"
        width: parent.width
        height: Math.max(0, parent.height - body.footGap - place.height - body.bottomPadding)
        followed: column
        barLasts: true
        contentHeight: body.topPadding + column.height

        Column {
            id: column

            x: body.sidePadding
            y: body.topPadding
            width: body.room
        }
    }

    Item {
        id: place

        x: body.sidePadding
        y: parent.height - body.bottomPadding - height
        width: body.room
        height: childrenRect.height
    }
}
