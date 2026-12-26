import QtQuick
import MyMail

// What the writing window says once over the text (DESIGN §3.24, §3.23): that this is the text from before
// my-mail stopped, that the draft was also changed on another device, or that a link wanted to attach a file. It
// has no height when there is nothing to say. The core (`notes`, one for each draft, ARCHITECTURE §9.13) has the words.
Column {
    id: bars

    required property var notes

    // What had the keyboard is answered, and nothing here is left for it.
    signal focusLeft()

    visible: notes.otherVersionText.length > 0 || notes.recoveredText.length > 0 || notes.linkText.length > 0
    spacing: Theme.space6

    KeyboardKeeper {
        place: bars
        onLeft: bars.focusLeft()
    }

    // The one that has to be answered comes first, and stays until it is.
    NoticeBar {
        id: conflict

        objectName: "otherVersionBar"
        visible: bars.notes.otherVersionText.length > 0
        width: parent.width
        message: bars.notes.otherVersionText
        actionText: "Show the other"
        otherText: "Keep this one"
        onActed: bars.notes.showOtherVersion()
        onOtherActed: bars.notes.keepThisVersion()
    }

    NoticeBar {
        id: recovered

        objectName: "recoveredBar"
        visible: bars.notes.recoveredText.length > 0
        width: parent.width
        iconName: "info"
        iconColor: Theme.muted
        message: bars.notes.recoveredText
        dismissText: "Dismiss"
        onDismissed: bars.notes.dismissRecovered()
    }

    NoticeBar {
        id: refused

        objectName: "linkFileBar"
        visible: bars.notes.linkText.length > 0
        width: parent.width
        iconName: "attachment"
        iconColor: Theme.muted
        message: bars.notes.linkText
        dismissText: "Dismiss"
        onDismissed: bars.notes.dismissLink()
    }
}
