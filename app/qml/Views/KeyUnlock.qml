import QtQuick
import MyMail

// One's key is locked, for those who chose to be asked (DESIGN §3.39, §3.41). What waited for it goes on by itself.
KeyStep {
    id: step

    // Until my-mail closes, whatever the setting says.
    property bool kept: false

    function go() {
        if (passphrase.text.length > 0 && !keys.busy)
            keys.unlock(passphrase.text, kept)
    }

    firstItem: passphrase.input

    SecretField {
        id: passphrase

        objectName: "keyPassphrase"
        width: parent.width
        purpose: step.keys.piece
        label: "Passphrase of your key"
        problem: step.keys.problem
        onProblemChanged: {
            if (problem.length === 0)
                return
            Accessible.announce(problem)
            input.forceActiveFocus(Qt.TabFocusReason)
        }
        onAccepted: step.go()
    }

    CheckBox {
        objectName: "keyKept"
        width: parent.width
        showText: true
        text: "Keep it unlocked until my-mail closes"
        value: step.kept ? CheckMark.On : CheckMark.Off
        onToggleRequested: step.kept = !step.kept
    }

    Row {
        objectName: "keyWait"
        visible: step.keys.busy && step.keys.busyText.length > 0
        spacing: Theme.space10

        Spinner {
            anchors.verticalCenter: parent.verticalCenter
            running: step.keys.busy
        }

        Label {
            textStyle: Label.Note
            tone: Label.Soft
            text: step.keys.busyText
        }
    }

    buttons: [
        Button {
            objectName: "keyUnlock"
            variant: Button.Primary
            enabled: passphrase.text.length > 0 && !step.keys.busy
            text: "Unlock"
            onClicked: step.go()
        },
        Button {
            objectName: "keyCancel"
            text: "Cancel"
            onClicked: step.cancelled()
        }
    ]
}
