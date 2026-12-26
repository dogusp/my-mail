pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import MyMail

// The cards about the calendar and the contacts beside a mail server (DESIGN §3.35), in the size of those of §3.32: a
// server that was named, one that leads to another, a password of its own, the servers typed, and what went wrong. It is
// there as long as the core has a card (`BesideCard`, ARCHITECTURE §9.2); what is being tried goes on when it is closed.
Dialog {
    id: dialog

    required property var beside

    readonly property bool typesServers: beside.form.label.length > 0
    readonly property bool asksPassword: beside.fieldLabel.length > 0
    readonly property bool busy: beside.busyText.length > 0
    readonly property bool apart: typesServers && beside.form.hasBoth && !sameServer.on
    readonly property var glyphs: ({ "negative": "error", "warning": "warning", "lock": "lock", "info": "info" })

    title: "Calendar"
    preferredWidth: Theme.signInCardWidth
    initialFocusItem: firstAction()

    function firstAction(): Item {
        if (typesServers)
            return address.input
        if (asksPassword)
            return password.input
        return foot.count > 0 ? foot.itemAt(0) : closeButton
    }

    // What is typed is for the server it is asked for: nothing of it goes over to the next one.
    readonly property string asksFor: beside.form.label + beside.fieldLabel
    onAsksForChanged: if (visible) fill()

    function press(action: string) {
        if (action !== "connect")
            beside.press(action)
        else if (asksPassword)
            beside.signIn(user.text, password.text)
        else if (apart)
            beside.connectApart(address.text, user.text, password.text,
                                contactsAddress.text, contactsUser.text, contactsPassword.text)
        else
            beside.connectTo(address.text, user.text, password.text)
    }

    function pressPrimary() {
        if (!busy)
            press("connect")
    }

    // Another card: its fields as the core has them, and no password of the one before.
    function fill() {
        for (const field of [password, contactsPassword]) {
            field.text = ""
            field.conceal()
        }
        address.text = beside.form.address
        user.text = asksPassword ? beside.user : beside.form.user
        contactsAddress.text = ""
        contactsUser.text = ""
        sameServer.on = beside.form.contactsProblem.length === 0
    }

    function follow() {
        // One that comes while the last fades away opens it again.
        if (beside.shown && (!visible || keeper.leaving)) {
            fill()
            openFromKeyboard()
        } else if (!beside.shown && visible) {
            close()
        }
    }

    Component.onCompleted: follow()
    onClosed: {
        password.text = ""
        contactsPassword.text = ""
        if (beside.shown)
            beside.close()
    }

    Connections {
        target: dialog.beside

        function onShownChanged() {
            dialog.follow()
        }

        function onStateChanged() {
            if (!dialog.visible || !dialog.beside.shown)
                return
            dialog.fill()
            Qt.callLater(() => {
                if (dialog.visible)
                    dialog.takeFocus()
            })
        }
    }

    contentItem: ScrollPage {
        id: page

        implicitWidth: Theme.signInCardWidth
        implicitHeight: content.implicitHeight + Theme.space28 + Theme.space32
        followed: content
        barLasts: true
        contentHeight: Math.max(height, implicitHeight)

        Keys.onEscapePressed: (event) => {
            event.accepted = dialog.beside.canGoBack
            if (dialog.beside.canGoBack)
                dialog.beside.back()
        }

        ColumnLayout {
            id: content

            x: Theme.space36
            y: Theme.space28
            width: page.width - 2 * x
            spacing: Theme.space14

            CardBack {
                buttonName: "besideBack"
                visible: dialog.beside.canGoBack
                onClicked: dialog.beside.back()
            }

            CardTitle {
                objectName: "besideTitle"
                glyph: dialog.glyphs[dialog.beside.sign] ?? ""
                title: dialog.beside.title
            }

            // The names a password goes to stand out in it.
            StrongText {
                objectName: "besideWords"
                Layout.fillWidth: true
                visible: dialog.beside.words.length > 0
                text: dialog.beside.text
                words: dialog.beside.words
            }

            Label {
                objectName: "besideText"
                Layout.fillWidth: true
                visible: text.length > 0 && dialog.beside.words.length === 0
                textStyle: Label.Paragraph
                tone: Label.Soft
                wrapMode: Text.Wrap
                text: dialog.beside.text
            }

            AddingLines {
                objectName: "besideLines"
                Layout.fillWidth: true
                visible: lines.length > 0
                lines: dialog.beside.lines
            }

            // --- What is typed --------------------------------------------------------------------

            TextField {
                id: address

                objectName: "besideAddress"
                Layout.fillWidth: true
                visible: dialog.typesServers
                enabled: !dialog.busy
                label: dialog.beside.form.label
                problem: dialog.beside.form.problem
                onAccepted: dialog.pressPrimary()
            }

            CheckBox {
                id: sameServer

                property bool on: true

                objectName: "sameServer"
                Layout.fillWidth: true
                Layout.leftMargin: -Theme.space8
                visible: dialog.typesServers && dialog.beside.form.hasBoth
                enabled: !dialog.busy
                showText: true
                text: "Contacts are on the same server"
                value: on ? CheckMark.On : CheckMark.Off
                onToggleRequested: on = !on
            }

            Credentials {
                visible: dialog.typesServers || dialog.asksPassword

                TextField {
                    id: user

                    objectName: "besideUser"
                    Layout.fillWidth: true
                    Layout.preferredWidth: 1
                    Layout.alignment: Qt.AlignTop
                    enabled: !dialog.busy
                    label: "User name"
                    onAccepted: dialog.pressPrimary()
                }
                TextField {
                    id: password

                    objectName: "besidePassword"
                    Layout.fillWidth: true
                    Layout.preferredWidth: 1
                    Layout.alignment: Qt.AlignTop
                    enabled: !dialog.busy
                    secret: true
                    label: dialog.asksPassword ? dialog.beside.fieldLabel : "Password"
                    placeholder: dialog.asksPassword ? "" : "The one of your mail"
                    problem: dialog.beside.fieldProblem
                    onAccepted: dialog.pressPrimary()
                }
            }

            TextField {
                id: contactsAddress

                objectName: "besideContactsAddress"
                Layout.fillWidth: true
                visible: dialog.apart
                enabled: !dialog.busy
                label: "Contacts server (CardDAV)"
                problem: dialog.beside.form.contactsProblem
                onAccepted: dialog.pressPrimary()
            }

            Credentials {
                visible: dialog.apart

                TextField {
                    id: contactsUser

                    objectName: "besideContactsUser"
                    Layout.fillWidth: true
                    Layout.preferredWidth: 1
                    Layout.alignment: Qt.AlignTop
                    enabled: !dialog.busy
                    label: "User name"
                    onAccepted: dialog.pressPrimary()
                }
                TextField {
                    id: contactsPassword

                    objectName: "besideContactsPassword"
                    Layout.fillWidth: true
                    Layout.preferredWidth: 1
                    Layout.alignment: Qt.AlignTop
                    enabled: !dialog.busy
                    secret: true
                    label: "Password"
                    placeholder: "The one of your mail"
                    onAccepted: dialog.pressPrimary()
                }
            }

            // --- What is on its way, and what else there is to say --------------------------------

            RowLayout {
                visible: dialog.busy
                spacing: Theme.space10

                Spinner {
                    running: parent.visible
                }
                Label {
                    id: busyText

                    objectName: "besideBusy"
                    Layout.fillWidth: true
                    textStyle: Label.Paragraph
                    tone: Label.Soft
                    wrapMode: Text.Wrap
                    text: dialog.beside.busyText
                    onTextChanged: if (busyText.text.length > 0 && dialog.visible) busyText.Accessible.announce(busyText.text)
                }
            }

            RowLayout {
                Layout.fillWidth: true
                visible: dialog.beside.note.length > 0
                spacing: Theme.space8

                // It says where the password stays.
                Icon {
                    Layout.alignment: Qt.AlignTop
                    Layout.topMargin: Math.round((Theme.noteLine - Theme.icon) / 2)
                    visible: dialog.asksPassword
                    glyph: "lock"
                    color: Theme.positive
                }
                Label {
                    objectName: "besideNote"
                    Layout.fillWidth: true
                    textStyle: Label.Note
                    tone: Label.Muted
                    wrapMode: Text.Wrap
                    text: dialog.beside.note
                }
            }

            CardDetails {
                Layout.fillWidth: true
                visible: text.length > 0
                text: dialog.beside.details
                onCopyRequested: dialog.beside.copyDetails()
            }

            // --- Links and buttons ----------------------------------------------------------------

            Flow {
                Layout.fillWidth: true
                Layout.leftMargin: -Theme.textButtonPadding
                visible: dialog.beside.links.length > 0
                spacing: Theme.space2

                Repeater {
                    model: dialog.beside.links

                    delegate: TextButton {
                        required property var modelData

                        objectName: "besideLink-" + modelData.action
                        enabled: !dialog.busy
                        text: modelData.text
                        onClicked: dialog.press(modelData.action)
                    }
                }
            }

            Flow {
                Layout.fillWidth: true
                spacing: Theme.space8

                Repeater {
                    id: foot

                    model: dialog.beside.buttons

                    delegate: Button {
                        required property int index
                        required property var modelData

                        objectName: "besideButton-" + modelData.action
                        variant: index === 0 ? Button.Primary : Button.Secondary
                        // The way out stays open.
                        enabled: !dialog.busy || modelData.action === "close"
                        text: modelData.text
                        onClicked: dialog.press(modelData.action)
                    }
                }
            }
        }
    }

    // A user name and a password beside each other.
    component Credentials: RowLayout {
        Layout.fillWidth: true
        spacing: Theme.space12
    }
}
