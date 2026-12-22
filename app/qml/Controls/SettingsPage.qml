import QtQuick
import QtQuick.Templates as T
import MyMail

// A page of Settings that has the dialog's whole right side (DESIGN §3.9): padding 22 28, its title in
// 20/600, the groups under it, and a scroll bar at the dialog's edge when it is higher than the
// dialog. A page inside another has `backText`, the way back to it, over its title. What is put in
// `titleSide` stands beside the title (a search field).
//
// What the keyboard goes to is always brought on screen.
Flickable {
    id: page

    property string title
    property string backText
    property alias titleSide: titleSlot.data
    default property alias content: rows.data
    property alias spacing: rows.spacing
    // What is left of the height under the content, for a page that fills it.
    readonly property real room: height - topPadding - bottomPadding
    readonly property int topPadding: Theme.settingsContentPaddingTop
    readonly property int bottomPadding: Theme.settingsContentPaddingBottom
    readonly property alias backButton: back
    readonly property alias column: rows

    signal backRequested()

    // Brings the setting on screen and the keyboard to it, with the ring round its row for a moment.
    // False when the page has no such setting.
    function reveal(settingId: string): bool {
        const row = rowOf(rows, settingId)
        if (!row)
            return false
        if (marked)
            marked.marked = false
        marked = row
        row.marked = true
        unmark.restart()
        bringIntoSight(row)
        const control = row.controlItem
        if (control)
            control.forceActiveFocus(Qt.OtherFocusReason)
        return true
    }

    property SettingRow marked: null

    function rowOf(item: Item, settingId: string): SettingRow {
        for (const child of item.children) {
            const row = child as SettingRow
            if (row ? row.settingId === settingId : false)
                return row
            const found = row ? null : rowOf(child, settingId)
            if (found)
                return found
        }
        return null
    }

    function bringIntoSight(item: Item) {
        const top = item.mapToItem(contentItem, 0, 0).y
        if (item.height > height || top - Theme.space12 < contentY)
            contentY = Math.max(0, Math.min(contentHeight - height, top - Theme.space12))
        else if (top + item.height + Theme.space12 > contentY + height)
            contentY = Math.min(Math.max(0, contentHeight - height), top + item.height + Theme.space12 - height)
    }

    Timer {
        id: unmark

        interval: Theme.settingMarkTime
        onTriggered: {
            if (page.marked)
                page.marked.marked = false
            page.marked = null
        }
    }

    readonly property Item focused: Window.activeFocusItem
    onFocusedChanged: {
        for (let owner = focused; owner; owner = owner.parent) {
            if (owner === rows) {
                bringIntoSight(focused)
                return
            }
        }
    }

    contentWidth: width
    contentHeight: Math.max(height, rows.height + topPadding + bottomPadding)
    boundsBehavior: Flickable.StopAtBounds
    // The mouse selects and presses, the wheel and the scroll bar scroll; touch still flicks.
    acceptedButtons: Qt.NoButton
    interactive: contentHeight > height
    clip: true
    // Shorter now: never past its end.
    onContentHeightChanged: if (contentY > contentHeight - height && !moving) contentY = Math.max(0, contentHeight - height)

    T.ScrollBar.vertical: ScrollBar {
        objectName: "settingsScrollBar"
    }

    Column {
        id: rows

        x: Theme.settingsContentPaddingLeft
        y: page.topPadding
        width: page.width - Theme.settingsContentPaddingLeft - Theme.settingsContentPaddingRight
        spacing: Theme.space6

        TextButton {
            id: back

            objectName: "settingsBack"
            visible: page.backText.length > 0
            x: -leftPadding
            topInset: 0
            tone: TextButton.Muted
            iconName: "chevron-left"
            iconSize: Theme.iconBack
            text: page.backText
            Accessible.name: "Back to " + page.backText
            onClicked: page.backRequested()
        }

        Item {
            width: parent.width
            implicitHeight: stacked ? heading.implicitHeight + Theme.space8 + titleSlot.height
                                    : Math.max(heading.implicitHeight, titleSlot.height)

            readonly property bool stacked: titleSlot.width > 0
                && heading.implicitWidth + Theme.space12 + titleSlot.width > width

            Label {
                id: heading

                objectName: "sectionTitle"
                width: parent.width
                y: parent.stacked ? 0 : Math.round((parent.height - height) / 2)
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Title
                wrapMode: Text.Wrap
                text: page.title
                Accessible.role: Accessible.Heading
            }

            Item {
                id: titleSlot

                x: parent.stacked ? 0 : parent.width - width
                y: parent.stacked ? heading.implicitHeight + Theme.space8 : Math.round((parent.height - height) / 2)
                width: Math.min(parent.width, childrenRect.width)
                height: childrenRect.height
            }
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: title
}
