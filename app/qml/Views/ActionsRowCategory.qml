import QtQuick
import MyMail

// A message's category in its row of the list (DESIGN §3.13): the dot and name of the first, "+1"
// for the others, before the preview. The row's own sentence names them for screen readers.
Row {
    id: mark

    property string name
    property string colour
    property int others: 0
    // The row is a chosen one: in the window in front it is filled with `accentFill`.
    property bool filled: false
    property bool onAccent: false
    // The most its words take from the preview.
    property real maximumWidth: Theme.listPaneMin / 3

    visible: name.length > 0
    spacing: Theme.categoryDotGap

    CategoryDot {
        id: dot

        anchors.verticalCenter: parent.verticalCenter
        size: Theme.categoryDotRow
        colour: mark.colour
        onAccent: mark.onAccent
    }

    AnyScriptLabel {
        objectName: "rowCategoryName"
        anchors.verticalCenter: parent.verticalCenter
        width: Math.min(implicitWidth, mark.maximumWidth)
        textStyle: Label.Sm
        weight: Theme.weightMedium
        tone: mark.onAccent ? Label.AccentOn : Label.Soft
        text: mark.name
        elide: Text.ElideRight
        horizontalAlignment: Text.AlignLeft
    }

    Label {
        objectName: "rowCategoryOthers"
        anchors.verticalCenter: parent.verticalCenter
        visible: mark.others > 0
        textStyle: Label.Sm
        tone: mark.onAccent ? Label.AccentOn : mark.filled ? Label.Soft : Label.Muted
        text: "+" + mark.others
    }

    Accessible.ignored: true
}
