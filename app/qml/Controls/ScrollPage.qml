import QtQuick
import QtQuick.Templates as T
import MyMail

// A page that scrolls when it is higher than its place, with a scroll bar at its edge. What the
// keyboard goes to inside `followed` is always brought on screen, and from any button in it the keys that a button has no use for
// scroll it: Up, Down, Page Up, Page Down, Home and End (`scrollWith`, for whoever has buttons beside it).
Flickable {
    id: page

    required property Item followed
    // The scroll bar stays while there is more than fits.
    property bool barLasts: false
    // What stands over the lower end of what is seen, and how much of that it takes: it is always in sight itself.
    property Item steady: null
    property real covered: 0
    // What is seen above what the keyboard goes to.
    property real lead: Theme.space12

    function bringIntoSight(item: Item) {
        const top = item.mapToItem(contentItem, 0, 0).y
        const seen = height - covered
        if (item.height > seen || top - lead < contentY)
            contentY = Math.max(0, Math.min(contentHeight - height, top - lead))
        else if (top + item.height + Theme.space12 > contentY + seen)
            contentY = Math.min(Math.max(0, contentHeight - height), top + item.height + Theme.space12 - seen)
    }

    // Somebody is writing: the field leaves the keys it has no use for (Up and Down in a single line, or at the ends of a text) to what is
    // around it, and the page is not to move under the words. A text that is only read scrolls.
    function isWriting(): bool {
        const line = focused as TextInput
        const text = focused as TextEdit
        return line !== null && !line.readOnly || text !== null && !text.readOnly
    }

    // How far a key goes; 0 for one that means nothing here.
    function stepOf(event: var): real {
        if (isWriting())
            return 0
        if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
            return 0
        const far = Math.max(Theme.space40, height - covered - Theme.space40)
        return { [Qt.Key_Up]: -Theme.space40, [Qt.Key_Down]: Theme.space40, [Qt.Key_PageUp]: -far, [Qt.Key_PageDown]: far,
                 [Qt.Key_Home]: -contentHeight, [Qt.Key_End]: contentHeight }[event.key] ?? 0
    }

    // Whether anything moved.
    function scrollBy(distance: real): bool {
        const from = contentY
        contentY = Math.max(0, Math.min(Math.max(0, contentHeight - height), from + distance))
        return contentY !== from
    }

    // At its end a key is anybody's again.
    function scrollWith(event: var): bool {
        return scrollBy(stepOf(event))
    }

    Keys.onPressed: (event) => event.accepted = page.scrollWith(event)

    readonly property Item focused: Window.activeFocusItem
    onFocusedChanged: follow()
    function follow() {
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
