import QtQuick
import QtQuick.Templates as T
import MyMail

// Where the keyboard stands in a pane that has only words to show, over them (DESIGN §4.3): the ring says where
// it is, and a screen reader hears the words. It does nothing itself.
T.Control {
    id: place

    // What stands there.
    required property string words

    focusPolicy: Qt.NoFocus
    Accessible.role: Accessible.StaticText
    Accessible.name: place.words
    Accessible.focusable: true

    FocusRing {
        shown: place.visualFocus
        inside: true
        targetRadius: 0
    }
}
