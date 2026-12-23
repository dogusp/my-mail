import QtQuick
import MyMail

// What can be done with the link the cursor is in (DESIGN §3.2): its address, which opens it, Edit,
// Copy and Remove. It floats under the line and leaves the focus in the text, where Ctrl+K edits the
// link too.
Item {
    id: bar

    required property string target
    property real maximumWidth: Infinity

    signal openRequested()
    signal editRequested()
    signal copyRequested()
    signal removeRequested()

    readonly property real buttonsWidth: buttons.width + Theme.space12 + Theme.space4 + Theme.space8

    width: Math.min(maximumWidth, address.implicitWidth + buttonsWidth)
    height: Theme.control + 2 * Theme.space4

    FloatingSurface {
        anchors.fill: parent
    }

    LinkButton {
        id: address

        objectName: "linkAddress"
        x: Theme.space12
        width: bar.width - bar.buttonsWidth
        anchors.verticalCenter: parent.verticalCenter
        focusPolicy: Qt.NoFocus
        text: Editor.shownLink(bar.target)
        onClicked: bar.openRequested()
        Accessible.description: "Open " + bar.target
    }

    Row {
        id: buttons

        anchors.right: parent.right
        anchors.rightMargin: Theme.space4
        anchors.verticalCenter: parent.verticalCenter
        spacing: Theme.space2

        ToolbarButton {
            objectName: "linkEdit"
            focusPolicy: Qt.NoFocus
            text: "Edit"
            shortcut: "Ctrl+K"
            onClicked: bar.editRequested()
        }
        ToolbarButton {
            objectName: "linkCopy"
            focusPolicy: Qt.NoFocus
            text: "Copy"
            onClicked: bar.copyRequested()
        }
        ToolbarButton {
            objectName: "linkRemove"
            focusPolicy: Qt.NoFocus
            text: "Remove link"
            onClicked: bar.removeRequested()
        }
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: "Link"
}
