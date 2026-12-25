import QtQuick
import MyMail

// The dot of a category (DESIGN §3.13, §2.13): one of Outlook's 25 colours, in the theme's own
// shade. `colour` is the core's name for it ("red" … "dark-grey"); an empty or unknown one (a
// category without a colour) is a ring in `muted`. The category's name always stands beside it.
Rectangle {
    id: dot

    property string colour
    property int size: Theme.categoryDot

    // On the `accentFill` of a chosen message: with a 1 px ring in `accentOn` round it.
    property bool onAccent: false
    // It stands for the colour itself, where one is chosen.
    property bool sample: false
    readonly property bool known: Theme.categoryShades[colour] !== undefined

    implicitWidth: size
    implicitHeight: size
    radius: width / 2
    // The name beside it says it in a contrast theme; only where a colour is chosen it is shown there too.
    color: !known ? Theme.none : Theme.contrast && !sample ? onAccent ? Theme.accentOn : Theme.text : Theme.categoryShades[colour]
    border.width: known ? 0 : Theme.checkBoxLine
    border.color: onAccent ? Theme.accentOn : Theme.muted

    Rectangle {
        objectName: "dotRing"
        visible: dot.onAccent && dot.known
        anchors.fill: parent
        anchors.margins: -border.width
        radius: width / 2
        color: Theme.none
        border.width: Theme.borderWidth
        border.color: Theme.accentOn
    }

    Accessible.ignored: true
}
