import QtQuick
import QtQuick.Templates as T
import MyMail

// A page that scrolls when it is higher than its place, with a scroll bar at its edge. What the
// keyboard goes to inside `followed` is always brought on screen.
Flickable {
    id: page

    required property Item followed
    // The scroll bar stays while there is more than fits.
    property bool barLasts: false
    // What stands over the lower end of what is seen, and how much of that it takes: it is always in sight itself.
    property Item steady: null
    property real covered: 0

    function bringIntoSight(item: Item) {
        const top = item.mapToItem(contentItem, 0, 0).y
        const seen = height - covered
        if (item.height > seen || top - Theme.space12 < contentY)
            contentY = Math.max(0, Math.min(contentHeight - height, top - Theme.space12))
        else if (top + item.height + Theme.space12 > contentY + seen)
            contentY = Math.min(Math.max(0, contentHeight - height), top + item.height + Theme.space12 - seen)
    }

    readonly property Item focused: Window.activeFocusItem
    onFocusedChanged: {
        for (let owner = focused; owner; owner = owner.parent) {
            if (owner === steady)
                return
            if (owner === followed) {
                bringIntoSight(focused)
                return
            }
        }
    }

    contentWidth: width
    boundsBehavior: Flickable.StopAtBounds
    // The mouse selects and presses, the wheel and the scroll bar scroll; touch still flicks.
    acceptedButtons: Qt.NoButton
    interactive: contentHeight > height
    clip: true
    // Shorter now: never past its end.
    onContentHeightChanged: if (contentY > contentHeight - height && !moving) contentY = Math.max(0, contentHeight - height)

    T.ScrollBar.vertical: ScrollBar {
        objectName: "pageScrollBar"
        lasting: page.barLasts
    }
}
