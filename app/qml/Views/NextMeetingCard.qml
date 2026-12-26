pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The next-meeting card under the folders (DESIGN §3.15): `pane` fill, 1 px `border`, radius 8. How far the
// next meeting is, its title, time and place, and "Join" when it can be joined; or one line when
// nothing is left today. The core (`nextMeeting`, ARCHITECTURE §9.10) decides what it says and when it
// says something else: nothing here counts minutes.
//
// At a reminder's time it is the reminder (§3.28): an `accent` outline, and "Join", "Snooze" and Done in a row of their own. Each time
// one rings it is said once, politely; every pane has a card, and the one that is seen says it.
//
// The card is a button that opens the agenda at the meeting; "Today" and "Join" are links of their own.
FocusScope {
    id: card

    required property var nextMeeting
    // What can be done with a reminder (`MeetingReminder`). Without it the card is the meeting's at that time too.
    property var reminder: null

    readonly property bool shown: nextMeeting.state !== "hidden"
    readonly property bool reminds: reminder !== null && nextMeeting.state === "reminder"
    readonly property bool whole: ["meeting", "reminder"].includes(nextMeeting.state)

    onRemindsChanged: {
        if (!reminds)
            keepKeyboard()
    }
    // The buttons go with the reminder; the keyboard that was on one of them, or in the menu, stays on the card.
    function keepKeyboard() {
        if (reminderButtons.activeFocus || snoozeMenu.visible || [joinNow, snooze, done].some(part => part.activeFocus))
            button.forceActiveFocus(Qt.TabFocusReason)
    }
    // "Join" goes once the meeting can't be joined any more.
    KeyboardKeeper { place: card }
    // Another number is another ringing.
    readonly property int ring: reminds ? nextMeeting.ring : 0
    onRingChanged: Qt.callLater(card.sayReminder)
    Component.onCompleted: Qt.callLater(card.sayReminder)
    // Its words may follow a moment after it.
    function sayReminder() {
        if (ring > 0 && visible) {
            Accessible.announce(nextMeeting.spokenName, Accessible.Polite)
            said(nextMeeting.spokenName)
        }
    }
    // It was said aloud.
    signal said(string words)

    // What has the keyboard of the window.
    readonly property Item focused: Window.activeFocusItem

    visible: shown
    implicitWidth: Theme.folderPaneWidth
    implicitHeight: shown ? lines.implicitHeight + 2 * (Theme.space10 + Theme.borderWidth) : 0

    T.AbstractButton {
        id: button

        objectName: "nextMeetingButton"
        anchors.fill: parent
        focus: true
        focusPolicy: Qt.TabFocus
        hoverEnabled: true
        onClicked: card.nextMeeting.open()

        background: Rectangle {
            radius: Theme.radiusCard
            color: Theme.pane
            border.width: Theme.borderWidth
            border.color: card.reminds ? Theme.accent : Theme.border

            Rectangle {
                objectName: "cardOverlay"
                anchors.fill: parent
                radius: parent.radius
                color: button.down ? Theme.press : button.hovered ? Theme.hover : Theme.none
            }

            FocusRing {
                shown: button.visualFocus
                targetRadius: Theme.radiusCard
            }
        }

        Keys.onReturnPressed: (event) => { button.click(); event.accepted = true }
        Keys.onEnterPressed: (event) => { button.click(); event.accepted = true }

        Accessible.role: Accessible.Button
        Accessible.name: card.nextMeeting.spokenName
        Accessible.description: card.reminds ? "Opens the event in the calendar" : "Opens the agenda"
        Accessible.focusable: true
        Accessible.onPressAction: button.click()
    }

    Column {
        id: lines

        x: Theme.space12 + Theme.borderWidth
        y: Theme.space10 + Theme.borderWidth
        width: parent.width - 2 * x
        spacing: Theme.space2 + Theme.rowLineGap

        Item {
            width: parent.width
            height: Theme.textSmLine

            Label {
                objectName: "nextMeetingHeadline"
                width: Math.max(0, today.x - Theme.space8)
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Sm
                weight: card.reminds ? Theme.weightMedium : Theme.weightRegular
                tone: card.reminds ? Label.Normal : Label.Muted
                text: card.nextMeeting.headline
                elide: Text.ElideRight
                Accessible.ignored: true
            }

            LinkButton {
                id: today

                objectName: "nextMeetingToday"
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                small: true
                text: "Today"
                Accessible.description: "Opens the agenda at the present time"
                onClicked: card.nextMeeting.openToday()
            }
        }

        AnyScriptLabel {
            objectName: "nextMeetingTitle"
            visible: card.whole
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Base
            weight: Theme.weightMedium
            text: card.nextMeeting.title
            elide: Text.ElideRight
            maximumLineCount: 1
            Accessible.ignored: true
        }

        Item {
            visible: card.whole
            width: parent.width
            height: Theme.textSmLine

            Label {
                objectName: "nextMeetingDetail"
                width: Math.max(0, (join.visible ? join.x - Theme.space8 : parent.width))
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Sm
                tone: Label.Muted
                text: card.nextMeeting.detail
                elide: Text.ElideRight
                Accessible.ignored: true
            }

            LinkButton {
                id: join

                objectName: "nextMeetingJoin"
                visible: card.nextMeeting.joinable && !card.reminds
                anchors.right: parent.right
                anchors.verticalCenter: parent.verticalCenter
                small: true
                strong: true
                text: "Join"
                Accessible.description: card.nextMeeting.title
                onClicked: card.nextMeeting.join()
            }
        }

        Item {
            visible: card.nextMeeting.overlap.length > 0
            width: parent.width
            height: overlap.height + Theme.space2

            Icon {
                id: warning

                anchors.verticalCenter: overlap.verticalCenter
                glyph: "warning"
                size: Theme.iconInline
                color: Theme.warning
            }

            Label {
                id: overlap

                objectName: "nextMeetingOverlap"
                x: warning.width + Theme.agendaMarkGap
                y: Theme.space2
                width: parent.width - x
                height: Theme.textSmLine
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Sm
                tone: Label.Soft
                text: card.nextMeeting.overlap
                elide: Text.ElideRight
                Accessible.ignored: true
            }
        }

        Label {
            objectName: "nextMeetingAge"
            visible: text.length > 0
            width: parent.width
            topPadding: Theme.space2
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Sm
            tone: Label.Muted
            text: card.nextMeeting.ageText
            wrapMode: Text.Wrap
            Accessible.ignored: true
        }

        Flow {
            id: reminderButtons

            objectName: "reminderButtons"
            visible: card.reminds
            width: parent.width
            topPadding: Theme.space6
            spacing: Theme.space6

            Button {
                id: joinNow

                objectName: "reminderJoin"
                visible: card.nextMeeting.joinable
                variant: Button.Primary
                size: Button.Compact
                text: "Join"
                Accessible.description: card.nextMeeting.title
                onClicked: card.nextMeeting.join()
            }
            Button {
                id: snooze

                objectName: "reminderSnooze"
                size: Button.Compact
                text: "Snooze"
                Accessible.description: card.nextMeeting.title
                onClicked: visualFocus ? snoozeMenu.openFromKeyboard() : snoozeMenu.open()

                Menu {
                    id: snoozeMenu

                    objectName: "snoozeMenu"
                    onClosed: if (!card.reminds && (!card.focused || snooze.activeFocus)) button.forceActiveFocus(Qt.TabFocusReason)
                    name: "Snooze"
                    y: -height - Theme.space4
                    width: Theme.scaled(Theme.snoozeReminderWidth)

                    Repeater {
                        model: card.reminder?.snoozes ?? []

                        MenuItem {
                            required property int index
                            required property var modelData

                            objectName: "snooze" + index
                            text: modelData.text
                            note: modelData.note
                            onTriggered: card.reminder.snooze(modelData.id)
                        }
                    }
                }
            }
            IconButton {
                id: done

                objectName: "reminderDone"
                implicitWidth: Theme.buttonCompactHeight
                implicitHeight: Theme.buttonCompactHeight
                iconName: "check"
                text: "Done"
                onClicked: card.reminder.done()
            }
        }
    }

    Accessible.role: Accessible.Pane
    Accessible.name: reminds ? "Reminder" : "Next meeting"
}
