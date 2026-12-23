import QtQuick
import MyMail

// What the main window reminds of over the list, under its title (DESIGN §3.23): that automatic replies go
// out, which stays while they do, and once whether links to addresses should open here. It has no height
// when there is nothing to say. The words and what the buttons do are the core's (`notices`,
// ARCHITECTURE §9.13).
Column {
    id: notes

    required property var notices

    signal mailLinkHelpRequested()

    visible: notices.repliesText.length > 0 || notices.askMailLinks
    spacing: Theme.space6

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
