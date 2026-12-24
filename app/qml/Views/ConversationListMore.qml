import QtQuick
import MyMail

// The end of a long conversation opened in the list (DESIGN §3.25): the first five messages show, and this
// brings the others, so the rest of the folder is not pushed out of reach. `current` is the row the arrows are
// on: the list keeps the focus, and Enter, Space or Right are the list's to pass on.
Item {
    id: more

    property string text
    property bool current: false
    property bool focusShown: false
    property bool windowActive: true
    readonly property bool lit: current && windowActive

    signal unfoldRequested()

    implicitHeight: Theme.control + Theme.space4

    Rectangle {
        x: Theme.space22
        y: Theme.space2
        width: Math.min(words.implicitWidth + 2 * Theme.space10, parent.width - x)
        height: Theme.control
        radius: Theme.radiusControl
        color: more.lit ? Theme.accentFill : more.current ? Theme.selectionInactive : press.pressed ? Theme.press : hover.hovered ? Theme.hover : Theme.none

        Label {
            id: words

            objectName: "listMoreText"
            x: Theme.space10
            width: parent.width - 2 * x
            anchors.verticalCenter: parent.verticalCenter
            weight: Theme.weightMedium
            color: more.lit ? Theme.accentOn : more.current ? Theme.text : Theme.accent
            elide: Text.ElideRight
            text: more.text
            Accessible.ignored: true
        }

        FocusRing {
            shown: more.current && more.focusShown
            inside: true
            onAccent: more.lit
        }
        HoverHandler {
            id: hover
        }
        TapHandler {
            id: press

            onTapped: more.unfoldRequested()
        }
    }

    Accessible.role: Accessible.Button
    Accessible.name: text
    Accessible.onPressAction: more.unfoldRequested()
}
