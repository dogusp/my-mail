import QtQuick
import MyMail

// The one card for adding an account and signing in again (DESIGN §3.3, §3.32): the address and every provider
// but Microsoft in `AddingCard`, Microsoft's sign-in in `SignInCard` while there is one.
FocusScope {
    id: card

    required property var adding
    required property var signIn
    property bool framed: true
    // Back leads to the address, not out of the card.
    property bool newAccount: true
    readonly property bool atMicrosoft: signIn.state !== "first-start"
    // One pane at a time (§3.44): narrower margins, and at the first start no frame.
    readonly property bool narrow: Window.window !== null && Window.width < Theme.onePaneBelow
    // How far down the card is seen: its buttons stay above that. And the corners they lie in there.
    property real sight: Infinity
    property real corner: 0
    readonly property CardFoot foot: atMicrosoft ? signInPart.foot : addingPart.foot
    readonly property alias addingCard: addingPart
    readonly property alias signInCard: signInPart

    implicitWidth: Theme.signInCardWidth
    implicitHeight: atMicrosoft ? signInPart.implicitHeight : addingPart.implicitHeight

    function firstAction(): Item {
        return atMicrosoft ? signInPart.firstActionOf(signInPart.signInState) : addingPart.firstAction()
    }

    function focusFirstAction() {
        if (atMicrosoft)
            signInPart.focusFirstAction()
        else
            addingPart.focusFirstAction()
    }

    onAtMicrosoftChanged: if (visible && !atMicrosoft) Qt.callLater(focusFirstAction)

    Keys.onEscapePressed: (event) => {
        event.accepted = card.atMicrosoft && card.newAccount && signInPart.signInState !== "signed-in"
        if (event.accepted)
            card.signIn.cancel()
    }

    AddingCard {
        id: addingPart

        anchors.fill: parent
        visible: !card.atMicrosoft
        focus: visible
        adding: card.adding
        framed: card.framed
        narrow: card.narrow
        sight: card.sight
        corner: card.corner
    }

    SignInCard {
        id: signInPart

        anchors.fill: parent
        visible: card.atMicrosoft
        focus: visible
        signIn: card.signIn
        framed: card.framed
        narrow: card.narrow
        sight: card.sight
        corner: card.corner
    }
}
