pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Settings → Encryption (DESIGN §3.41): the key of each account, and when its passphrase is asked for. What is done with a key
// opens over it (KeyDialog). Everything said here is the core's (`KeyPage`, ARCHITECTURE §9.18).
SettingsPage {
    id: page

    required property var keys

    signal peopleRequested(fromKeyboard: bool)

    // The notice about damaged files is no row, and has a name like one.
    function show(settingId: string): bool {
        if (settingId !== "damaged-keys")
            return reveal(settingId)
        if (!damaged.visible)
            return false
        bringIntoSight(damaged);
        (bringIn.enabled ? bringIn : showFolder).forceActiveFocus(Qt.TabFocusReason)
        return true
    }

    title: "Encryption"

    Component.onCompleted: keys.open()
    Component.onDestruction: keys.leave()

    Label {
        objectName: "encryptionIntro"
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: "Encrypted mail can be read only by those it is for. Each account needs a key of its own."
    }

    SettingsNotice {
        id: trouble

        property bool detailsOpen: false

        objectName: "encryptionTrouble"
        visible: page.keys.failure.length > 0
        width: parent.width
        title: "Encryption doesn't work on this computer"
        textName: "encryptionTroubleText"
        text: page.keys.failure
        buttons: [
            Button {
                objectName: "encryptionRetry"
                size: Button.Small
                text: "Try again"
                onClicked: page.keys.open()
            },
            TextButton {
                objectName: "encryptionDetails"
                visible: page.keys.failureDetails.length > 0
                tone: TextButton.Soft
                iconName: trouble.detailsOpen ? "chevron-down" : "chevron-right"
                iconSize: Theme.iconSm
                text: "Details"
                Accessible.role: Accessible.ButtonDropDown
                Accessible.expandable: true
                Accessible.expanded: trouble.detailsOpen
                onClicked: trouble.detailsOpen = !trouble.detailsOpen
            }
        ]

        CopyBox {
            objectName: "encryptionDetailsBox"
            visible: trouble.detailsOpen && page.keys.failureDetails.length > 0
            width: parent.width
            wrapping: true
            text: page.keys.failureDetails
            buttonText: "Copy details"
            onCopyRequested: page.keys.copyDetails()
        }
    }

    // It stays until the user deletes the file: something may still be got out of it.
    SettingsNotice {
        id: damaged

        readonly property int count: page.keys.damagedFiles

        objectName: "damagedKeys"
        visible: count > 0
        width: parent.width
        glyph: "info"
        inkColor: Theme.muted
        title: count > 1 ? count + " damaged files with keys are kept" : "A damaged file with keys is kept"
        textName: "damagedKeysText"
        text: "my-mail couldn't read all of " + (count > 1 ? "them" : "it") + " and went on with what it could. If a key is missing "
              + "here, bring it in from its backup before you delete the file" + (count > 1 ? "s." : ".")
        buttons: [
            Button {
                id: bringIn

                objectName: "damagedBringIn"
                size: Button.Small
                enabled: page.keys.canWork
                text: "Bring in a key…"
                onClicked: page.keys.chooseFile()
            },
            Button {
                id: showFolder

                objectName: "damagedShow"
                size: Button.Small
                text: "Show the folder"
                onClicked: page.keys.showDamaged()
            },
            TextButton {
                objectName: "damagedDelete"
                tone: TextButton.Soft
                text: count > 1 ? "Delete the files…" : "Delete the file…"
                onClicked: page.keys.askToDeleteDamaged()

                readonly property int count: damaged.count
            }
        ]
    }

    Column {
        width: parent.width

        Repeater {
            id: accounts

            // Rows that change stay the same items: a dialog gives the keyboard back to the button it was opened with.
            model: page.keys.rows.length

            SettingRow {
                id: row

                required property int index
                readonly property var modelData: page.keys.rows[index]
                                                 ?? { name: "", address: "", icon: "", text: "", warning: "", action: "" }

                objectName: "encryptionAccount"
                width: parent ? parent.width : 0
                iconName: modelData.icon
                name: modelData.name
                nameNote: modelData.address
                note: modelData.text
                warning: modelData.warning
                last: index === accounts.count - 1

                Button {
                    objectName: "encryptionAct"
                    size: Button.Small
                    // Without the part that does the work nothing can be made or brought in; what is here can be seen.
                    enabled: page.keys.canWork || row.modelData.action === "Manage"
                    text: row.modelData.action
                    Accessible.name: text + ", " + row.modelData.name
                    onClicked: page.keys.act(row.index)
                }
            }
        }
    }

    SettingsHeading {
        text: "When writing"
    }

    // Both can be chosen whatever doesn't work here now.
    SettingRow {
        width: parent.width
        settingId: "sign-mail"
        name: "Sign every message"
        note: signAll.note

        Switch {
            id: signAll

            objectName: "signAll"
            text: "Sign every message"
            note: "Others see that it comes from you. Some programs show a file “signature.asc”. Until it is sent, a signed draft "
                  + "stays on this computer."
            on: page.keys.signs
            onToggleRequested: (on) => page.keys.setSignsAll(on)
        }
    }

    SettingRow {
        width: parent.width
        settingId: "offer-encryption"
        name: "Offer to encrypt when everybody can read it"
        last: true

        Switch {
            objectName: "offerEncryption"
            text: "Offer to encrypt when everybody can read it"
            on: page.keys.offers
            onToggleRequested: (on) => page.keys.setOffersEncryption(on)
        }
    }

    SettingsHeading {
        text: "On this computer"
    }

    SettingRow {
        width: parent.width
        settingId: "ask-passphrase"
        name: "Ask for the passphrase"
        note: "Otherwise the keyring of your computer keeps it"

        DropDown {
            objectName: "askPassphrase"
            small: true
            enabled: page.keys.canWork
            menuWidth: Theme.scaled(Theme.settingMenuWide)
            implicitWidth: Theme.scaled(Theme.settingChoiceWidth)
            name: "Ask for the passphrase"
            choices: ["Never", "After 15 minutes", "When my-mail starts", "Every time"]
            currentIndex: page.keys.askWhen
            onChosen: (index) => page.keys.setAskWhen(index)
        }
    }

    // Off at first. It can be switched off whatever else doesn't work here.
    SettingRow {
        width: parent.width
        settingId: "find-inside"
        name: "Find encrypted mail by its text"
        note: page.keys.inside.text
        problem: page.keys.inside.problem
        onNoteChanged: Qt.callLater(say)
        onProblemChanged: Qt.callLater(say)

        // What it costs, and that it couldn't be done, is said to whoever switched it.
        function say() {
            if (inner.activeFocus)
                Accessible.announce([note, problem].filter(part => part.length > 0).join(" "))
        }

        Switch {
            id: inner

            objectName: "findInside"
            text: "Find encrypted mail by its text"
            note: page.keys.inside.text
            on: page.keys.inside.on
            onToggleRequested: (on) => page.keys.findInside(on)
        }
    }

    // Whatever doesn't work here, whose keys are kept can be seen.
    SettingRow {
        width: parent.width
        settingId: "people-keys"
        name: "People's keys"
        note: page.keys.people
        last: true

        Button {
            objectName: "peopleKeys"
            size: Button.Small
            text: "Show"
            Accessible.name: "Show people's keys"
            onClicked: page.peopleRequested(visualFocus)
        }
    }

    Label {
        objectName: "encryptionFoot"
        width: parent.width
        topPadding: Theme.space12
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Sm
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: "my-mail can't use smart cards, security keys or keys that stay in GnuPG; a key saved as a file can be brought in. Microsoft's own encryption opens in your browser, and certificates aren't looked up in your company's directory."
    }
}
