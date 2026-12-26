import QtQuick
import MyMail

// Before a key is removed (DESIGN §3.41): nothing can bring it back, so my-mail asks. Keeping it has the focus.
KeyStep {
    id: step

    firstItem: keep

    // How many messages need the key comes a moment after the question. Whoever listens hears it too: the keyboard stays where it is.
    signal announced(string text)
    // The step this is, once its own words are there: those are read with the dialog.
    property int turn: -1

    function listen() {
        turn = keys.turns
    }

    onAnnounced: (text) => words.Accessible.announce(text)
    Component.onCompleted: Qt.callLater(listen)

    Connections {
        target: step.keys

        function onMessageChanged() {
            if (step.turn === step.keys.turns && step.keys.message.length > 0)
                step.announced(step.keys.message)
        }
    }

    Label {
        id: words

        objectName: "keyMessage"
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Paragraph
        tone: Label.Soft
        wrapMode: Text.Wrap
        text: step.keys.message
    }

    BoxedNote {
        objectName: "keyNotice"
        width: parent.width
        text: step.keys.notice
    }

    KeyWait {
        keys: step.keys
    }

    buttons: [
        Button {
            id: keep

            objectName: "keyKeep"
            variant: Button.Primary
            text: "Keep the key"
            onClicked: step.cancelled()
        },
        Button {
            objectName: "keySaveFirst"
            enabled: !step.keys.busy
            text: "Save a backup…"
            onClicked: step.keys.saveFirst()
        },
        TextButton {
            objectName: "keyRemoveNow"
            implicitHeight: Theme.controlLg
            tone: TextButton.Negative
            enabled: !step.keys.busy
            text: "Remove"
            onClicked: step.keys.remove()
        }
    ]
}
