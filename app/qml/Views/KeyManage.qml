pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// One's own key (DESIGN §3.41): when it was made, its backup, its end and the older ones, with what can be done.
KeyStep {
    id: step

    firstItem: closeButton

    Label {
        objectName: "keyMessage"
        visible: text.length > 0
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: step.keys.message
    }

    Column {
        width: parent.width

        Repeater {
            // Lines that change stay the same items, so the keyboard stays on the button that was pressed.
            model: step.keys.lines.length

            Column {
                id: line

                required property int index
                readonly property var modelData: step.keys.lines[index]
                                                 ?? { lineId: "", name: "", text: "", action: "", groups: [], spoken: [] }

                objectName: "keyRow"
                width: parent ? parent.width : 0

                Rectangle {
                    visible: line.index === 0
                    width: parent.width
                    height: Theme.borderWidth
                    color: Theme.border
                }

                Item {
                    width: parent.width
                    implicitHeight: Math.max(words.height, action.height) + 2 * Theme.space6

                    Column {
                        id: words

                        anchors.verticalCenter: parent.verticalCenter
                        width: parent.width - (action.visible ? action.width + Theme.space8 : 0)

                        Label {
                            id: name

                            objectName: "keyRowName"
                            visible: text.length > 0
                            width: parent.width
                            horizontalAlignment: Text.AlignLeft
                            textStyle: Label.Base
                            wrapMode: Text.Wrap
                            text: line.modelData.name
                        }

                        Label {
                            objectName: "keyRowText"
                            visible: text.length > 0
                            width: parent.width
                            horizontalAlignment: Text.AlignLeft
                            textStyle: Label.Sm
                            tone: Label.Muted
                            wrapMode: Text.Wrap
                            text: line.modelData.text
                        }
                    }

                    TextButton {
                        id: action

                        objectName: "keyRowAction"
                        anchors.right: parent.right
                        anchors.verticalCenter: parent.verticalCenter
                        visible: text.length > 0
                        enabled: !step.keys.busy
                        text: line.modelData.action
                        Accessible.name: line.modelData.name.length > 0 ? text + ", " + line.modelData.name : text
                        onClicked: step.keys.press(line.modelData.lineId)
                    }
                }

                KeyGroups {
                    visible: line.modelData.groups.length > 0
                    width: parent.width
                    groups: line.modelData.groups
                    spoken: line.modelData.spoken
                }

                Item {
                    visible: line.modelData.groups.length > 0
                    width: parent.width
                    implicitHeight: Theme.space10
                }

                Rectangle {
                    width: parent.width
                    height: Theme.borderWidth
                    color: Theme.border
                }
            }
        }
    }

    KeyWait {
        keys: step.keys
    }

    buttons: [
        Button {
            id: remove

            objectName: "keyRemove"
            iconName: "delete"
            enabled: !step.keys.busy
            text: "Remove…"
            onClicked: step.keys.askToRemove()
        },
        Item {
            // The room between: Close stands at the other end.
            implicitWidth: Math.max(0, parent.width - remove.width - closeButton.width - 2 * Theme.space8)
            implicitHeight: 1
        },
        Button {
            id: closeButton

            objectName: "keyClose"
            text: "Close"
            onClicked: step.cancelled()
        }
    ]
}
