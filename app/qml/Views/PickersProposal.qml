import QtQuick
import MyMail

// "Propose a new time" on an invitation (DESIGN §3.13): the month and the time as for snoozing, what the
// user's own calendar has then, the answer it goes with and a note. The meeting keeps its length. The core
// (`MeetingProposal`) says what each day and time means and whether it can be proposed.
//
// A window of a message can be lower than this: it scrolls then.
PickerPopup {
    id: panel

    required property var proposal

    // Under `anchor`, or at the top of the window.
    function show(anchor: Item, fromKeyboard: bool) {
        noteField.text = proposal.note
        page.contentY = 0
        openUnder(anchor, fromKeyboard)
    }

    objectName: "proposalPanel"
    name: "Propose a new time"
    width: Theme.dateTimePickerWidth
    // The page inside has the rest, for the focus rings at its edges.
    padding: Theme.space10
    initialFocusItem: dates
    height: Math.min(implicitHeight, parent && parent.Window.window
                                     ? parent.Window.window.height - topMargin - bottomMargin : implicitHeight)

    Connections {
        target: panel.proposal

        function onFinished() {
            panel.close()
        }

        // It comes a moment after the day or the time was chosen.
        function onAvailabilityTextChanged() {
            if (panel.engaged && panel.proposal.availabilityText.length > 0)
                availability.Accessible.announce(panel.proposal.availabilityText)
        }
    }

    contentItem: ScrollPage {
        id: page

        followed: column
        implicitHeight: column.implicitHeight
        contentHeight: column.implicitHeight

        Column {
            id: column

            x: Theme.space4
            width: page.width - 2 * x
            spacing: Theme.space12

            PickersHeader {
                width: parent.width
                title: panel.name
                onBackRequested: panel.close()
            }

            DatePicker {
                id: dates

                objectName: "dates"
                width: parent.width
                dates: panel.proposal
                onConfirmed: panel.proposal.confirm()
            }

            TimeChoice {
                width: parent.width
                usualTimes: panel.proposal.usualTimes
                time: panel.proposal.time
                problem: panel.proposal.timeProblem
                onChosen: (time) => panel.proposal.setTime(time)
                onAccepted: panel.proposal.confirm()
            }

            // Its place stays while the calendar is asked, and when it cannot be read.
            Item {
                width: parent.width
                implicitHeight: Math.max(Theme.textMdLine, availability.implicitHeight)

                Icon {
                    objectName: "proposalAvailabilityIcon"
                    y: Math.round((Theme.textMdLine - height) / 2)
                    visible: panel.proposal.availability.length > 0
                    glyph: panel.proposal.availability === "conflict" ? "warning" : "check"
                    color: panel.proposal.availability === "conflict" ? Theme.warning : Theme.positive
                }

                AnyScriptLabel {
                    id: availability

                    objectName: "proposalAvailability"
                    x: Theme.icon + Theme.space6
                    width: parent.width - x
                    horizontalAlignment: Text.AlignLeft
                    wrapMode: Text.Wrap
                    textStyle: Label.Md
                    tone: panel.proposal.availability === "conflict" ? Label.Soft : Label.Positive
                    text: panel.proposal.availabilityText
                }
            }

            // What the organiser is told of the time the meeting has now.
            Item {
                width: parent.width
                implicitHeight: answers.implicitHeight

                Label {
                    anchors.verticalCenter: answers.verticalCenter
                    width: Math.max(0, answers.x - Theme.space8)
                    textStyle: Label.Md
                    tone: Label.Muted
                    text: "Your answer"
                    elide: Text.ElideRight
                    Accessible.ignored: true
                }

                ChipGroup {
                    id: answers

                    readonly property list<string> ids: ["tentative", "declined"]

                    objectName: "proposalAnswer"
                    anchors.right: parent.right
                    labels: ["Maybe", "Decline"]
                    currentIndex: ids.indexOf(panel.proposal.answer)
                    onChosen: (index) => panel.proposal.setAnswer(ids[index])
                    Accessible.name: "Your answer"
                }
            }

            TextField {
                id: noteField

                objectName: "proposalNote"
                width: parent.width
                label: "Note to the organiser (optional)"
                onTextChanged: if (panel.engaged) panel.proposal.setNote(text)
                onAccepted: panel.proposal.confirm()
            }

            // Room for two lines, so that nothing moves while a time is chosen.
            Item {
                width: parent.width
                implicitHeight: Math.max(summary.implicitHeight, 2 * Theme.textMdLine, confirm.implicitHeight)

                Label {
                    id: summary

                    objectName: "proposalSummary"
                    anchors.left: parent.left
                    anchors.right: confirm.left
                    anchors.rightMargin: Theme.space8
                    anchors.verticalCenter: parent.verticalCenter
                    textStyle: Label.Md
                    tone: panel.proposal.timeProblem.length > 0 ? Label.Negative : Label.Muted
                    text: panel.proposal.timeProblem.length > 0 ? panel.proposal.timeProblem : panel.proposal.summary
                    wrapMode: Text.Wrap
                }

                Button {
                    id: confirm

                    objectName: "proposalConfirm"
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    size: Button.Small
                    variant: Button.Primary
                    text: "Propose"
                    enabled: panel.proposal.ready
                    onClicked: panel.proposal.confirm()
                    Accessible.description: summary.text
                }
            }
        }
    }
}
