import QtQuick
import MyMail

// Everything the reading pane shows as one text, for a screen reader (ARCHITECTURE §7.2). A screen reader
// goes through a text by line, word and letter, and reads on by itself, only where the keyboard is: the
// message is many items and pages, so while one runs the keyboard is on this instead of the pane. Nobody
// sees it, it is no Tab stop, and the keys do what they do in the pane.
TextEdit {
    id: aloud

    required property var reading
    // What the keys are for, in this order.
    required property list<Item> keyItems

    // The screen reader is in this row, `part` of the way into it.
    signal placed(int row, real part)

    objectName: "readingAloud"
    // One line of pixels: what is found by its place on the screen is the message itself.
    height: 1
    textFormat: Text.PlainText
    wrapMode: TextEdit.Wrap
    readOnly: true
    selectByMouse: false
    activeFocusOnPress: false
    activeFocusOnTab: false
    color: Theme.none
    selectionColor: Theme.none
    selectedTextColor: Theme.none
    cursorDelegate: Item {}
    font.family: Theme.fontFamily
    font.pixelSize: Theme.textLg

    Component.onCompleted: text = reading.beginAloud()
    onCursorPositionChanged: {
        const place = reading.readAt(cursorPosition)
        if (activeFocus && place.x >= 0)
            placed(place.x, place.y)
    }

    Keys.forwardTo: keyItems

    Connections {
        target: aloud.reading

        function onAloudChanged(at: int, removed: int, text: string) {
            aloud.remove(at, at + removed)
            aloud.insert(at, text)
        }
    }

    Accessible.role: Accessible.StaticText
    Accessible.name: "Message text"
    Accessible.focusable: true
}
