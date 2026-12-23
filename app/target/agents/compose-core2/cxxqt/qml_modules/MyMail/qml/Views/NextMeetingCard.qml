import QtQuick
import QtQuick.Templates as T
import MyMail

// The next-meeting card under the folders (DESIGN §3.15): `pane` fill, 1 px `border`, radius 8. How far the
// next meeting is, its title, time and place, and "Join" when it can be joined; or one line when
// nothing is left today. The core (`nextMeeting`, ARCHITECTURE §9.10) decides what it says and when it
// says something else: nothing here counts minutes.
//
// The card is a button that opens the agenda at the meeting; "Today" and "Join" are links of their own.
FocusScope {
    id: card

    required property var nextMeeting

    readonly property bool shown: nextMeeting.state !== "hidden"
    readonly property bool whole: nextMeeting.state === "meeting"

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
            border.color: Theme.border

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
        Accessible.description: "Opens the agenda"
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
                tone: Label.Muted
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
                visible: card.nextMeeting.joinable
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
    }

    Accessible.role: Accessible.Pane
    Accessible.name: "Next meeting"
}
