import QtQuick
import MyMail

// A row of a picker or of the palette (DESIGN §3.13, §3.4): an icon (or `leading` in its place),
// the name with its found letters in 600, a grey note after it ("in Projects"), and at the far edge
// words and keys. The arrows mark one row (`marked`, the `selection` fill) while the focus stays in
// the field above; the pointer shows the `hover` overlay and a click acts. A row that cannot be
// chosen is `faint`, but what it says at the far edge (why not) stays `muted`.
Item {
    id: row

    property string iconName
    property alias leading: leadingSlot.data
    property string text
    property string marks
    property string note
    property string trailing
    property string keys
    property bool marked: false
    property bool available: true
    // How far in it starts: a folder inside another.
    property real indent: 0
    property real gap: Theme.space10
    property int rowHeight: Theme.menuRowHeight
    // What a screen reader hears when it is more than the words shown.
    property string spokenName: [text, note, trailing].filter(part => part.length > 0).join(", ")

    signal activated()

    readonly property color inkColor: available ? Theme.text : Theme.faint
    readonly property color softColor: marked ? Theme.textSoft : Theme.muted

    enabled: available
    implicitHeight: rowHeight
    implicitWidth: Theme.pickerWidth - 2 * Theme.menuPadding

    Rectangle {
        objectName: "rowMark"
        anchors.fill: parent
        radius: Theme.radiusControl
        color: row.marked ? Theme.selection
             : row.available && press.pressed ? Theme.press
             : row.available && hover.hovered ? Theme.hover : Theme.none
        border.width: Theme.contrast && row.marked ? Theme.contrastFrame : 0
        border.color: Theme.accent
    }

    Item {
        id: leadingSlot

        x: Theme.space10 + row.indent
        anchors.verticalCenter: parent.verticalCenter
        width: childrenRect.width > 0 ? childrenRect.width : 0
        height: childrenRect.height

        Icon {
            objectName: "rowIcon"
            visible: known
            glyph: row.iconName
            color: row.available ? row.softColor : Theme.faint
        }
    }

    MatchText {
        id: name

        objectName: "rowName"
        x: leadingSlot.x + leadingSlot.width + (leadingSlot.width > 0 ? row.gap : 0)
        anchors.verticalCenter: parent.verticalCenter
        // The name keeps its room before the note does.
        width: Math.min(implicitWidth, far.x - x - (far.width > 0 ? Theme.space12 : 0))
        text: row.text
        marks: row.marks
        color: row.inkColor
    }

    Text {
        objectName: "rowNote"
        anchors.left: name.right
        anchors.leftMargin: Theme.space8
        anchors.right: far.left
        anchors.rightMargin: far.width > 0 ? Theme.space12 : 0
        anchors.verticalCenter: parent.verticalCenter
        visible: width > Theme.space24
        horizontalAlignment: Text.AlignLeft
        text: row.note
        textFormat: Text.PlainText
        font.family: Theme.fontFamily
        font.pixelSize: Theme.textSm
        color: row.softColor
        elide: Text.ElideRight
    }

    Row {
        id: far

        anchors.right: parent.right
        anchors.rightMargin: Theme.space10
        anchors.verticalCenter: parent.verticalCenter
        spacing: Theme.space12

        Text {
            objectName: "rowTrailing"
            visible: text.length > 0
            anchors.verticalCenter: parent.verticalCenter
            width: Math.min(implicitWidth, row.width / 2)
            text: row.trailing
            textFormat: Text.PlainText
            font.family: Theme.fontFamily
            font.pixelSize: Theme.textSm
            color: row.softColor
            elide: Text.ElideRight
        }

        Kbd {
            objectName: "rowKeys"
            anchors.verticalCenter: parent.verticalCenter
            keys: row.keys
            soft: row.marked
            enabled: row.available
        }
    }

    HoverHandler {
        id: hover
    }

    TapHandler {
        id: press

        enabled: row.available
        onTapped: row.activated()
    }

    Accessible.role: Accessible.ListItem
    Accessible.name: spokenName
    Accessible.description: keys.length > 0 && keys !== "Enter" ? "Shortcut: " + Session.shownKeys(keys) : ""
    Accessible.selectable: available
    Accessible.selected: marked
    Accessible.onPressAction: if (available) activated()
}
