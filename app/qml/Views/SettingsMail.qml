pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Settings → Mail (DESIGN §3.19): reading, Focused and Other for each account, whose pictures load, how
// much mail stays on this computer and links to addresses. Everything applies at once; the core
// (`preferences`, ARCHITECTURE §9.13) keeps it.
SettingsPage {
    id: page

    required property var preferences

    signal sendersRequested(bool fromKeyboard)
    signal mailLinkHelpRequested()

    title: "Mail"

    // What only this page needs is asked for while it is seen.
    Component.onCompleted: preferences.open()
    Component.onDestruction: preferences.close()

    SettingsHeading {
        gap: Theme.space10
        text: "Reading"
    }

    Column {
        width: parent.width

        SettingRow {
            width: parent.width
            settingId: "conversations"
            name: "Show as conversations"
            note: "Messages and their answers are one row in the list."

            Switch {
                objectName: "conversations"
                text: "Show as conversations"
                on: page.preferences.conversations
                onToggleRequested: (on) => page.preferences.setConversations(on)
            }
        }

        SettingRow {
            width: parent.width
            settingId: "previews"
            name: "Show previews"
            note: "The first line of each message, below its subject."

            Switch {
                objectName: "previews"
                text: "Show previews"
                on: page.preferences.previews
                onToggleRequested: (on) => page.preferences.setPreviews(on)
            }
        }

        SettingRow {
            width: parent.width
            settingId: "mark-read"
            name: "Mark as read"

            DropDown {
                objectName: "markRead"
                small: true
                menuWidth: Theme.scaled(Theme.settingMenuWide)
                implicitWidth: Theme.scaled(Theme.settingChoiceWidth)
                name: "Mark as read"
                choices: ["When I open it", "After 3 seconds", "Only when I mark it"]
                currentIndex: page.preferences.markRead
                onChosen: (index) => page.preferences.setMarkRead(index)
            }
        }

        SettingRow {
            width: parent.width
            settingId: "after-move"
            name: "After archiving, deleting or moving"
            last: true

            DropDown {
                objectName: "afterMove"
                small: true
                menuWidth: Theme.scaled(Theme.settingMenuWide)
                implicitWidth: Theme.scaled(Theme.settingChoiceWidth)
                name: "After archiving, deleting or moving"
                choices: ["Open the next message", "Open the previous message", "Open nothing"]
                currentIndex: page.preferences.afterMove
                onChosen: (index) => page.preferences.setAfterMove(index)
            }
        }
    }

    SettingsHeading {
        visible: page.preferences.focusedAccounts.length > 0
        text: "Focused and Other"
        note: "What Microsoft thinks matters to you first, the rest one press away."
    }

    Column {
        width: parent.width

        Repeater {
            model: page.preferences.focusedAccounts

            SettingRow {
                id: account

                required property int index
                required property string modelData

                width: parent?.width ?? 0
                settingId: index === 0 ? "focused" : ""
                name: modelData
                nameNote: page.preferences.focusedAddresses[index] ?? ""
                last: index === page.preferences.focusedAccounts.length - 1

                Switch {
                    objectName: "focused" + account.index
                    text: "Focused and Other in " + account.modelData
                    note: account.nameNote
                    on: page.preferences.focusedOn[account.index] ?? false
                    onToggleRequested: (on) => page.preferences.setFocused(account.index, on)
                }
            }
        }
    }

    SettingsHeading {
        text: "Pictures from the internet"
        note: "Loading one tells its sender that you read the message, and when. They stay blocked until you allow them."
    }

    SettingRow {
        width: parent.width
        settingId: "senders"
        name: "Allowed senders"
        note: page.preferences.sendersText
        last: true

        Button {
            objectName: "showSenders"
            size: Button.Small
            text: "Show"
            Accessible.name: "Show the allowed senders"
            onClicked: page.sendersRequested(visualFocus)
        }
    }

    SettingsHeading {
        text: "Mail on this computer"
        note: "Every message is in the list, always. The text and files of older ones come from the server when you open them."
    }

    Column {
        width: parent.width

        SettingRow {
            width: parent.width
            settingId: "keep"
            name: "Keep text and files for"
            note: page.preferences.keepText

            DropDown {
                id: keepFor

                objectName: "keepFor"
                small: true
                menuWidth: width
                implicitWidth: Theme.scaled(Theme.settingChoiceWidth)
                name: "Keep text and files for"
                choices: ["1 month", "3 months", "1 year", "Everything"]
                currentIndex: page.preferences.keepFor
                onChosen: (index) => page.preferences.setKeepFor(index)
            }
        }

        SettingRow {
            width: parent.width
            settingId: "space"
            name: "Space used"
            note: page.preferences.spaceText
            warning: page.preferences.spaceWarning
            last: true

            Button {
                property bool byKeyboard: false

                objectName: "freeSpace"
                size: Button.Small
                text: "Free up space"
                enabled: page.preferences.canFreeSpace
                onClicked: {
                    byKeyboard = visualFocus
                    page.preferences.freeSpace()
                }
                // At rest it cannot keep the keyboard, which goes to what brings the mail back.
                onEnabledChanged: if (!enabled && focus)
                    keepFor.forceActiveFocus(byKeyboard ? Qt.TabFocusReason : Qt.OtherFocusReason)
            }
        }
    }

    SettingsHeading {
        text: "Links to mail addresses"
    }

    SettingRow {
        width: parent.width
        settingId: "mail-links"
        name: "Open them in my-mail"
        note: "Your desktop decides which app opens them."
        last: true

        Button {
            objectName: "mailLinkHelp"
            size: Button.Small
            text: "Show me how"
            onClicked: page.mailLinkHelpRequested()
        }
    }
}
