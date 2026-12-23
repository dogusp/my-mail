pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import MyMail

// The sign-in card of DESIGN §3.3: first start, the sign-in states and the card for an
// organisation that must approve the app first. It draws `signIn.state` and reports the user's
// choices to `signIn` (the core's `SignIn` object, ARCHITECTURE §9.2); it keeps no state of its
// own except whether Details is open and which field shows its problem.
//
// On the first-start screen it is a bordered card (`framed`); inside a dialog the dialog is the
// frame. When the state changes, the focus moves to the state's first action and the title is
// announced.
FocusScope {
    id: card

    required property var signIn
    property bool framed: true

    readonly property string signInState: signIn.state
    readonly property bool firstStart: signInState === "first-start"
    readonly property bool consent: signInState === "needs-consent"
    readonly property bool stateShown: !firstStart && !consent

    // The status circle of each state (§3.3): its glyph and the colour of the glyph.
    readonly property var glyphs: ({
        "browser-failed": "warning", "blocked": "warning", "keyring-locked": "lock",
        "no-keyring": "lock", "failed": "error", "cancelled": "info", "already-here": "info",
        "offline": "offline", "signed-in": "check", "wrong-account": "warning",
        "account-gone": "info", "keyring-refused": "error", "storage-failed": "error"
    })
    readonly property var glyphColours: ({
        "warning": Theme.warning, "lock": Theme.warning, "error": Theme.negative,
        "info": Theme.muted, "offline": Theme.muted, "check": Theme.positive
    })
    readonly property var titles: ({
        "waiting": "Finish signing in in your browser",
        "browser-failed": "Couldn't open your browser",
        "signed-in": "Getting your mail…",
        "cancelled": "Sign-in was cancelled",
        "already-here": "This account is already in my-mail",
        "offline": "You're offline",
        "blocked": "Your organisation's rules don't allow signing in from here",
        "failed": "Couldn't sign in",
        "keyring-locked": "Unlock your keyring to finish",
        "no-keyring": "my-mail needs a keyring",
        "needs-consent": "Your organisation needs to approve my-mail first",
        "wrong-account": "That was a different account",
        "account-gone": "This account was removed",
        "keyring-refused": "Couldn't save your sign-in",
        "storage-failed": "Couldn't save the account",
        "first-start": "Your mail, on your own computer"
    })
    readonly property var paragraphs: ({
        "waiting": "Microsoft's sign-in page is open in your browser. When it says you can close it, come back here; my-mail waits as long as you need.",
        "browser-failed": "Open this link in any browser on this computer and sign in there:",
        "cancelled": "Nothing was added. You can start again whenever you like.",
        "offline": signIn.autoRetry
                   ? "Connect to the internet to add an account. my-mail tries again by itself when the connection is back."
                   : "Connect to the internet, then try again.",
        "blocked": "This is a rule set by your IT team (for example, sign-in only from managed devices or certain networks). Ask them; this code helps them:",
        "failed": "Microsoft's sign-in service didn't answer as expected. Trying again usually helps.",
        "keyring-locked": "my-mail keeps your sign-in only in your system's keyring, and it is locked. Unlock it in the window your system shows, then continue.",
        "no-keyring": "my-mail keeps sign-ins only in a keyring that follows the freedesktop Secret Service standard, never in a file. None is running on this computer.",
        "wrong-account": "This sign-in is for this account. On Microsoft's page, choose it, or \"Use another account\" and enter its address.",
        // Named when the sign-in was for a known account (Sign in again); an add that met a
        // removal names no one.
        "account-gone": (signIn.accountName.length > 0 ? signIn.accountName
                         : signIn.accountAddress.length > 0 ? signIn.accountAddress : "This account")
                        + " was removed from my-mail while you were signing in, so the sign-in wasn't kept.",
        "keyring-refused": "Your keyring didn't accept it, so the account wasn't added. Your Microsoft sign-in itself worked.",
        "storage-failed": "my-mail couldn't write to its data on this computer; the disk may be full. The account wasn't added."
    })
    readonly property var notes: ({
        "keyring-locked": "You signed in successfully; nothing is lost while you wait.",
        "no-keyring": "GNOME Keyring, KWallet and KeePassXC (with Secret Service on) all work. Start or install one, then try again.",
        "wrong-account": "Nothing was changed."
    })
    // The states that offer Details (§3.3: state 8, 13, 14).
    readonly property bool hasDetails: signInState === "failed" || signInState === "keyring-refused"
                                       || signInState === "storage-failed"
    // The states that show an account in a box (5 and 11).
    readonly property bool showsAccount: signInState === "already-here"
                                         || signInState === "wrong-account"
    readonly property var waits: ({
        "waiting": "Waiting for Microsoft…",
        "browser-failed": "Waiting for Microsoft…",
        "signed-in": "Getting your folders…"
    })
    readonly property string title: titles[signInState] ?? ""
    // The words of the state's buttons (§3.3): primary first; empty when there is none.
    readonly property string primaryText: primaryTextOf(signInState)
    readonly property string secondaryText: secondaryTextOf(signInState)

    function primaryTextOf(state: string): string {
        switch (state) {
        case "browser-failed": return "Try the browser again"
        case "already-here": return "Go to it"
        case "keyring-locked": return "Continue"
        case "account-gone": return "Add it again"
        case "wrong-account":
        case "keyring-refused":
        case "storage-failed":
        case "cancelled":
        case "offline":
        case "blocked":
        case "failed":
        case "no-keyring":
            return "Try again"
        default: return ""
        }
    }
    function secondaryTextOf(state: string): string {
        switch (state) {
        case "waiting":
        case "browser-failed":
        case "keyring-locked":
            return "Cancel"
        case "already-here": return "Add another account"
        default: return ""
        }
    }

    implicitWidth: Theme.signInCardWidth
    implicitHeight: frame.implicitHeight

    signal announced(string text)

    function say(words: string) {
        Accessible.announce(words)
        announced(words)
    }

    // Details is closed again whenever the state changes, and the problems of the fields shown
    // only after "Sign in with these".
    onSignInStateChanged: {
        detailsOpen = false
        clientProblem = ""
        tenantProblem = ""
        // A card nobody sees (first start's, behind Settings; the dialog's, closed) neither
        // takes the focus nor speaks; it only remembers the state's first action as the one its
        // focus goes to when it shows again, so the focus never lands on a button the new state
        // hides (the dialog's fade-in comes before `opened`).
        if (!card.visible) {
            // The bindings that follow the state may not have caught up yet: ask by its name. A
            // card still in the focus chain would hand the focus to it at once: left alone.
            const target = firstActionOf(signInState)
            if (target && !card.activeFocus)
                target.focus = true
            return
        }
        Qt.callLater(focusFirstAction)
        // By its name too: `title` may still be the state before.
        const words = titles[signInState] ?? ""
        if (words.length > 0)
            say(words)
    }

    property bool detailsOpen: false
    property string clientProblem
    property string tenantProblem

    // The state's first action gets the focus: its primary button, else its first button, else
    // Back. It is shown with the ring when the focus was shown before (it came from the keyboard).
    function firstActionOf(state: string): Item {
        return state === "first-start" ? addButton
             : state === "needs-consent" ? copyMessageButton
             : primaryTextOf(state).length > 0 ? primaryButton
             : secondaryTextOf(state).length > 0 ? secondaryButton
             : state !== "signed-in" ? back.button
             : null
    }

    function focusFirstAction() {
        if (!card.visible)
            return
        const window = card.Window.window
        const before = window ? window.activeFocusItem : null
        const control = before as T.Control
        const reason = control && control.visualFocus ? Qt.TabFocusReason : Qt.OtherFocusReason
        const target = firstActionOf(signInState)
        if (target)
            target.forceActiveFocus(reason)
    }

    // "Sign in with these": the core checks both values; a wrong one shows its problem and gets
    // the focus, otherwise sign-in starts with them.
    function signInWithThese() {
        clientProblem = signIn.clientIdProblem(clientField.text)
        tenantProblem = signIn.tenantProblem(tenantField.text)
        if (clientProblem.length > 0)
            clientField.input.forceActiveFocus(Qt.OtherFocusReason)
        else if (tenantProblem.length > 0)
            tenantField.input.forceActiveFocus(Qt.OtherFocusReason)
        else
            signIn.startWith(clientField.text.trim(), tenantField.text.trim())
    }

    Rectangle {
        id: frame

        anchors.fill: parent
        implicitHeight: card.firstStart ? firstStartContent.implicitHeight + 2 * Theme.space40
                      : card.consent ? consentContent.implicitHeight + 2 * Theme.space28
                      : Math.max(Theme.signInCardMinHeight,
                                 stateContent.implicitHeight + 2 * Theme.space32)
        radius: Theme.radiusLarge
        color: card.framed ? Theme.pane : Theme.none
        border.width: card.framed ? Theme.borderWidth : 0
        border.color: Theme.border

        // --- First start ---------------------------------------------------------------------

        ColumnLayout {
            id: firstStartContent

            objectName: "firstStart"
            visible: card.firstStart
            anchors.fill: parent
            anchors.margins: Theme.space40
            spacing: Theme.space16

            Rectangle {
                implicitWidth: Theme.appMarkSize
                implicitHeight: Theme.appMarkSize
                radius: Theme.radiusTile
                color: Theme.accent

                Icon {
                    anchors.centerIn: parent
                    glyph: "mail"
                    size: Theme.appMarkGlyph
                    color: Theme.accentOn
                }
            }

            Label {
                Layout.fillWidth: true
                Layout.topMargin: Theme.space8
                textStyle: Label.Display
                text: card.titles["first-start"]
                wrapMode: Text.Wrap
                Accessible.role: Accessible.Heading
            }

            Label {
                Layout.fillWidth: true
                textStyle: Label.Lg
                tone: Label.Soft
                text: "my-mail talks to your mail provider directly. There is no account with us and nothing is tracked."
                wrapMode: Text.Wrap
            }

            Button {
                id: addButton

                objectName: "addMicrosoftAccount"
                Layout.fillWidth: true
                Layout.topMargin: Theme.space8
                variant: Button.Primary
                size: Button.Large
                text: "Add a Microsoft account"
                Accessible.description: providers.text
                onClicked: card.signIn.start()
            }

            Label {
                id: providers

                Layout.fillWidth: true
                Layout.topMargin: -Theme.space6
                textStyle: Label.Note
                tone: Label.Muted
                text: "Work, school or personal: Microsoft 365, Outlook.com, Hotmail, Live"
                wrapMode: Text.Wrap
            }

            Rectangle {
                objectName: "privacyNote"
                Layout.fillWidth: true
                implicitHeight: privacyRow.implicitHeight + 2 * Theme.space12
                radius: Theme.radiusCard
                color: Theme.window

                RowLayout {
                    id: privacyRow

                    anchors.fill: parent
                    anchors.margins: Theme.space12
                    spacing: Theme.space10

                    Icon {
                        Layout.alignment: Qt.AlignTop
                        glyph: "lock"
                        size: Theme.iconLg
                        color: Theme.positive
                    }

                    Label {
                        Layout.fillWidth: true
                        textStyle: Label.Note
                        tone: Label.Soft
                        text: "Your browser opens Microsoft's sign-in page. my-mail never sees your password; it keeps the sign-in in your system's keyring."
                        wrapMode: Text.Wrap
                    }
                }
            }

            Item {
                Layout.fillHeight: true
            }

            Rectangle {
                Layout.fillWidth: true
                implicitHeight: Theme.borderWidth
                color: Theme.border
            }

            Label {
                Layout.fillWidth: true
                Layout.topMargin: Theme.space14 - Theme.space16
                textStyle: Label.Note
                tone: Label.Muted
                text: "Gmail, IMAP and other accounts come in a later version."
                wrapMode: Text.Wrap
            }
        }

        // --- The organisation must approve the app -------------------------------------------

        ColumnLayout {
            id: consentContent

            objectName: "consent"
            visible: card.consent
            anchors.fill: parent
            anchors.topMargin: Theme.space28
            anchors.bottomMargin: Theme.space28
            anchors.leftMargin: Theme.space32
            anchors.rightMargin: Theme.space32
            spacing: Theme.space12

            BackButton {
                buttonName: "consentBack"
                onClicked: card.signIn.cancel()
            }

            TitleRow {
                glyph: "warning"
                title: card.titles["needs-consent"]
            }

            Label {
                Layout.fillWidth: true
                textStyle: Label.Paragraph
                tone: Label.Soft
                text: "Only an administrator can allow a new app for this work account. Nothing is wrong with your account. Send this to your IT team:"
                wrapMode: Text.Wrap
            }

            Rectangle {
                objectName: "consentMessage"
                Layout.fillWidth: true
                implicitHeight: message.implicitHeight + 2 * Theme.roomyBoxPaddingVertical
                radius: Theme.radiusCard
                color: Theme.window
                border.width: Theme.borderWidth
                border.color: Theme.border

                Column {
                    id: message

                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    anchors.leftMargin: Theme.roomyBoxPaddingHorizontal
                    anchors.rightMargin: Theme.roomyBoxPaddingHorizontal

                    // The words are SignIn's (what Copy message copies), the id in `mono`.
                    SelectableNote {
                        objectName: "consentLead"
                        width: parent.width
                        text: card.signIn.consentLead
                    }

                    Row {
                        width: parent.width

                        SelectableNote {
                            objectName: "consentIdLabel"
                            text: card.signIn.consentIdLabel
                        }

                        SelectableNote {
                            objectName: "consentClientId"
                            mono: true
                            text: card.signIn.clientId
                        }
                    }

                    SelectableNote {
                        objectName: "consentClose"
                        width: parent.width
                        text: card.signIn.consentClose
                    }
                }
            }

            Row {
                spacing: Theme.space8

                Button {
                    id: copyMessageButton

                    objectName: "copyMessage"
                    variant: Button.Primary
                    text: copiedTimer.running ? "Copied" : "Copy message"
                    onClicked: {
                        card.signIn.copyConsentMessage()
                        copiedTimer.restart()
                    }

                    Timer {
                        id: copiedTimer

                        interval: Theme.copiedFeedback
                    }
                }

                Button {
                    objectName: "consentTryAgain"
                    text: "Try again"
                    onClicked: card.signIn.tryAgain()
                }
            }

            Rectangle {
                Layout.fillWidth: true
                Layout.topMargin: Theme.space4
                implicitHeight: Theme.borderWidth
                color: Theme.border
            }

            ColumnLayout {
                Layout.fillWidth: true
                Layout.topMargin: Theme.space14 - Theme.space12
                spacing: Theme.space10

                Label {
                    Layout.fillWidth: true
                    textStyle: Label.Paragraph
                    weight: Theme.weightMedium
                    text: "Your IT team registered its own app?"
                    wrapMode: Text.Wrap
                }

                RowLayout {
                    Layout.fillWidth: true
                    spacing: Theme.space12

                    TextField {
                        id: clientField

                        objectName: "clientIdField"
                        Layout.fillWidth: true
                        Layout.preferredWidth: 1
                        Layout.alignment: Qt.AlignTop
                        label: "Application (client) ID"
                        placeholder: "xxxxxxxx-xxxx-…"
                        mono: true
                        problem: card.clientProblem
                        onAccepted: card.signInWithThese()
                    }

                    TextField {
                        id: tenantField

                        objectName: "tenantField"
                        Layout.fillWidth: true
                        Layout.preferredWidth: 1
                        Layout.alignment: Qt.AlignTop
                        label: "Directory (tenant) ID"
                        placeholder: "xxxxxxxx-xxxx-…"
                        mono: true
                        problem: card.tenantProblem
                        onAccepted: card.signInWithThese()
                    }
                }

                Button {
                    objectName: "signInWithThese"
                    text: "Sign in with these"
                    onClicked: card.signInWithThese()
                }
            }
        }

        // --- The sign-in states ----------------------------------------------------------------

        ColumnLayout {
            id: stateContent

            objectName: "signInState"
            visible: card.stateShown
            anchors.fill: parent
            anchors.topMargin: Theme.space32
            anchors.bottomMargin: Theme.space32
            anchors.leftMargin: Theme.space36
            anchors.rightMargin: Theme.space36
            spacing: Theme.space14

            BackButton {
                id: back

                visible: card.signInState !== "signed-in"
                onClicked: card.signIn.cancel()
            }

            TitleRow {
                objectName: "stateTitle"
                glyph: card.glyphs[card.signInState] ?? ""
                title: card.title
            }

            Label {
                objectName: "stateParagraph"
                Layout.fillWidth: true
                visible: text.length > 0
                textStyle: Label.Paragraph
                tone: Label.Soft
                text: card.paragraphs[card.signInState] ?? ""
                wrapMode: Text.Wrap
            }

            // State 3: "Signed in as <name> <address>. …", with the name in 500 `text`, drawn as
            // plain runs (the name and the address are the server's data, never markup). An
            // account without a name is named by its address alone.
            ColumnLayout {
                id: signedIn

                objectName: "signedInParagraph"
                Layout.fillWidth: true
                visible: card.signInState === "signed-in"
                spacing: 0

                readonly property bool named: card.signIn.accountName.length > 0
                readonly property string sentence: "Signed in as "
                    + (named ? card.signIn.accountName + " <" + card.signIn.accountAddress + ">"
                             : card.signIn.accountAddress)
                    + ". The main window opens in a moment and fills as mail arrives."

                // The runs wrap between them, like the words of one paragraph; a run longer
                // than the line (a long address) wraps inside itself. Nothing is cut off.
                Flow {
                    id: signedInRuns

                    Layout.fillWidth: true
                    spacing: spaceWidth.advanceWidth

                    TextMetrics {
                        id: spaceWidth

                        font: signedInLead.font
                        text: " "
                    }

                    Label {
                        id: signedInLead

                        textStyle: Label.Paragraph
                        tone: Label.Soft
                        text: "Signed in as"
                    }

                    Label {
                        objectName: "signedInName"
                        width: Math.min(implicitWidth, signedInRuns.width)
                        textStyle: Label.Paragraph
                        weight: Theme.weightMedium
                        text: signedIn.named ? card.signIn.accountName : card.signIn.accountAddress + "."
                        wrapMode: Text.WrapAnywhere
                    }

                    Label {
                        objectName: "signedInAddress"
                        visible: signedIn.named
                        width: Math.min(implicitWidth, signedInRuns.width)
                        textStyle: Label.Paragraph
                        tone: Label.Soft
                        text: "<" + card.signIn.accountAddress + ">."
                        wrapMode: Text.WrapAnywhere
                    }
                }

                Label {
                    Layout.fillWidth: true
                    textStyle: Label.Paragraph
                    tone: Label.Soft
                    text: "The main window opens in a moment and fills as mail arrives."
                    wrapMode: Text.Wrap
                }

                Accessible.role: Accessible.StaticText
                Accessible.name: sentence
            }

            // States 5 and 11: the account that is already here, or that this sign-in is for.
            Rectangle {
                objectName: "existingAccount"
                Layout.fillWidth: true
                visible: card.showsAccount
                implicitHeight: accountRow.implicitHeight + 2 * Theme.roomyBoxPaddingVertical
                radius: Theme.radiusCard
                color: Theme.window
                border.width: Theme.borderWidth
                border.color: Theme.border

                RowLayout {
                    id: accountRow

                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    anchors.leftMargin: Theme.roomyBoxPaddingHorizontal
                    anchors.rightMargin: Theme.roomyBoxPaddingHorizontal
                    spacing: Theme.space10

                    Avatar {
                        size: Theme.avatarSm
                        initials: card.signIn.accountInitials
                    }

                    Column {
                        Layout.fillWidth: true

                        Label {
                            width: parent.width
                            textStyle: Label.Paragraph
                            weight: Theme.weightMedium
                            text: card.signIn.accountName
                            elide: Text.ElideRight
                        }

                        Label {
                            width: parent.width
                            textStyle: Label.Md
                            tone: Label.Muted
                            text: card.signIn.accountAddress + " · " + card.signIn.accountKind
                            elide: Text.ElideRight
                        }
                    }
                }

                Accessible.role: Accessible.Grouping
                Accessible.name: card.signIn.accountName + ", " + card.signIn.accountAddress + ", "
                                 + card.signIn.accountKind
            }

            Label {
                Layout.fillWidth: true
                visible: card.signInState === "already-here"
                textStyle: Label.Paragraph
                tone: Label.Soft
                text: "To add a different account, choose \"Use another account\" on Microsoft's page."
                wrapMode: Text.Wrap
            }

            CopyBox {
                objectName: "linkBox"
                Layout.fillWidth: true
                visible: card.signInState === "browser-failed"
                text: card.signIn.authorizeUrl
                buttonName: "Copy the sign-in link"
                onCopyRequested: card.signIn.copyLink()
            }

            CopyBox {
                objectName: "codeBox"
                Layout.fillWidth: true
                visible: card.signInState === "blocked"
                text: card.signIn.errorSummary
                buttonName: "Copy the error code"
                onCopyRequested: card.signIn.copyErrorSummary()
            }

            // States 8, 13 and 14: Details, closed by default.
            ColumnLayout {
                Layout.fillWidth: true
                visible: card.hasDetails
                spacing: Theme.space8

                TextButton {
                    id: detailsButton

                    objectName: "detailsButton"
                    Layout.leftMargin: -Theme.textButtonPadding
                    tone: TextButton.Soft
                    iconName: card.detailsOpen ? "chevron-down" : "chevron-right"
                    iconSize: Theme.iconSm
                    text: "Details"
                    Accessible.role: Accessible.ButtonDropDown
                    Accessible.expandable: true
                    Accessible.expanded: card.detailsOpen
                    onClicked: card.detailsOpen = !card.detailsOpen
                }

                CopyBox {
                    objectName: "detailsBox"
                    Layout.fillWidth: true
                    visible: card.detailsOpen
                    wrapping: true
                    text: card.signIn.details
                    buttonText: "Copy details"
                    onCopyRequested: card.signIn.copyDetails()
                }
            }

            RowLayout {
                objectName: "spinnerLine"
                visible: (card.waits[card.signInState] ?? "").length > 0
                spacing: Theme.space10

                Spinner {
                    running: parent.visible
                }

                Label {
                    textStyle: Label.Paragraph
                    tone: Label.Soft
                    text: card.waits[card.signInState] ?? ""
                }
            }

            Label {
                objectName: "stateNote"
                Layout.fillWidth: true
                visible: text.length > 0
                textStyle: Label.Note
                tone: Label.Muted
                text: card.notes[card.signInState] ?? ""
                wrapMode: Text.Wrap
            }

            Item {
                Layout.fillHeight: true
            }

            // State 1: the ways out when the browser page went missing; not while the sign-in
            // starts (no link yet) or finishes (the link would start nothing now).
            ColumnLayout {
                objectName: "linkActions"
                Layout.leftMargin: -Theme.textButtonPadding
                visible: card.signInState === "waiting" && card.signIn.linkReady
                spacing: Theme.space2

                TextButton {
                    objectName: "openAgain"
                    text: "Didn't see a page? Open it again"
                    onClicked: card.signIn.openAgain()
                }

                TextButton {
                    objectName: "copyLink"
                    text: copiedLink.running ? "Copied" : "Copy the link to use another browser"
                    onClicked: {
                        card.signIn.copyLink()
                        copiedLink.restart()
                    }

                    Timer {
                        id: copiedLink

                        interval: Theme.copiedFeedback
                    }
                }
            }

            Row {
                objectName: "stateButtons"
                visible: card.primaryText.length > 0 || card.secondaryText.length > 0
                spacing: Theme.space8

                Button {
                    id: primaryButton

                    objectName: "primaryAction"
                    variant: Button.Primary
                    visible: card.primaryText.length > 0
                    text: card.primaryText
                    onClicked: {
                        switch (card.signInState) {
                        case "browser-failed": card.signIn.openAgain(); break
                        case "already-here": card.signIn.goToAccount(); break
                        case "keyring-locked": card.signIn.continueSignIn(); break
                        case "account-gone": card.signIn.start(); break
                        default: card.signIn.tryAgain()
                        }
                    }
                }

                Button {
                    id: secondaryButton

                    objectName: "secondaryAction"
                    visible: card.secondaryText.length > 0
                    text: card.secondaryText
                    onClicked: {
                        if (card.signInState === "already-here")
                            card.signIn.start()
                        else
                            card.signIn.cancel()
                    }
                }
            }
        }
    }

    // Back (§3.3): a muted text button pulled 8 px left and 12 px up (4 px less below), so its
    // chevron lines up with the content edge (as drawn).
    component BackButton: Item {
        id: backItem

        // The button's name for tests; each Back has its own.
        property string buttonName: "back"
        readonly property alias button: backButton

        signal clicked()

        implicitWidth: backButton.implicitWidth - Theme.textButtonPadding
        implicitHeight: backButton.implicitHeight - Theme.space12 - Theme.space4

        TextButton {
            id: backButton

            objectName: backItem.buttonName
            x: -Theme.textButtonPadding
            y: -Theme.space12
            tone: TextButton.Muted
            iconName: "chevron-left"
            iconSize: Theme.iconBack
            text: "Back"
            onClicked: backItem.clicked()
        }

        function focusBack(reason: int) {
            backButton.forceActiveFocus(reason)
        }
    }

    // The title with its status circle (§3.3): a 36 px circle with an 18 px glyph, 12 px gap,
    // then the title in `title` (20/600).
    component TitleRow: RowLayout {
        id: titleRow

        property string glyph
        property string title

        Layout.fillWidth: true
        spacing: Theme.space12

        Rectangle {
            objectName: "statusCircle"
            Layout.alignment: Qt.AlignTop
            visible: titleRow.glyph.length > 0
            implicitWidth: Theme.avatarMd
            implicitHeight: Theme.avatarMd
            radius: width / 2
            color: Theme.avatar

            Icon {
                anchors.centerIn: parent
                glyph: titleRow.glyph
                size: Theme.iconLg
                color: card.glyphColours[titleRow.glyph] ?? Theme.muted
            }
        }

        Label {
            objectName: "titleText"
            Layout.fillWidth: true
            Layout.alignment: Qt.AlignVCenter
            textStyle: Label.Title
            text: titleRow.title
            wrapMode: Text.Wrap
            Accessible.role: Accessible.Heading
        }
    }

    // The consent message's words: 13/1.5 `textSoft`, selectable so they can be copied by hand.
    component SelectableNote: TextEdit {
        property bool mono: false

        readOnly: true
        selectByMouse: true
        textFormat: Text.PlainText
        wrapMode: TextEdit.Wrap
        font.family: mono ? Theme.monoFontFamily : Theme.fontFamily
        font.pixelSize: Theme.note
        color: Theme.textSoft
        selectionColor: Theme.selection
        selectedTextColor: Theme.text
        activeFocusOnPress: false
        Accessible.role: Accessible.StaticText
        Accessible.name: text
    }
}
