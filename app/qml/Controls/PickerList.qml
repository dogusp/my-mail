import QtQuick
import QtQuick.Templates as T
import MyMail

// The list of a picker or of the palette (DESIGN §3.13): only the rows on screen exist, however
// many there are. The focus stays in the field above, which passes its keys to `press`; which row
// is marked is the owner's (`markedRow`), and so is what the arrows skip.
ListView {
    id: list

    // An object of the core with `markedRow`, `markedText` and `moveMark(step)`.
    required property var picker
    // The most it grows to before it scrolls.
    property real maximumHeight: Theme.pickerRows * Theme.menuRowHeight

    signal chosen(int row)

    function press(event: var): bool {
        if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
            return false
        const page = Math.max(1, Math.floor(height / Theme.menuRowHeight) - 1)
        if (event.key === Qt.Key_Up)
            picker.moveMark(-1)
        else if (event.key === Qt.Key_Down)
            picker.moveMark(1)
        else if (event.key === Qt.Key_PageUp)
            picker.moveMark(-page)
        else if (event.key === Qt.Key_PageDown)
            picker.moveMark(page)
        else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && picker.markedRow >= 0)
            chosen(picker.markedRow)
        else
            return false
        event.accepted = true
        return true
    }

    function showMarked() {
        if (picker.markedRow >= 0 && picker.markedRow < count)
            positionViewAtIndex(picker.markedRow, ListView.Contain)
    }

    implicitHeight: Math.min(contentHeight, maximumHeight)
    model: picker
    spacing: Theme.menuGap
    clip: true
    interactive: contentHeight > height
    boundsBehavior: Flickable.StopAtBounds
    keyNavigationEnabled: false
    highlightFollowsCurrentItem: false
    currentIndex: -1
    reuseItems: true

    T.ScrollBar.vertical: ScrollBar {
        objectName: "pickerScrollBar"
    }

    Connections {
        target: list.picker

        function onMarkedRowChanged() {
            list.showMarked()
        }

        // The focus is in the field, so the marked row is said, not focused.
        function onMarkedTextChanged() {
            if (list.visible && list.picker.markedText.length > 0)
                list.Accessible.announce(list.picker.markedText)
        }
    }

    Accessible.role: Accessible.List
}
