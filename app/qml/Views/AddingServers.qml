pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import MyMail

// "Your mail servers" (DESIGN §3.34): the fields of incoming and outgoing mail. What is typed stays here until
// the card is left; `form` fills the fields in when the card comes (`fill()`) and marks what can't be right.
ColumnLayout {
    id: form

    // `AddAccount.form`.
    required property var values
    property bool same: true
    // One pane at a time (§3.44): the server has a line of its own.
    property bool narrow: false

    // `Enter` in a field.
    signal accepted()

    // The two ways to begin, both encrypted.
    readonly property list<string> encryptions: ["From the start", "STARTTLS"]

    function fill() {
        conceal()
        for (const [block, given] of [[incoming, values.incoming], [outgoing, values.outgoing]]) {
            block.host.text = given.host
            block.port.text = given.port
            block.startTls = given.startTls
            block.user.text = given.user
        }
        same = values.same
    }

    // The passwords are hidden again.
    function conceal() {
        incoming.password.conceal()
        outgoing.password.conceal()
    }

    function forget() {
        conceal()
        incoming.password.text = ""
        outgoing.password.text = ""
    }

    function typed(which: string): var {
        const block = which === "incoming" ? incoming : outgoing
        const sign = form.same ? incoming : block
        return { host: block.host.text, port: block.port.text, startTls: block.startTls,
                 user: sign.user.text, password: sign.password.text }
    }

    // The field by the name the core has for it: "incoming.port".
    function field(name: string): Item {
        const [which, part] = name.split(".")
        const block = which === "outgoing" ? outgoing : incoming
        switch (part) {
        case "port": return block.port.input
        case "user": return block.user.input
        case "password": return block.password.input
        default: return block.host.input
        }
    }

    spacing: Theme.space14

    component Server: ColumnLayout {
        id: block

        required property string name
        required property string title
        // What the core says of each field.
        required property var given
        property bool signs: true
        property bool startTls: false
        readonly property alias host: hostField
        readonly property alias port: portField
        readonly property alias user: userField
        readonly property alias password: passwordField

        Layout.fillWidth: true
        spacing: Theme.space8

        Label {
            Layout.fillWidth: true
            textStyle: Label.Base
            weight: Theme.weightSemiBold
            text: block.title
            Accessible.role: Accessible.Heading
        }

        GridLayout {
            Layout.fillWidth: true
            columns: form.narrow ? 2 : 3
            columnSpacing: Theme.space12
            rowSpacing: Theme.space8

            TextField {
                id: hostField

                objectName: block.name + "Host"
                Layout.fillWidth: true
                Layout.columnSpan: form.narrow ? 2 : 1
                Layout.alignment: Qt.AlignTop
                label: "Server"
                problem: block.given.hostProblem
                onAccepted: form.accepted()
            }

            TextField {
                id: portField

                objectName: block.name + "Port"
                Layout.fillWidth: form.narrow
                Layout.preferredWidth: Theme.scaled(Theme.settingWordsLeast / 2)
                Layout.alignment: Qt.AlignTop
                label: "Port"
                problem: block.given.portProblem
                onAccepted: form.accepted()
            }

            Column {
                Layout.alignment: Qt.AlignTop
                spacing: Theme.space4

                Label {
                    textStyle: Label.Sm
                    tone: Label.Muted
                    text: "Encryption"
                    Accessible.ignored: true
                }

                DropDown {
                    objectName: block.name + "Encryption"
                    implicitHeight: Theme.controlLg
                    name: "Encryption, " + block.title
                    choices: form.encryptions
                    currentIndex: block.startTls ? 1 : 0
                    onChosen: (index) => block.startTls = index === 1
                }
            }
        }

        RowLayout {
            Layout.fillWidth: true
            visible: block.signs
            spacing: Theme.space12

            TextField {
                id: userField

                objectName: block.name + "User"
                Layout.fillWidth: true
                Layout.preferredWidth: 1
                Layout.alignment: Qt.AlignTop
                label: "User name"
                problem: block.given.userProblem
                onAccepted: form.accepted()
            }

            TextField {
                id: passwordField

                objectName: block.name + "Password"
                Layout.fillWidth: true
                Layout.preferredWidth: 1
                Layout.alignment: Qt.AlignTop
                secret: true
                label: "Password"
                placeholder: form.values.passwordHint
                problem: block.given.passwordProblem
                onAccepted: form.accepted()
            }
        }
    }

    Server {
        id: incoming

        name: "incoming"
        title: "Incoming mail (IMAP)"
        given: form.values.incoming
    }

    Server {
        id: outgoing

        name: "outgoing"
        title: "Outgoing mail (SMTP)"
        given: form.values.outgoing
        signs: !form.same
    }

    CheckBox {
        objectName: "sameSignIn"
        Layout.fillWidth: true
        Layout.leftMargin: -Theme.space8
        showText: true
        text: "Same user name and password"
        value: form.same ? CheckMark.On : CheckMark.Off
        onToggleRequested: form.same = !form.same
    }
}
