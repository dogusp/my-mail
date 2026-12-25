import QtQuick
import MyMail

// Somebody proposes another time for one's own meeting (DESIGN §3.28, "Another time proposed"): who, when, instead of when, who is
// free then, and Move it or Keep the time. The core writes it: `{ initials, title, facts, actions }`.
Rectangle {
    id: card

    property var proposal: ({})

    signal chosen(string id)

    objectName: "calendarProposal"
    visible: (proposal.title ?? "").length > 0
    implicitHeight: visible ? column.height + 2 * Theme.space14 : 0
    radius: Theme.radiusFloating
    color: Theme.pane
    border.width: Theme.borderWidth
    border.color: Theme.border

    Column {
        id: column

        x: Theme.space16
        y: Theme.space14
        width: parent.width - 2 * x
        spacing: Theme.space10

        Item {
            width: parent.width
            implicitHeight: Math.max(picture.height, title.height)

            Avatar {
                id: picture

                anchors.verticalCenter: parent.verticalCenter
                size: Theme.avatarCard
                textSize: Theme.textXs
                textColor: Theme.muted
                initials: card.proposal.initials ?? ""
            }
            AnyScriptLabel {
                id: title

                objectName: "proposalTitle"
                x: picture.width + Theme.space10
                width: parent.width - x
                anchors.verticalCenter: parent.verticalCenter
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Base
                weight: Theme.weightMedium
                text: card.proposal.title ?? ""
                wrapMode: Text.Wrap
                Accessible.role: Accessible.Heading
            }
        }
        CalendarFacts {
            width: parent.width
            facts: card.proposal.facts ?? []
        }
        CalendarActions {
            width: parent.width
            actions: card.proposal.actions ?? []
            onChosen: (id) => card.chosen(id)
        }
    }

    Accessible.role: Accessible.Grouping
    Accessible.name: proposal.title ?? ""
}
