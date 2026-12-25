import QtQuick
import MyMail

// A file with a key from elsewhere (DESIGN §3.41): its name, its password if it has one, and why it can't be used.
KeyStep {
    id: step

    readonly property bool refused: keys.problem.length > 0

    function go() {
        if (!keys.busy && password.text.length > 0)
            keys.openFile(password.text)
    }

    firstItem: keys.needsPassword ? password.input : refused ? other : cancel

    Rectangle {
        objectName: "keyFile"
        width: parent.width
        implicitHeight: Math.max(names.implicitHeight, Theme.icon) + 2 * Theme.space12
        radius: Theme.radiusCard
        color: Theme.window
        border.width: Theme.borderWidth
        border.color: Theme.border

        Icon {
            x: Theme.space14
            anchors.verticalCenter: parent.verticalCenter
            glyph: "file"
            color: Theme.muted
        }

        Column {
            id: names

            x: Theme.space14 + Theme.icon + Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            width: parent.width - x - Theme.space14

            Label {
                objectName: "keyFileName"
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Base
                elide: Text.ElideMiddle
                text: step.keys.fileName
                Accessible.ignored: true
            }

            Label {
                visible: text.length > 0
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Sm
                tone: Label.Muted
                elide: Text.ElideRight
                text: step.keys.fileNote
                Accessible.ignored: true
            }
        }

        Accessible.role: Accessible.StaticText
        Accessible.name: step.keys.fileName + (step.keys.fileNote.length > 0 ? ". " + step.keys.fileNote : "")
    }

    SecretField {
        id: password

        objectName: "keyFilePassword"
        visible: step.keys.needsPassword
        width: parent.width
        purpose: step.keys.piece
        label: "Password of the file"
        problem: step.keys.passphraseProblem
        onProblemChanged: if (problem.length > 0) Accessible.announce(problem)
        onAccepted: step.go()
    }

    Label {
        visible: text.length > 0
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: step.keys.message
    }

    KeyWait {
        keys: step.keys
    }

    buttons: [
        Button {
            objectName: "keyOpenFile"
            visible: step.keys.needsPassword
            enabled: password.text.length > 0 && !step.keys.busy
            variant: Button.Primary
            text: "Open"
            onClicked: step.go()
        },
        Button {
            id: other

            objectName: "keyOtherFile"
            visible: step.refused
            variant: Button.Primary
            text: "Choose another file…"
            onClicked: step.keys.chooseFile()
        },
        Button {
            id: cancel

            objectName: "keyCancel"
            text: "Cancel"
            onClicked: step.cancelled()
        }
    ]
}
