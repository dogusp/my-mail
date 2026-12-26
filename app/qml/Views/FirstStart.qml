import QtQuick
import MyMail

// First start (DESIGN §3.3): the card, centred under the header; in a narrow window it fills what is under
// it (§3.44). In a window too low for it (large text, a long explanation, a link that waits under it) it scrolls.
Item {
    id: start

    required property var adding
    required property var signIn
    // The corners of the window it stands in, at the bottom.
    property int corner: 0
    // A link to an address waits for the first account; empty for none.
    property string waitingText
    readonly property alias card: firstStartCard

    Rectangle {
        objectName: "firstStartGround"
        anchors.fill: parent
        visible: firstStartCard.narrow
        color: Theme.pane
        bottomLeftRadius: firstStartCard.corner
        bottomRightRadius: firstStartCard.corner
    }

    ScrollPage {
        id: firstStartPage

        readonly property real margin: firstStartCard.narrow ? 0 : Theme.space16
        readonly property real needed: firstStartCard.height
            + (waitingLine.visible ? waitingLine.height + Theme.space16 : 0)

        objectName: "firstStartPage"
        anchors.fill: parent
        followed: firstStartCard
        steady: firstStartCard.foot
        covered: firstStartCard.foot.covered
        barLasts: true
        contentHeight: Math.max(height, needed + (firstStartCard.narrow && !waitingLine.visible ? 0 : 2 * Theme.space16))

        AccountCard {
            id: firstStartCard

            anchors.horizontalCenter: parent.horizontalCenter
            // With the line under it, the two are centred together.
            y: narrow ? 0 : Math.round((firstStartPage.contentHeight - firstStartPage.needed) / 2)
            width: Math.min(narrow ? Infinity : Theme.signInCardWidth, firstStartPage.width - 2 * firstStartPage.margin)
            sight: narrow ? firstStartPage.contentY + firstStartPage.height : Infinity
            corner: start.corner
            height: implicitHeight
            adding: start.adding
            signIn: start.signIn
            framed: true
        }

        MailLinkWaiting {
            id: waitingLine

            objectName: "mailLinkWaiting"
            anchors.horizontalCenter: parent.horizontalCenter
            anchors.top: firstStartCard.bottom
            anchors.topMargin: Theme.space16
            width: firstStartCard.width - (firstStartCard.narrow ? 2 * Theme.space24 : 0)
            text: start.waitingText
        }
    }
}
