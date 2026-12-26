pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import QtQuick.Templates as T
import MyMail

// Adding an account by its address, a new password and changing servers (DESIGN §3.32 to §3.35). It draws the
// parts of `adding` (the core's `AddAccount` object, ARCHITECTURE §9.2) and reports what was typed and pressed;
// which card comes, and every word that depends on something, is the core's.
//
// On the first-start screen (`framed`) it is a bordered card with the product's welcome; inside a dialog the
// dialog is the frame. With each card the focus goes to the field that is wrong, else to its first field, else
// to its first button.
FocusScope {
    id: card

    required property var adding
    property bool framed: true
    // See AccountCard.
    property bool narrow: false
    property real sight: Infinity
    property real corner: 0
    readonly property alias foot: footPart
    readonly property bool drawsFrame: framed && !narrow
    readonly property int marginX: narrow ? Theme.space24 : Theme.space36
    readonly property int marginY: narrow ? Theme.space24 : Theme.space32

    readonly property string shown: adding.state
    readonly property bool asksAddress: shown === "address"
    readonly property bool byHand: shown === "by-hand"
    readonly property bool pastes: shown === "paste-client"
    readonly property bool asksPassword: adding.fieldLabel.length > 0
    // Its choices are ways on, each with its own button.
    readonly property bool offersWays: shown === "not-found"
    readonly property bool dropsFile: shown === "own-client"
    readonly property bool clientReady: shown === "client-ready"
    // What can be copied stands in a box; Google's link is there only when no browser opened.
    readonly property bool boxesText: adding.copyText.length > 0
                                      && (shown === "browser-failed" || shown === "trust-program")
    // Buttons that stand somewhere else on the card.
    readonly property int waysCount: offersWays ? adding.choices.length : 0
    readonly property var footButtons: adding.buttons.slice(waysCount)
                                       .filter(button => !(dropsFile && button.action === "choose-file"))
    readonly property var footLinks: adding.links.filter(link => !(clientReady && link.action === "own-client"))
    readonly property bool footPrimary: adding.hasPrimary && waysCount === 0 && !dropsFile
    readonly property var glyphs: ({ "warning": "warning", "lock": "lock", "negative": "error", "info": "info",
                                     "offline": "offline", "ok": "check" })

    signal announced(string text)

    implicitWidth: Theme.signInCardWidth
    implicitHeight: frame.implicitHeight

    function press(action: string) {
        switch (action) {
        case "use-servers":
            card.adding.useServers(servers.typed("incoming"), servers.typed("outgoing"), servers.same)
            break
        case "use-pasted":
            card.adding.useClient(clientId.text, clientSecret.text)
            break
        default:
            card.adding.press(action, password.text)
        }
    }

    // `Enter` in a field presses the primary button.
    function pressPrimary() {
        if (asksAddress)
            adding.start(address.text)
        else if (footPrimary && footButtons.length > 0)
            press(footButtons[0].action)
    }

    // The first card has nothing before it, so `Esc` is left to the dialog there.
    Keys.onEscapePressed: (event) => {
        event.accepted = card.adding.canGoBack
        if (card.adding.canGoBack)
            card.adding.back()
    }

    function wrongField(): Item {
        switch (adding.wrongField) {
        case "": return null
        case "address": return address.input
        case "password": return asksPassword ? password.input : null
        case "client-id": return clientId.input
        case "client-secret": return clientSecret.input
        default: return byHand ? servers.field(adding.wrongField) : null
        }
    }

    function firstAction(): Item {
        const wrong = wrongField()
        if (wrong)
            return wrong
        if (asksAddress)
            return address.input
        if (byHand)
            return servers.field("incoming.host")
        if (pastes)
            return clientId.input
        if (asksPassword)
            return password.input
        if (adding.choices.length > 0)
            return offersWays ? (ways.itemAt(0) as WayOn)?.button ?? null : choices
        if (dropsFile)
            return (steps.itemAt(0) as StepRow)?.button ?? null
        return footParts.itemAt(0) ?? (adding.canGoBack ? back.button : null)
    }

    function focusFirstAction() {
        if (!card.visible)
            return
        const before = card.Window.window?.activeFocusItem as T.Control
        const target = firstAction()
        if (target)
            target.forceActiveFocus(before && before.visualFocus ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }

    // A card nobody sees neither takes the focus nor speaks.
    onShownChanged: {
        // The properties made from `shown` may still say the card before.
        const first = shown === "address"
        password.conceal()
        clientSecret.conceal()
        if (shown === "by-hand")
            servers.fill()
        if (first || shown === "opening" || shown === "added") {
            password.text = ""
            clientId.text = ""
            clientSecret.text = ""
            servers.forget()
        }
        if (first)
            address.text = adding.address
        why.close()
        if (card.visible)
            Qt.callLater(focusFirstAction)
    }

    Component.onCompleted: {
        address.text = adding.address
        if (byHand)
            servers.fill()
    }

    Connections {
        target: card.adding

        function onWrongFieldChanged() {
            if (card.visible && card.adding.wrongField.length > 0)
                Qt.callLater(card.focusFirstAction)
        }

        function onAddressChanged() {
            if (address.text !== card.adding.address)
                address.text = card.adding.address
        }

        function onAnnouncement(text: string) {
            if (!card.visible)
                return
            card.Accessible.announce(text)
            card.announced(text)
        }
    }

    Rectangle {
        id: frame

        anchors.fill: parent
        implicitHeight: Math.max(Theme.signInCardMinHeight, content.implicitHeight + 2 * card.marginY)
        radius: Theme.radiusLarge
        color: card.drawsFrame ? Theme.pane : Theme.none
        border.width: card.drawsFrame ? Theme.borderWidth : 0
        border.color: Theme.border

        ColumnLayout {
            id: content

            objectName: "addingContent"
            anchors.fill: parent
            anchors.topMargin: card.marginY
            anchors.bottomMargin: card.marginY
            anchors.leftMargin: card.marginX
            anchors.rightMargin: card.marginX
            spacing: Theme.space14

            // --- The first card: the welcome, the address, the kinds ------------------------------

            AppMark {
                visible: card.asksAddress && card.framed
            }

            Label {
                objectName: "welcome"
                Layout.fillWidth: true
                visible: card.asksAddress && card.framed
                textStyle: Label.Display
                text: "Your mail, on your own computer"
                wrapMode: Text.Wrap
                Accessible.role: Accessible.Heading
            }

            Label {
                Layout.fillWidth: true
                visible: card.asksAddress && card.framed
                textStyle: Label.Lg
                tone: Label.Soft
                text: "my-mail talks to your mail provider directly. There is no account with us and nothing is tracked."
                wrapMode: Text.Wrap
            }

            RowLayout {
                Layout.fillWidth: true
                visible: card.asksAddress
                spacing: Theme.space8

                TextField {
                    id: address

                    objectName: "addressField"
                    Layout.fillWidth: true
                    Layout.alignment: Qt.AlignTop
                    label: card.adding.addressLabel
                    placeholder: "name@example.com"
                    input.inputMethodHints: Qt.ImhEmailCharactersOnly
                    problem: card.adding.addressProblem
                    // The core has it said.
                    saysProblem: false
                    onAccepted: card.adding.start(text)
                }

                Button {
                    objectName: "continueWithAddress"
                    Layout.alignment: Qt.AlignTop
                    // Beside the field, not beside its label.
                    Layout.topMargin: Theme.textSmLine + Theme.space4
                    variant: Button.Primary
                    text: "Continue"
                    onClicked: card.adding.start(address.text)
                }
            }

            Label {
                id: kindsHeading

                Layout.fillWidth: true
                Layout.topMargin: Theme.space6
                visible: card.asksAddress
                textStyle: Label.Sm
                weight: Theme.weightMedium
                tone: Label.Muted
                text: "Or choose where your mail is"
                wrapMode: Text.Wrap
            }

            AddingKinds {
                Layout.fillWidth: true
                Layout.topMargin: Theme.space8 - Theme.space14
                visible: card.asksAddress
                kinds: card.adding.kinds
                narrow: card.narrow
                onChosen: (kind) => {
                    card.adding.chooseKind(kind, address.text)
                    // Every kind but Microsoft's asks for an address first.
                    if (card.asksAddress)
                        address.input.forceActiveFocus(Qt.OtherFocusReason)
                }

                Accessible.role: Accessible.Grouping
                Accessible.name: kindsHeading.text
            }

            // --- Every other card -----------------------------------------------------------------

            CardBack {
                id: back

                buttonName: "addingBack"
                visible: card.adding.canGoBack
                onClicked: card.adding.back()
            }

            CardTitle {
                objectName: "addingTitle"
                visible: !card.asksAddress && title.length > 0
                glyph: card.glyphs[card.adding.sign] ?? ""
                title: card.adding.title
            }

            // One's own client, by its id.
            Rectangle {
                objectName: "clientBox"
                Layout.fillWidth: true
                visible: card.clientReady
                implicitHeight: clientRow.implicitHeight + 2 * Theme.space8
                radius: Theme.radiusCard
                color: Theme.window
                border.width: Theme.borderWidth
                border.color: Theme.border

                RowLayout {
                    id: clientRow

                    anchors.left: parent.left
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter
                    anchors.leftMargin: Theme.roomyBoxPaddingHorizontal
                    anchors.rightMargin: Theme.space8
                    spacing: Theme.space10

                    Icon {
                        glyph: "check"
                        color: Theme.positive
                    }
                    Label {
                        Layout.fillWidth: true
                        textStyle: Label.Mono
                        tone: Label.Soft
                        elide: Text.ElideMiddle
                        text: card.clientReady ? card.adding.copyText : ""
                    }
                    TextButton {
                        objectName: "changeClient"
                        text: "Change"
                        Accessible.name: "Change the Google client"
                        onClicked: card.press("own-client")
                    }
                }
            }

            // The names a password goes to stand out in it.
            StrongText {
                objectName: "addingWords"
                Layout.fillWidth: true
                visible: card.adding.words.length > 0
                text: card.adding.text
                words: card.adding.words
            }

            // Its paragraphs stand apart.
            Repeater {
                model: card.asksAddress || card.adding.text.length === 0 || card.adding.words.length > 0 ? [] : card.adding.text.split("\n")

                delegate: Label {
                    required property int index
                    required property string modelData

                    objectName: "addingText" + index
                    Layout.fillWidth: true
                    textStyle: Label.Paragraph
                    tone: Label.Soft
                    text: modelData
                    wrapMode: Text.Wrap
                }
            }

            CardAccount {
                objectName: "addingAccount"
                Layout.fillWidth: true
                visible: card.adding.account !== undefined && card.adding.account !== null
                initials: card.adding.account?.initials ?? ""
                name: card.adding.account?.name ?? ""
                line: card.adding.account?.line ?? ""
            }

            ChoiceCards {
                id: choices

                objectName: "choices"
                Layout.fillWidth: true
                visible: card.adding.choices.length > 0 && !card.offersWays
                labels: visible ? card.adding.choices.map(choice => choice.title) : []
                notes: visible ? card.adding.choices.map(choice => choice.text) : []
                currentIndex: card.adding.choice
                onChosen: (index) => card.adding.choose(index)
                Accessible.name: card.adding.title
            }

            // "Two ways go on": each with its button.
            Repeater {
                id: ways

                model: card.offersWays ? card.adding.choices : []

                delegate: WayOn {}
            }

            AddingWays {
                objectName: "waysTable"
                Layout.fillWidth: true
                visible: card.shown === "how-gmail"
                lines: visible ? card.adding.lines : []
            }

            AddingLines {
                objectName: "addingLines"
                Layout.fillWidth: true
                visible: lines.length > 0
                lines: card.shown === "how-gmail" ? [] : card.adding.lines
            }

            AddingServers {
                id: servers

                objectName: "servers"
                Layout.fillWidth: true
                visible: card.byHand
                values: card.adding.form
                narrow: card.narrow
                onAccepted: card.pressPrimary()
            }

            // --- Steps, with the field or the file as the last ------------------------------------

            Repeater {
                id: steps

                model: card.adding.steps

                delegate: StepRow {
                    required property int index
                    required property var modelData

                    objectName: "step" + (index + 1)
                    Layout.fillWidth: true
                    number: index + 1
                    text: modelData.text
                    words: modelData.words
                    more: modelData.more
                    opens: modelData.opens
                    onOpenRequested: card.adding.openStep(index)
                }
            }

            DropField {
                objectName: "clientFile"
                Layout.fillWidth: true
                Layout.leftMargin: Theme.stepMark + Theme.space10
                visible: card.dropsFile
                onChooseRequested: card.press("choose-file")
                onDropped: (url) => card.adding.useFile(url)
            }

            TextField {
                id: password

                objectName: "passwordField"
                Layout.fillWidth: true
                Layout.leftMargin: card.adding.steps.length > 0 ? Theme.stepMark + Theme.space10 : 0
                visible: card.asksPassword
                secret: true
                label: card.adding.fieldLabel
                // After steps it is what the password looks like; without them a sentence, under the field.
                placeholder: card.adding.steps.length > 0 ? card.adding.fieldHint : ""
                problem: card.adding.fieldProblem
                onAccepted: card.pressPrimary()
            }

            Label {
                objectName: "fieldHint"
                Layout.fillWidth: true
                Layout.topMargin: Theme.space6 - Theme.space14
                visible: card.asksPassword && card.adding.steps.length === 0 && text.length > 0
                textStyle: Label.Note
                tone: Label.Muted
                text: card.adding.fieldHint
                wrapMode: Text.Wrap
            }

            TextField {
                id: clientId

                objectName: "clientIdField"
                Layout.fillWidth: true
                visible: card.pastes
                mono: true
                label: "Client ID"
                problem: card.adding.wrongField === "client-id" ? card.adding.fieldProblem : ""
                onAccepted: card.pressPrimary()
            }

            TextField {
                id: clientSecret

                objectName: "clientSecretField"
                Layout.fillWidth: true
                visible: card.pastes
                secret: true
                label: "Client secret"
                problem: card.adding.wrongField === "client-secret" ? card.adding.fieldProblem : ""
                onAccepted: card.pressPrimary()
            }

            // --- What can be copied ---------------------------------------------------------------

            CopyBox {
                objectName: "addingCopyBox"
                Layout.fillWidth: true
                visible: card.boxesText
                whole: card.shown === "trust-program"
                text: visible ? card.adding.copyText : ""
                buttonName: whole ? "Copy the fingerprint" : "Copy the sign-in link"
                onCopyRequested: card.adding.copy()
            }

            Rectangle {
                objectName: "addingMessage"
                Layout.fillWidth: true
                visible: card.shown === "needs-admin"
                implicitHeight: message.implicitHeight + 2 * Theme.roomyBoxPaddingVertical
                radius: Theme.radiusCard
                color: Theme.window
                border.width: Theme.borderWidth
                border.color: Theme.border

                CardMessage {
                    id: message

                    x: Theme.roomyBoxPaddingHorizontal
                    y: Theme.roomyBoxPaddingVertical
                    width: parent.width - 2 * x
                    text: parent.visible ? card.adding.copyText : ""
                }
            }

            CardDetails {
                Layout.fillWidth: true
                visible: text.length > 0
                text: card.adding.details
                onCopyRequested: card.adding.copyDetails()
            }

            RowLayout {
                objectName: "addingBusy"
                visible: card.adding.busyText.length > 0
                spacing: Theme.space10

                Spinner {
                    running: parent.visible
                }
                Label {
                    Layout.fillWidth: true
                    textStyle: Label.Paragraph
                    tone: Label.Soft
                    text: card.adding.busyText
                    wrapMode: Text.Wrap
                }
            }

            RowLayout {
                objectName: "addingNote"
                Layout.fillWidth: true
                visible: card.adding.note.length > 0 && card.shown !== "how-gmail"
                spacing: Theme.space8

                // It says where the password stays.
                Icon {
                    Layout.alignment: Qt.AlignTop
                    Layout.topMargin: Math.round((Theme.noteLine - Theme.icon) / 2)
                    glyph: card.shown === "password" && card.adding.steps.length === 0 ? "lock" : ""
                    color: Theme.positive
                }
                Label {
                    objectName: "addingNoteText"
                    Layout.fillWidth: true
                    textStyle: Label.Note
                    tone: Label.Muted
                    text: card.adding.note
                    wrapMode: Text.Wrap
                }
            }

            Item {
                Layout.fillHeight: true
            }

            // --- Links and buttons ----------------------------------------------------------------

            Flow {
                objectName: "addingLinks"
                Layout.fillWidth: true
                Layout.leftMargin: -Theme.textButtonPadding
                visible: card.footLinks.length > 0 || card.shown === "how-gmail"
                spacing: Theme.space2

                TextButton {
                    id: whyButton

                    objectName: "whyNotOneClick"
                    visible: card.shown === "how-gmail"
                    text: "Why isn't it one click?"
                    onClicked: why.openUnder(whyButton, visualFocus)
                }

                Repeater {
                    model: card.footLinks

                    delegate: TextButton {
                        id: link

                        required property var modelData

                        objectName: "link-" + modelData.action
                        text: copied.running ? "Copied" : modelData.text
                        onClicked: {
                            if (modelData.action === "copy")
                                copied.restart()
                            card.press(modelData.action)
                        }

                        Timer {
                            id: copied

                            interval: Theme.copiedFeedback
                        }
                    }
                }
            }

            CardFoot {
                id: footPart

                objectName: "addingButtons"
                Layout.fillWidth: true
                visible: card.footButtons.length > 0
                sight: card.sight
                corner: card.corner
                margin: card.marginX
                end: content.y + y + height

                Repeater {
                    id: footParts

                    model: card.footButtons

                    delegate: Button {
                        required property int index
                        required property var modelData

                        objectName: "button-" + modelData.action
                        variant: index === 0 && card.footPrimary ? Button.Primary : Button.Secondary
                        text: copiedMessage.running ? "Copied" : modelData.text
                        onClicked: {
                            if (modelData.action === "copy")
                                copiedMessage.restart()
                            card.press(modelData.action)
                        }

                        Timer {
                            id: copiedMessage

                            interval: Theme.copiedFeedback
                        }
                    }
                }
            }

            Rectangle {
                objectName: "privacyNote"
                Layout.fillWidth: true
                visible: card.asksAddress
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
                        text: "Your sign-in stays in your system's keyring and goes only to your mail provider."
                        wrapMode: Text.Wrap
                    }
                }
            }
        }
    }

    // "Why isn't it one click?"
    PickerPopup {
        id: why

        objectName: "whyPopup"
        name: whyButton.text
        width: Theme.whyWidth
        padding: Theme.space14
        initialFocusItem: contentItem

        contentItem: FocusScope {
            implicitHeight: reasons.implicitHeight

            Column {
                id: reasons

                width: parent.width
                spacing: Theme.space8

                Repeater {
                    model: card.shown === "how-gmail" ? card.adding.note.split("\n") : []

                    delegate: Label {
                        required property string modelData

                        width: reasons.width
                        textStyle: Label.Note
                        tone: Label.Soft
                        text: modelData
                        wrapMode: Text.Wrap
                    }
                }
            }

            Accessible.role: Accessible.StaticText
            Accessible.name: card.shown === "how-gmail" ? card.adding.note : ""
        }
    }

    // One of the ways on: its words, and its button at the end.
    component WayOn: Rectangle {
        id: way

        required property int index
        required property var modelData
        readonly property alias button: go

        objectName: "goOn" + index
        Layout.fillWidth: true
        implicitHeight: Math.max(wayWords.implicitHeight, go.implicitHeight) + 2 * Theme.space12
        radius: Theme.radiusCard
        color: Theme.none
        border.width: Theme.borderWidth
        border.color: Theme.border

        Column {
            id: wayWords

            anchors.left: parent.left
            anchors.leftMargin: Theme.space14
            anchors.right: go.left
            anchors.rightMargin: Theme.space14
            anchors.verticalCenter: parent.verticalCenter

            Label {
                width: parent.width
                textStyle: Label.Base
                weight: Theme.weightMedium
                wrapMode: Text.Wrap
                text: way.modelData.title
            }
            Label {
                width: parent.width
                textStyle: Label.Sm
                tone: Label.Muted
                wrapMode: Text.Wrap
                text: way.modelData.text
            }
        }

        Button {
            id: go

            objectName: "goOnButton" + way.index
            anchors.right: parent.right
            anchors.rightMargin: Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            size: Button.Small
            text: card.adding.buttons[way.index]?.text ?? ""
            Accessible.name: way.modelData.title
            Accessible.description: way.modelData.text
            onClicked: card.press(card.adding.buttons[way.index].action)
        }
    }
}
