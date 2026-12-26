import QtQuick
import MyMail

// The bar over the list while several messages are selected, in place of the filter chips (DESIGN
// §3.12): a box that takes all of them or none, how many there are, "Select all 214" while there
// are more, and Clear. As tall as the chips, so the list does not move.
FocusScope {
    id: bar

    required property var actions

    readonly property int box: actions.everything ? CheckMark.On : actions.count > 0 ? CheckMark.Some : CheckMark.Off

    // "Select all 214" goes once all are: the box says that they are.
    KeyboardKeeper {
        place: bar
        nearby: false
        onLeft: (reason) => {
            if (bar.visible)
                all.forceActiveFocus(reason)
        }
    }

    implicitHeight: Theme.controlSm + Theme.space10

    // At large text in a narrow list not everything fits: how many there are comes first, and the
    // box in front takes all of them too.
    readonly property bool roomForAll: all.width + Theme.space10 + count.implicitWidth + selectAll.implicitWidth
                                       + clear.width <= line.width - all.x

    Item {
        id: line

        anchors.left: parent.left
        anchors.right: parent.right
        anchors.leftMargin: Theme.space18
        anchors.rightMargin: Theme.space10
        height: Theme.controlSm

        CheckBox {
            id: all

            objectName: "selectionBox"
            // Over the rows' own boxes, which stand where the avatars were.
            x: Theme.messageRowAvatar > 0 ? 0 : -Theme.space8
            anchors.verticalCenter: parent.verticalCenter
            implicitWidth: Theme.avatarSm
            targetSize: Theme.avatarSm
            implicitHeight: Theme.controlSm
            focus: true
            value: bar.box
            text: bar.box === CheckMark.On ? "Clear selection" : "Select all"
            onToggleRequested: bar.actions.everything ? bar.actions.clearSelection() : bar.actions.selectAll()
        }

        Label {
            id: count

            objectName: "selectionCount"
            anchors.left: all.right
            anchors.leftMargin: Theme.space10
            anchors.right: selectAll.visible ? selectAll.left : clear.left
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Md
            weight: Theme.weightSemiBold
            text: bar.actions.selectedText
            elide: Text.ElideRight
        }

        TextButton {
            id: selectAll

            objectName: "selectionAll"
            anchors.right: clear.left
            anchors.verticalCenter: parent.verticalCenter
            visible: bar.actions.selectAllText.length > 0 && bar.roomForAll
            small: true
            text: bar.actions.selectAllText
            shortcut: "Ctrl+A"
            onClicked: bar.actions.selectAll()
        }

        TextButton {
            id: clear

            objectName: "selectionClear"
            anchors.right: parent.right
            anchors.verticalCenter: parent.verticalCenter
            small: true
            text: "Clear"
            shortcut: "Esc"
            onClicked: bar.actions.clearSelection()
        }
    }

    Accessible.role: Accessible.ToolBar
    Accessible.name: "Selection"
}
