import QtQuick
import MyMail

// Says that a message's pictures were blocked, and lets them in: this once, or always from this
// sender (DESIGN §3.1). Or that there were too many (`missing`, as the core says it), and shows them where
// that helps. In a narrow pane the buttons go under the words.
Rectangle {
    id: bar

    // Whose pictures "Always for…" lets in: a first name, or the address. Empty when the sender may
    // not be who the message says: then only this once is offered.
    required property string from
    // "" for blocked pictures; "askable", "full" or "files" when there was no room.
    required property string missing

    // They never load, whatever is allowed: the message came encrypted.
    property bool never: false

    signal onceRequested()
    signal alwaysRequested()
    signal showRequested()

    readonly property bool stacked: actions.visible && words.x + words.implicitWidth + Theme.space10
                                    + actions.oneLine + Theme.space4 > width

    implicitHeight: stacked ? words.height + actions.height + 3 * Theme.space4
                            : Math.max(words.height, actions.visible ? actions.height : 0) + 2 * Theme.space4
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
        text: bar.never ? "Pictures from the internet are never shown in encrypted mail. Attached pictures are."
              : bar.missing.length === 0 ? "Pictures blocked to protect your privacy."
              : "Some pictures are not shown because there are too many."
                + (bar.missing === "files" ? " They are among the files." : "")
    }

    Flow {
        id: actions

        readonly property real oneLine: once.implicitWidth
                                         + (always.visible ? spacing + always.implicitWidth : 0)

        // Under the words; not read from `x`, which follows the width.
        readonly property real indent: words.x - once.leftPadding

        visible: !bar.never && (bar.missing.length === 0 || bar.missing === "askable")
        spacing: Theme.space10
        width: Math.min(oneLine, bar.width - Theme.space4 - (bar.stacked ? indent : 0))
        x: bar.stacked ? indent : bar.width - width - Theme.space4
        y: bar.stacked ? words.y + words.height + Theme.space4 : Theme.space4

        ToolbarButton {
            id: once

            objectName: "picturesOnce"
            text: bar.missing.length === 0 ? "Show once" : "Show them"
            onClicked: bar.missing.length === 0 ? bar.onceRequested() : bar.showRequested()
        }

        ToolbarButton {
            id: always

            objectName: "picturesAlways"
            visible: bar.missing.length === 0 && bar.from.length > 0
            width: Math.min(implicitWidth, actions.width)
            text: "Always for " + bar.from
            onClicked: bar.alwaysRequested()
        }
    }

    Accessible.role: Accessible.AlertMessage
    Accessible.name: words.text
}
