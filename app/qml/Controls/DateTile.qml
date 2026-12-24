import QtQuick
import MyMail

// A day as a small calendar leaf (DESIGN §3.1, the invitation card): 46 wide, the month on
// `selection`, the day and the weekday under it. The words come from the core. Decorative for
// screen readers: the text beside it says the whole date.
Rectangle {
    id: tile

    required property string month
    required property string day
    required property string weekday

    implicitWidth: Theme.scaled(Theme.dateTileWidth)
    implicitHeight: column.implicitHeight + 2 * Theme.borderWidth
    radius: Theme.radiusControl
    color: Theme.none

    Column {
        id: column

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.top: parent.top
        anchors.margins: Theme.borderWidth

        Rectangle {
            objectName: "monthStrip"
            width: parent.width
            height: monthText.implicitHeight + 2 * Theme.space2
            topLeftRadius: tile.radius - Theme.borderWidth
            topRightRadius: topLeftRadius
            color: Theme.selection
            border.width: Theme.contrast ? Theme.borderWidth : 0
            border.color: Theme.borderStrong

            Label {
                id: monthText

                anchors.centerIn: parent
                textStyle: Label.Xs
                weight: Theme.weightSemiBold
                text: tile.month
                Accessible.ignored: true
            }
        }

        Label {
            width: parent.width
            topPadding: Theme.space2
            horizontalAlignment: Text.AlignHCenter
            textStyle: Label.Title
            text: tile.day
            Accessible.ignored: true
        }

        Label {
            width: parent.width
            bottomPadding: Theme.space4
            horizontalAlignment: Text.AlignHCenter
            textStyle: Label.Xs
            weight: Theme.weightRegular
            tone: Label.Muted
            text: tile.weekday
            Accessible.ignored: true
        }
    }

    // The outline is drawn last, over the month's fill.
    Rectangle {
        anchors.fill: parent
        radius: tile.radius
        color: Theme.none
        border.width: Theme.borderWidth
        border.color: Theme.border
    }

    Accessible.ignored: true
}
