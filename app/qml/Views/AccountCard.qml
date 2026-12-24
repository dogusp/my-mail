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
    }

    SignInCard {
        id: signInPart

        anchors.fill: parent
        visible: card.atMicrosoft
        focus: visible
        signIn: card.signIn
        framed: card.framed
    }
}
