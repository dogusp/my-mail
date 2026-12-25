import QtQuick
import MyMail

// A new passphrase, twice (DESIGN §3.41): for a backup, or for one's own key when my-mail asks for it. What is easy to guess
// is said when the field is left or the button is pressed, never while one types. The button waits until both are the same.
KeyStep {
    id: step

    readonly property bool backup: keys.step === "backup"
    readonly property bool same: first.text.length > 0 && first.text === again.text

    function go() {
        if (!same || keys.busy)
            return
        if (!keys.takePassphrase(first.text, again.text))
            first.input.forceActiveFocus(Qt.TabFocusReason)
    }

    firstItem: first.input

    Label {
        objectName: "keyMessage"
        visible: text.length > 0
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Paragraph
        tone: Label.Soft
        wrapMode: Text.Wrap
        text: step.keys.message
    }

    BoxedNote {
        objectName: "keyNotice"
        visible: text.length > 0
        width: parent.width
        glyph: "warning"
        inkColor: Theme.warning
        text: step.keys.notice
    }

    Column {
        width: parent.width
        spacing: Theme.space4

        SecretField {
            id: first

            objectName: "keyPassphrase"
            width: parent.width
            purpose: step.keys.piece
            label: step.backup ? "Passphrase for the backup" : "Passphrase of your key"
            problem: step.keys.passphraseProblem
            onTyped: step.keys.passphraseChanges(text)
            onProblemChanged: if (problem.length > 0) Accessible.announce(problem)
            onAccepted: again.input.forceActiveFocus(Qt.TabFocusReason)

            Connections {
                target: first.input

                function onActiveFocusChanged() {
                    if (!first.input.activeFocus)
                        step.keys.lookAtPassphrase(first.text)
                }
            }
        }

        Label {
            objectName: "keyAdvice"
            visible: !first.invalid
            width: parent.width
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Sm
            tone: Label.Muted
            wrapMode: Text.Wrap
            text: "At least 12 characters. Write it down on paper."
        }
    }

    SecretField {
        id: again

        objectName: "keyAgain"
        width: parent.width
        purpose: step.keys.piece
        label: "Again"
        onAccepted: step.go()
    }

    KeyWait {
        keys: step.keys
    }

    buttons: [
        Button {
            objectName: "keyContinue"
            variant: Button.Primary
            enabled: step.same && !step.keys.busy
            text: step.backup ? "Save the backup…" : "Continue"
            onClicked: step.go()
        },
        TextButton {
            objectName: "keyLater"
            visible: step.backup
            enabled: !step.keys.busy
            implicitHeight: Theme.controlLg
            text: "Later"
            onClicked: step.keys.later()
        },
        Button {
            objectName: "keyCancel"
            visible: !step.backup
            text: "Cancel"
            onClicked: step.cancelled()
        }
    ]
}
