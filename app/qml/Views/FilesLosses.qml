pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// What is missing after mail was brought in (DESIGN §3.43), a line for each. There can be a hundred thousand: the core is asked for more
// when the end comes in sight. The keyboard scrolls it.
ListView {
    id: list

    required property var files

    objectName: "filesLosses"
    clip: true
    activeFocusOnTab: true
    keyNavigationEnabled: false
    boundsBehavior: Flickable.StopAtBounds
    acceptedButtons: Qt.NoButton
    interactive: contentHeight > height
    highlightMoveDuration: 0
    // No rows made ahead: a list that gets shorter than the row being made next has Qt look for a row that is gone.
    cacheBuffer: 0
    currentIndex: 0
    T.ScrollBar.vertical: ScrollBar {}

    onAtYEndChanged: if (atYEnd) Qt.callLater(ask)
    onCountChanged: if (atYEnd) Qt.callLater(ask)
    function ask() {
        if (atYEnd && count > 0)
            files.moreLosses()
    }

    function go(row: int) {
        currentIndex = Math.max(0, Math.min(count - 1, row))
        positionViewAtIndex(currentIndex, ListView.Contain)
    }

    Keys.onPressed: (event) => {
        const page = Math.max(1, Math.floor(height / (currentItem?.height ?? Theme.controlMd)) - 1)
        const steps = { [Qt.Key_Up]: -1, [Qt.Key_Down]: 1, [Qt.Key_PageUp]: -page, [Qt.Key_PageDown]: page }
        if (event.key in steps)
            go(currentIndex + steps[event.key])
        else if (event.key === Qt.Key_Home)
            go(0)
        else if (event.key === Qt.Key_End)
            go(count - 1)
        else
            return
        event.accepted = true
    }

    delegate: Item {
        id: row

        required property int index
        required property string name
        required property bool heading

        objectName: "filesLoss" + index
        width: ListView.view.width
        implicitHeight: words.implicitHeight + 2 * Theme.space4
        focus: ListView.isCurrentItem

        AnyScriptLabel {
            id: words

            x: Theme.space8
            width: parent.width - 2 * x
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Note
            weight: row.heading ? Theme.weightSemiBold : Theme.weightRegular
            tone: row.heading ? Label.Normal : Label.Soft
            wrapMode: Text.Wrap
            text: row.name
            Accessible.ignored: true
        }
        FocusRing {
            shown: row.activeFocus
            inside: true
            targetRadius: Theme.radiusControl
        }

        Accessible.role: heading ? Accessible.Heading : Accessible.ListItem
        Accessible.name: name
        Accessible.focusable: true
    }

    Accessible.role: Accessible.List
    Accessible.name: "What is missing"
}
