import QtQuick
import MyMail

// The passphrase of our key, where it is needed (DESIGN §3.39, §3.40): the field, whether the key stays open, and Unlock. What came of
// it is the core's: `problem` stands under the field, and `busy` while the key is opened.
Column {
    id: form

    // Which message or draft it is for: what is typed for one isn't kept for another.
    property string piece
    property string problem
    property bool busy: false
    readonly property alias input: passphrase.input
    readonly property alias text: passphrase.text

    signal unlockRequested(string passphrase, bool kept)

    function unlock() {
        if (passphrase.text.length > 0 && !busy)
            unlockRequested(passphrase.text, kept.value === CheckMark.On)
    }

    topPadding: Theme.space4
    spacing: Theme.space10

    // Said, and the field has the keyboard again if it had it.
    onProblemChanged: {
        if (problem.length === 0 || !visible)
            return
        Accessible.announce(problem)
        if (held)
            input.forceActiveFocus(Qt.TabFocusReason)
    }
    // The keyboard was in it last; a button that is off for a moment loses it.
    property bool held: false
    readonly property bool inside: passphrase.input.activeFocus || kept.activeFocus || button.activeFocus
    onInsideChanged: if (inside) held = true
    onVisibleChanged: if (!visible) held = false

    SecretField {
        id: passphrase

        objectName: "messagePassphrase"
        width: parent.width
        purpose: form.piece
        label: "Passphrase of your key"
        problem: form.problem
        onAccepted: form.unlock()
    }

    CheckBox {
        id: kept

        objectName: "messageKeyKept"
        // The box stands under the field's edge; the room for the pointer goes beyond it.
        x: -Math.round((targetSize - Theme.checkBoxSize) / 2)
        width: parent.width - x
        showText: true
        text: "Keep it unlocked until my-mail closes"
        onToggleRequested: value = value === CheckMark.On ? CheckMark.Off : CheckMark.On
    }

    Row {
        spacing: Theme.space10

        Button {
            id: button

            objectName: "messageUnlock"
            size: Button.Small
            variant: Button.Primary
            enabled: passphrase.text.length > 0 && !form.busy
            text: "Unlock"
            onClicked: form.unlock()
        }

        Spinner {
            anchors.verticalCenter: parent.verticalCenter
            visible: form.busy
            running: form.busy
        }

        Label {
            anchors.verticalCenter: parent.verticalCenter
            visible: form.busy
            textStyle: Label.Note
            tone: Label.Soft
            text: "Unlocking…"
        }
    }
}
