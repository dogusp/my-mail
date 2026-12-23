import QtQuick
import MyMail

// The sign-in card (DESIGN §3.3) in the dialog frame of §3.9, for adding an account or signing
// one in again once the first is there. It closes when the core says the sign-in is over
// (`finished`: signed in, "Go to it", or back to the start), and closing it cancels whatever
// sign-in is waiting (the core ignores the cancel when nothing waits).
Dialog {
    id: dialog

    required property var signIn
    readonly property alias card: signInCard

    title: "Add an account"
    preferredWidth: Theme.signInCardWidth

    initialFocusItem: signInCard.firstActionOf(signInCard.signInState)
    onClosed: dialog.signIn.cancel()

    Connections {
        target: dialog.signIn

        function onFinished() {
            dialog.close()
        }
    }

    contentItem: SignInCard {
        id: signInCard

        signIn: dialog.signIn
        framed: false
    }
}
