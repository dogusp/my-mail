import QtQuick
import MyMail

// Says that a message's pictures were blocked, and lets them in: this once, or always from this
// sender (DESIGN §3.1). In a narrow pane the buttons go under the words.
Rectangle {
    id: bar

    // Whose pictures "Always for…" lets in: a first name, or the address. Empty when the sender may
    // not be who the message says: then only this once is offered.
    required property string from

    signal onceRequested()
    signal alwaysRequested()

    readonly property bool stacked: words.x + words.implicitWidth + Theme.space10 + actions.oneLine
                                    + Theme.space4 > width

    implicitHeight: stacked ? words.height + actions.height + 3 * Theme.space4
                            : Math.max(words.height, actions.height) + 2 * Theme.space4
    radius: Theme.radiusControl
    color: Theme.selectionInactive

    Icon {
        x: Theme.space12
        y: words.y + Math.round((Theme.control - height) / 2)
        glyph: "pictures-blocked"
        color: Theme.textSoft
    }

    Label {
        id: words

        objectName: "picturesText"
        x: Theme.space12 + Theme.icon + Theme.space10
        y: Theme.space4
        width: Math.min(implicitWidth, bar.width - x - Theme.space12)
        height: Math.max(Theme.control, implicitHeight)
        wrapMode: Text.Wrap
        textStyle: Label.Md
        tone: Label.Soft
        text: "Pictures blocked to protect your privacy."
    }

    Flow {
        id: actions

        readonly property real oneLine: once.implicitWidth
                                         + (always.visible ? spacing + always.implicitWidth : 0)

        spacing: Theme.space10
        width: Math.min(oneLine, bar.width - Theme.space4 - (bar.stacked ? x : 0))
        x: bar.stacked ? words.x - once.leftPadding : bar.width - width - Theme.space4
        y: bar.stacked ? words.y + words.height + Theme.space4 : Theme.space4

        ToolbarButton {
            id: once

            objectName: "picturesOnce"
            text: "Show once"
            onClicked: bar.onceRequested()
        }

        ToolbarButton {
            id: always

            objectName: "picturesAlways"
            visible: bar.from.length > 0
            width: Math.min(implicitWidth, actions.width)
            text: "Always for " + bar.from
            onClicked: bar.alwaysRequested()
        }
    }

    Accessible.role: Accessible.AlertMessage
    Accessible.name: words.text
}
