import QtQuick
import MyMail

// Over a message in Junk Email (DESIGN §3.12): that its links and pictures are off, and the way out
// of there. The core has already turned them off; this only says so.
Rectangle {
    id: bar

    signal notJunkRequested()

    readonly property bool stacked: words.x + words.implicitWidth + Theme.space10 + button.width + Theme.space4 > width

    implicitHeight: stacked ? words.height + button.height + 3 * Theme.space4
                            : Math.max(words.height, button.height) + 2 * Theme.space4
    radius: Theme.radiusControl
    color: Theme.selectionInactive

    Icon {
        x: Theme.space12
        y: words.y + Math.round((Theme.control - height) / 2)
        glyph: "block"
        color: Theme.textSoft
    }

    Label {
        id: words

        objectName: "junkText"
        x: Theme.space12 + Theme.icon + Theme.space10
        y: Theme.space4
        width: Math.min(implicitWidth, bar.width - x - Theme.space12)
        height: Math.max(Theme.control, implicitHeight)
        verticalAlignment: Text.AlignVCenter
        wrapMode: Text.Wrap
        textStyle: Label.Md
        tone: Label.Soft
        text: "This is in Junk Email. Links and pictures are off."
    }

    ToolbarButton {
        id: button

        objectName: "junkNot"
        x: bar.stacked ? words.x - leftPadding : bar.width - width - Theme.space4
        y: bar.stacked ? words.y + words.height + Theme.space4 : Theme.space4
        text: "Not junk"
        onClicked: bar.notJunkRequested()
    }

    Accessible.role: Accessible.AlertMessage
    Accessible.name: words.text
}
