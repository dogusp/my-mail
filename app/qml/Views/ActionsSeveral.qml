pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The reading pane while several messages are selected (DESIGN §3.12): how many, what they are, the
// buttons that act on all of them in centred lines, and Clear selection. The core says which
// buttons there are and what they are called. In a low window it scrolls.
Flickable {
    id: pane

    required property var actions
    required property var commands

    readonly property real room: Math.min(width - 2 * Theme.space20, Theme.scaled(Theme.selectionActionsWidth))

    // The buttons, line by line, as many on each as fit: a Flow only fills from one side.
    readonly property var lines: {
        const found = []
        let line = []
        let used = 0
        for (const action of actions.severalActions) {
            const wide = Math.ceil(measure.advanceWidth(action.text)) + Theme.icon + Theme.space8 + 2 * Theme.space16
            if (line.length > 0 && used + Theme.space8 + wide > room) {
                found.push(line)
                line = []
                used = 0
            }
            used += (line.length > 0 ? Theme.space8 : 0) + wide
            line.push(action)
        }
        if (line.length > 0)
            found.push(line)
        return found
    }

    contentWidth: width
    contentHeight: Math.max(height, column.implicitHeight + 2 * Theme.space20)
    interactive: contentHeight > height
    boundsBehavior: Flickable.StopAtBounds
    clip: true

    // "Flag" becomes "Clear flag", and all the buttons are made anew.
    KeyboardKeeper { place: column }

    FontMetrics {
        id: measure

        font.family: Theme.fontFamily
        font.pixelSize: Theme.buttonSmallFont
        font.weight: Theme.buttonSmallWeight
    }

    Column {
        id: column

        x: Theme.space20
        y: Math.max(Theme.space20, Math.round((pane.contentHeight - Theme.emptyStateLift - height) / 2))
        width: pane.width - 2 * Theme.space20
        spacing: Theme.space8

        Label {
            objectName: "severalTitle"
            width: parent.width
            horizontalAlignment: Text.AlignHCenter
            textStyle: Label.Title
            text: pane.actions.severalText
            wrapMode: Text.Wrap
            Accessible.role: Accessible.Heading
        }

        Label {
            objectName: "severalNote"
            width: parent.width
            bottomPadding: Theme.space8
            horizontalAlignment: Text.AlignHCenter
            textStyle: Label.Md
            tone: Label.Muted
            text: pane.actions.severalNote
            wrapMode: Text.Wrap
        }

        Repeater {
            model: pane.lines

            Row {
                id: line

                required property var modelData

                anchors.horizontalCenter: parent ? parent.horizontalCenter : undefined
                spacing: Theme.space8

                Repeater {
                    model: line.modelData

                    Button {
                        required property var modelData

                        objectName: "several-" + modelData.command
                        implicitHeight: Theme.selectionActionHeight
                        leftPadding: Theme.space16
                        rightPadding: Theme.space16
                        size: Button.Small
                        iconName: modelData.icon
                        text: modelData.text
                        shortcut: modelData.keys
                        onClicked: pane.commands.run(modelData.command)
                        onActiveFocusChanged: if (activeFocus) pane.reveal(this)
                    }
                }
            }
        }

        Item {
            anchors.horizontalCenter: parent.horizontalCenter
            implicitWidth: clear.implicitWidth + Theme.space2 + clearKeys.width
            implicitHeight: clear.implicitHeight + Theme.space8

            TextButton {
                id: clear

                objectName: "severalClear"
                anchors.bottom: parent.bottom
                text: "Clear selection"
                shortcut: "Esc"
                onClicked: pane.actions.clearSelection()
                onActiveFocusChanged: if (activeFocus) pane.reveal(this)
            }

            Kbd {
                id: clearKeys

                anchors.left: clear.right
                anchors.leftMargin: Theme.space2
                anchors.verticalCenter: clear.verticalCenter
                keys: "Esc"
            }
        }
    }

    // Keeps the focused button on screen when the pane scrolls.
    function reveal(item: Item) {
        const top = item.mapToItem(contentItem, 0, 0).y
        contentY = Math.max(0, Math.min(contentHeight - height,
            Math.max(top + item.height + Theme.space8 - height, Math.min(contentY, top - Theme.space8))))
    }

    Accessible.role: Accessible.Pane
    Accessible.name: actions.severalText
}
