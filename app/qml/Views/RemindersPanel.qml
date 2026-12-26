pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The reminders that came while my-mail was closed, or that are left when many came at once (DESIGN §3.28), in one list at the lower left:
// a row for each with its calendar's shape, its title and when it is, "Join" where it is time, then "Show the day" and "Got it".
// The core (`Reminders`) says what is in it and leaves out what is over. It takes the keyboard from nobody; `F6` and Tab come to it.
FocusScope {
    id: panel

    required property var reminders

    readonly property bool shown: reminders.rows.length > 0
    // The one list can take the place of the other.
    readonly property string kind: reminders.kind

    // Done with it: the keyboard goes back to the view.
    signal finished()

    visible: shown
    width: Math.min(Theme.scaled(Theme.remindersWidth), (parent?.width ?? 0) - 2 * Theme.space12)
    height: Math.min(implicitHeight, (parent?.height ?? 0) - 2 * Theme.space12)
    implicitHeight: heading.height + list.contentHeight + buttons.height + 4 * Theme.space14

    onShownChanged: if (shown) Qt.callLater(panel.say)
    onKindChanged: if (shown) Qt.callLater(panel.say)
    Component.onCompleted: if (shown) Qt.callLater(panel.say)
    function say() {
        if (shown)
            Accessible.announce(reminders.title, Accessible.Polite)
    }
    function finish(act: var) {
        const focused = activeFocus
        act()
        if (focused)
            finished()
    }

    Keys.onEscapePressed: (event) => {
        event.accepted = true
        panel.finish(() => panel.reminders.gotIt())
    }

    // "Join" goes with a meeting that is over.
    KeyboardKeeper { place: panel }

    FloatingSurface {
        anchors.fill: parent
        elevation: FloatingSurface.Popup
    }
    // Nothing under it hears a press.
    MouseArea {
        anchors.fill: parent
        hoverEnabled: true
        onWheel: (wheel) => wheel.accepted = true
    }

    Label {
        id: heading

        objectName: "remindersTitle"
        x: Theme.space16
        y: Theme.space14
        width: parent.width - 2 * x
        textStyle: Label.Heading
        text: panel.reminders.title
        wrapMode: Text.Wrap
        Accessible.role: Accessible.Heading
    }

    ListView {
        id: list

        objectName: "remindersList"
        anchors.top: heading.bottom
        anchors.topMargin: Theme.space14
        anchors.bottom: buttons.top
        anchors.bottomMargin: Theme.space14
        x: Theme.space16
        width: parent.width - 2 * x
        // By their number: the times are counted down in a new list, and "Join" would lose the keyboard with each.
        model: panel.reminders.rows.length
        clip: true
        spacing: Theme.space10
        boundsBehavior: Flickable.StopAtBounds
        interactive: contentHeight > height
        keyNavigationEnabled: false

        T.ScrollBar.vertical: ScrollBar {}

        delegate: Item {
            id: row

            required property int index
            readonly property var modelData: panel.reminders.rows[index] ?? ({ title: "", time: "", shape: "", colour: "", joinable: false })

            objectName: "reminder" + index
            width: ListView.view.width
            implicitHeight: Math.max(words.height, join.visible ? join.height : 0)

            CalendarMark {
                id: mark

                y: Math.round((Theme.textBaseLine - height) / 2)
                shape: row.modelData.shape
                colour: row.modelData.colour
            }
            Column {
                id: words

                anchors.left: mark.right
                anchors.leftMargin: Theme.space8
                anchors.right: join.visible ? join.left : parent.right
                anchors.rightMargin: join.visible ? Theme.space8 : 0

                AnyScriptLabel {
                    width: parent.width
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Base
                    weight: Theme.weightMedium
                    text: row.modelData.title
                    elide: Text.ElideRight
                    maximumLineCount: 1
                    Accessible.ignored: true
                }
                Label {
                    width: parent.width
                    textStyle: Label.Sm
                    tone: Label.Muted
                    text: row.modelData.time
                    elide: Text.ElideRight
                    Accessible.ignored: true
                }
            }
            Button {
                id: join

                objectName: "reminderJoin" + row.index
                visible: row.modelData.joinable
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                variant: Button.Primary
                size: Button.Compact
                text: "Join"
                Accessible.description: row.modelData.title
                onClicked: panel.reminders.join(row.index)
                onActiveFocusChanged: if (activeFocus) list.positionViewAtIndex(row.index, ListView.Contain)
            }

            Accessible.role: Accessible.ListItem
            Accessible.name: modelData.title + ", " + modelData.time
        }

        Accessible.role: Accessible.List
        Accessible.name: panel.reminders.title
    }

    Flow {
        id: buttons

        x: Theme.space16
        width: parent.width - 2 * x
        anchors.bottom: parent.bottom
        anchors.bottomMargin: Theme.space14
        spacing: Theme.space8
        layoutDirection: Qt.RightToLeft

        Button {
            id: gotIt

            objectName: "remindersGotIt"
            size: Button.Small
            text: "Got it"
            focus: true
            KeyNavigation.backtab: showDay
            onClicked: panel.finish(() => panel.reminders.gotIt())
        }
        Button {
            id: showDay

            objectName: "remindersShowDay"
            size: Button.Small
            text: "Show the day"
            KeyNavigation.tab: gotIt
            onClicked: panel.finish(() => panel.reminders.showDay())
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Reminders"
}
