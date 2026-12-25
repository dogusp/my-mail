import QtQuick
import MyMail

// What the main window reminds of over the list, under its title (DESIGN §3.23): that the keyring is locked, that automatic replies go
// out, which stays while they do, that a key has no backup or ends, and once whether links to addresses should open here. It has no height
// when there is nothing to say. The words and what the buttons do are the core's (`notices`,
// ARCHITECTURE §9.13).
Column {
    id: notes

    required property var notices

    signal mailLinkHelpRequested()

    // Whoever makes room for it asks this: `visible` is also false while a parent is hidden.
    readonly property bool speaks: notices.keyringText.length > 0 || notices.repliesText.length > 0
        || notices.keyText.length > 0 || notices.askMailLinks

    visible: speaks
    spacing: Theme.space6

    // The sign-ins can't be read (DESIGN §3.48): first, as no mail comes until they can.
    NoticeBar {
        objectName: "keyringBar"
        visible: notes.notices.keyringText.length > 0
        width: parent.width
        iconName: "lock"
        message: notes.notices.keyringText
        boxed: true
        actionText: notes.notices.keyringAction
        onActed: notes.notices.actOnKeyring()
        // It stays when the system's window was closed, with other words.
        onMessageChanged: Qt.callLater(say)
    }

    NoticeBar {
        id: replies

        objectName: "repliesBar"
        visible: notes.notices.repliesText.length > 0
        width: parent.width
        iconName: "away"
        iconColor: Theme.accent
        message: notes.notices.repliesText
        linked: true
        boxed: true
        actionText: notes.notices.repliesAction
        actionName: actionText + " the automatic replies"
        onLinkActivated: notes.notices.showReplies()
        onActed: notes.notices.actOnReplies()
    }

    // A key without a backup, or a certificate that ends (DESIGN §3.41).
    NoticeBar {
        id: key

        objectName: "keyBar"
        visible: notes.notices.keyText.length > 0
        width: parent.width
        iconName: notes.notices.keyCanWait ? "warning" : "info"
        iconColor: notes.notices.keyCanWait ? Theme.warning : Theme.muted
        message: notes.notices.keyText
        boxed: true
        actionText: notes.notices.keyAction
        otherText: notes.notices.keyCanWait ? "In a month" : ""
        onActed: notes.notices.actOnKey()
        onOtherActed: notes.notices.keyLater()
    }

    NoticeBar {
        id: links

        objectName: "mailLinkBar"
        visible: notes.notices.askMailLinks
        width: parent.width
        iconName: "link"
        iconColor: Theme.accent
        message: "Open mail links from other apps in my-mail?"
        boxed: true
        actionText: "Show me how"
        dismissText: "Don't ask again"
        onActed: {
            notes.notices.answerMailLinks()
            notes.mailLinkHelpRequested()
        }
        onDismissed: notes.notices.answerMailLinks()
    }
}
