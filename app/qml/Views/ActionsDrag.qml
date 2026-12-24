import QtQuick
import QtQuick.Effects
import MyMail

// Dragging messages to a folder (DESIGN §3.12): the label that follows the pointer and names what a
// drop would do. It lies over the whole window and only draws; whoever starts the drag moves it
// with `follow`, and `folderAt` says which row of the folder pane is under a point (-1 for none).
// The core decides whether the row takes the messages and what is said (`actions.dropText`).
Item {
    id: drag

    required property var actions
    // function(point in this item): int
    required property var folderAt

    property bool active: false
    property point at
    // The folder row that would take them, -1 for none; FolderRow lights up with it.
    property int targetRow: -1
    readonly property string text: active ? (targetRow >= 0 ? actions.dropText(targetRow) : actions.dragText) : ""

    function begin(point: point) {
        actions.beginDrag()
        active = true
        follow(point)
    }

    function follow(point: point) {
        if (!active)
            return
        at = point
        const row = folderAt(point)
        targetRow = row >= 0 && actions.canDrop(row) ? row : -1
    }

    // The button was let go: the messages move, or nothing happens when no folder takes them.
    function drop() {
        if (!active)
            return
        const row = targetRow
        cancel()
        if (row >= 0)
            actions.dropOn(row)
    }

    // Esc, or the drag was taken away.
    function cancel() {
        if (!active)
            return
        active = false
        targetRow = -1
        actions.endDrag()
    }

    enabled: false

    RectangularShadow {
        visible: label.visible
        anchors.fill: label
        radius: label.radius
        offset: Qt.vector2d(Theme.shadowPopupOffsetX, Theme.shadowPopupOffsetY)
        blur: Theme.shadowPopupBlur
        color: Theme.shadowPopupColor
    }

    Rectangle {
        id: label

        objectName: "dragLabel"
        visible: drag.active && drag.text.length > 0
        // Beside the pointer, and never outside the window.
        x: Math.max(0, Math.min(drag.width - width, drag.at.x + Theme.dragLabelOffset))
        y: Math.max(0, Math.min(drag.height - height, drag.at.y + Theme.dragLabelOffset))
        width: Math.min(words.x + words.implicitWidth + Theme.space12, drag.width / 2)
        height: Theme.controlLg
        radius: Theme.radiusFloating
        color: Theme.raised
        border.width: Theme.borderWidth
        border.color: Theme.borderStrong

        Icon {
            x: Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            glyph: "move"
        }

        MatchText {
            id: words

            objectName: "dragText"
            x: Theme.space12 + Theme.icon + Theme.space8
            width: parent.width - x - Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            pixelSize: Theme.textMd
            text: drag.text
            marks: drag.targetRow >= 0 ? drag.actions.dropMarks(drag.targetRow) : ""
        }
    }

    // The keys move messages with "Move to…"; dragging is the pointer's.
    Accessible.ignored: true
}
