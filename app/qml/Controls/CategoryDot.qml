import QtQuick
import MyMail

// The dot of a category (DESIGN §3.13, §2.13): one of Outlook's 25 colours, in the theme's own
// shade. `colour` is the core's name for it ("red" … "dark-grey"); an empty or unknown one (a
// category without a colour) is a ring in `muted`. The category's name always stands beside it.
Rectangle {
    id: dot

    property string colour
    property int size: Theme.categoryDot

    readonly property var shades: ({
        "red": Theme.categoryRed, "orange": Theme.categoryOrange, "brown": Theme.categoryBrown,
        "yellow": Theme.categoryYellow, "green": Theme.categoryGreen, "teal": Theme.categoryTeal,
        "olive": Theme.categoryOlive, "blue": Theme.categoryBlue, "purple": Theme.categoryPurple,
        "cranberry": Theme.categoryCranberry, "steel": Theme.categorySteel, "grey": Theme.categoryGrey,
        "black": Theme.categoryBlack, "dark-red": Theme.categoryDarkRed,
        "dark-orange": Theme.categoryDarkOrange, "dark-brown": Theme.categoryDarkBrown,
        "dark-yellow": Theme.categoryDarkYellow, "dark-green": Theme.categoryDarkGreen,
        "dark-teal": Theme.categoryDarkTeal, "dark-olive": Theme.categoryDarkOlive,
        "dark-blue": Theme.categoryDarkBlue, "dark-purple": Theme.categoryDarkPurple,
        "dark-cranberry": Theme.categoryDarkCranberry, "dark-steel": Theme.categoryDarkSteel,
        "dark-grey": Theme.categoryDarkGrey
    })
    // On the `accentFill` of a chosen message: with a 1 px ring in `accentOn` round it.
    property bool onAccent: false
    readonly property bool known: shades[colour] !== undefined

    implicitWidth: size
    implicitHeight: size
    radius: width / 2
    color: known ? shades[colour] : Theme.none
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
