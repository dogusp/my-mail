import QtQuick
import MyMail

// The menu of the list's Sort and view button (DESIGN §3.1): what the list is sorted by and which
// way, conversations, density and previews. Each group marks what is on; the core keeps it.
Menu {
    id: options

    name: "Sort and view"

    required property var messages
    required property var mainView

    MenuLabel { text: "Sort by" }

    MenuItem {
        objectName: "sortDate"
        text: "Date"
        markable: true
        marked: options.messages.sort === "date"
        onTriggered: options.messages.sortBy("date")
    }
    MenuItem {
        objectName: "sortFrom"
        // "To" in Sent Items and Drafts.
        text: options.messages.peopleText
        markable: true
        marked: options.messages.sort === "from"
        onTriggered: options.messages.sortBy("from")
    }
    MenuItem {
        objectName: "sortSubject"
        text: "Subject"
        markable: true
        marked: options.messages.sort === "subject"
        onTriggered: options.messages.sortBy("subject")
    }

    MenuSeparator {}

    MenuItem {
        objectName: "orderNatural"
        text: options.messages.orderText
        markable: true
        marked: !options.messages.reversed
        onTriggered: options.messages.setReversed(false)
    }
    MenuItem {
        objectName: "orderReversed"
        text: options.messages.reversedText
        markable: true
        marked: options.messages.reversed
        onTriggered: options.messages.setReversed(true)
    }

    MenuSeparator {}

    MenuItem {
        objectName: "showConversations"
        text: "Show as conversations"
        markable: true
        marked: options.messages.conversations
        // Only a list by date has conversations (ARCHITECTURE §6).
        enabled: options.messages.canGroup
        onTriggered: options.messages.setConversations(!options.messages.conversations)
    }
    MenuItem {
        objectName: "showPreviews"
        text: "Show previews"
        markable: true
        marked: options.mainView.previews
        // Compact rows have no line for one.
        enabled: !Theme.compact
        onTriggered: options.mainView.setPreviews(!options.mainView.previews)
    }

    MenuSeparator {}

    MenuLabel { text: "Density" }

    MenuItem {
        objectName: "densityComfortable"
        text: "Comfortable"
        markable: true
        marked: !Theme.compact
        onTriggered: options.mainView.setCompact(false)
    }
    MenuItem {
        objectName: "densityCompact"
        text: "Compact"
        markable: true
        marked: Theme.compact
        onTriggered: options.mainView.setCompact(true)
    }
}
