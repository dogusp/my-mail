pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import MyMail

// The lines of a card (`AddAccount.lines`): the two servers in a box with their encryption (DESIGN §3.34), what
// is being checked with how far it is, or a list of what something means.
Column {
    id: list

    required property var lines
    // Names of servers stand in a box, with the domain in 600.
    readonly property bool boxed: lines.some(line => line.state === "encrypted" || line.state === "network")
    readonly property bool checks: !boxed && lines.some(line => line.state.length > 0)

    spacing: boxed ? 0 : Theme.space8

    Rectangle {
        width: parent.width
        visible: list.boxed
        implicitHeight: box.height + 2 * Theme.roomyBoxPaddingVertical
        radius: Theme.radiusCard
        color: Theme.window
        border.width: Theme.borderWidth
        border.color: Theme.border

        Column {
            id: box

            x: Theme.roomyBoxPaddingHorizontal
            y: Theme.roomyBoxPaddingVertical
            width: parent.width - 2 * x
            spacing: Theme.space8

            Repeater {
                model: list.boxed ? list.lines : []
                delegate: Line {}
            }
        }
    }

    Repeater {
        model: list.boxed ? [] : list.lines
        delegate: Line {}
    }

    component Line: Item {
        id: line

        required property int index
        required property var modelData
        readonly property string standing: modelData.state
        readonly property color ink: standing === "done" || standing === "encrypted" ? Theme.positive : Theme.muted

        objectName: "line" + index
        width: parent?.width ?? 0
        implicitHeight: Math.max(words.height, word.height)

        // How far it is, or the dot of a list.
        Item {
            id: sign

            y: Math.round((Theme.textBaseLine - height) / 2)
            width: list.boxed ? 0 : Theme.icon
            height: Theme.icon

            Spinner {
                anchors.centerIn: parent
                visible: line.standing === "running"
                running: visible
            }
            Icon {
                objectName: "lineDone"
                anchors.centerIn: parent
                glyph: !list.boxed && line.standing === "done" ? "check" : ""
                color: Theme.positive
            }
            Rectangle {
                anchors.centerIn: parent
                visible: !list.boxed && (line.standing === "waiting" || line.standing.length === 0)
                width: Theme.space4
                height: Theme.space4
                radius: height / 2
                color: Theme.muted
            }
        }

        RowLayout {
            id: words

            x: sign.width + (list.boxed ? 0 : Theme.space10)
            width: Math.max(0, (word.visible ? word.x - Theme.space12 : line.width) - x)
            spacing: list.boxed ? Theme.space12 : 0

            Label {
                Layout.preferredWidth: list.boxed ? Theme.scaled(Theme.settingWordsLeast / 3) : -1
                Layout.fillWidth: !list.boxed
                Layout.alignment: Qt.AlignTop
                textStyle: Label.Base
                tone: list.boxed ? Label.Muted : line.standing === "waiting" ? Label.Muted : Label.Soft
                wrapMode: Text.Wrap
                text: line.modelData.label
                Accessible.ignored: true
            }

            // The name wraps between its two parts and inside each when it is long; nothing of it is cut off.
            Flow {
                Layout.fillWidth: true
                visible: line.modelData.strong.length > 0

                Label {
                    objectName: "serverBefore"
                    width: Math.min(implicitWidth, parent.width)
                    visible: text.length > 0
                    textStyle: Label.Base
                    wrapMode: Text.WrapAnywhere
                    text: line.modelData.before
                    Accessible.ignored: true
                }
                Label {
                    objectName: "serverDomain"
                    width: Math.min(implicitWidth, parent.width)
                    textStyle: Label.Base
                    weight: Theme.weightSemiBold
                    wrapMode: Text.WrapAnywhere
                    text: line.modelData.strong
                    Accessible.ignored: true
                }
            }
        }

        Row {
            id: word

            anchors.right: parent.right
            visible: line.modelData.word.length > 0
            spacing: Theme.space6

            Icon {
                anchors.verticalCenter: parent.verticalCenter
                glyph: line.standing === "encrypted" ? "lock" : list.boxed && line.standing === "done" ? "check" : ""
                size: Theme.iconInline
                color: line.ink
            }
            Label {
                objectName: "lineWord"
                textStyle: Label.Note
                tone: line.standing === "encrypted" ? Label.Positive : Label.Muted
                text: line.modelData.word
                Accessible.ignored: true
            }
        }

        Accessible.role: Accessible.ListItem
        Accessible.name: [modelData.label, modelData.before + modelData.strong, modelData.word]
                         .filter(part => part.length > 0).join(", ")
    }

    Accessible.role: Accessible.List
}
