import QtQuick
import MyMail

// The card for an account (DESIGN §3.3, §3.32) in the dialog frame of §3.9, for adding one or signing one in
// again once the first is there. It closes when the core says that it is over (`finished`: signed in, "Go to
// it", cancelled), and closing it cancels whatever waits (the core ignores that when nothing does). A new
// account's sign-in at Microsoft that ends without one goes back to the address.
Dialog {
    id: dialog

    required property var signIn
    required property var adding
    // A new account, or one that is here.
    property bool newAccount: true
    readonly property alias card: accountCard

    // Shows the first card, empty.
    function add(fromKeyboard: bool) {
        // The account before may have come from the first start, where no dialog was closed.
        dialog.signIn.cancel()
        dialog.adding.open()
        show(true, "Add an account", fromKeyboard)
    }

    // The card of an account that is here; its sign-in has been started.
    function show(isNew: bool, words: string, fromKeyboard: bool) {
        newAccount = isNew
        title = words
        if (fromKeyboard)
            openFromKeyboard()
        else
            openFromPointer()
    }

    title: "Add an account"
    preferredWidth: Theme.signInCardWidth

    initialFocusItem: accountCard.firstAction()
    onClosed: {
        dialog.signIn.cancel()
        dialog.adding.cancel()
    }

    Connections {
        target: dialog.signIn

        function onFinished(accountId: string) {
            if (accountId.length > 0 || !dialog.newAccount)
                dialog.close()
        }
    }

    Connections {
        target: dialog.adding

        function onFinished() {
            if (dialog.visible)
                dialog.close()
        }
    }

    contentItem: ScrollPage {
        id: page

        implicitWidth: Theme.signInCardWidth
        implicitHeight: accountCard.implicitHeight
        followed: accountCard
        steady: accountCard.foot
        covered: accountCard.foot.covered
        barLasts: true
        contentHeight: Math.max(height, accountCard.implicitHeight)

        AccountCard {
            id: accountCard

            width: page.width
            height: page.contentHeight
            focus: true
            adding: dialog.adding
            signIn: dialog.signIn
            framed: false
            sight: dialog.narrow ? page.contentY + page.height : Infinity
            corner: Theme.radiusLarge - Theme.borderWidth
            newAccount: dialog.newAccount
        }
    }
}
