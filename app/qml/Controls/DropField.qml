import QtQuick
import MyMail

// A place to drop one file on (DESIGN §2.16): 1 px dashed `borderStrong`, radius 8, padding 14, its words,
// and a button that does the same. While a file is over it, it has the `selection` fill.
Item {
    id: field

    property string text: "Drop the file here"
    property string buttonText: "Choose the file…"
    readonly property alias button: choose
    // A file is over it. The tests set it: they can hold none.
    property bool taking: drop.containsDrag

    signal dropped(string url)
    signal chooseRequested()

    implicitWidth: Theme.signInCardWidth
    implicitHeight: content.height + 2 * Theme.space14

    Rectangle {
        anchors.fill: parent
        radius: Theme.radiusCard
        color: field.taking ? Theme.selection : Theme.none
    }

    DashedFrame {
        objectName: "dropFrame"
        anchors.fill: parent
        // A contrast theme has no pale fill.
        line: Theme.contrast && field.taking ? Theme.contrastFrame : Theme.borderWidth
        dash: Theme.space4
    }

    Flow {
        id: content

        x: Theme.space14
        y: Theme.space14
        width: parent.width - 2 * Theme.space14
        spacing: Theme.space12

        Label {
            height: Math.max(implicitHeight, choose.height)
            verticalAlignment: Text.AlignVCenter
            textStyle: Label.Base
            tone: Label.Soft
            text: field.text
        }

        Button {
            id: choose

            objectName: "chooseFile"
            size: Button.Compact
            text: field.buttonText
            onClicked: field.chooseRequested()
        }
    }

    DropArea {
        id: drop

        anchors.fill: parent
        onEntered: (drag) => drag.accepted = drag.hasUrls && drag.urls.length === 1
        onDropped: (event) => {
            if (!event.hasUrls)
                return
            event.accept(Qt.CopyAction)
            field.dropped(event.urls[0].toString())
        }
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: text
}
