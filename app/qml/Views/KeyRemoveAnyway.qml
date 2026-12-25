import QtQuick
import MyMail

// Before a key is removed that drafts, or messages waiting to be sent, are encrypted for alone (DESIGN §3.41): nobody could open them
// again, so my-mail asks with their number. Going back has the focus.
KeyStep {
    id: step

    firstItem: cancel

    // The same question with another number, or the core works on it: nobody removes with a key that was meant for what stood here a
    // moment ago.
    Connections {
        target: step.keys

        function onPieceChanged() {
            if (removeAnyway.activeFocus)
                cancel.forceActiveFocus(removeAnyway.visualFocus ? Qt.TabFocusReason : Qt.OtherFocusReason)
        }
        function onMessageChanged() {
            // The title is the same, so nothing else says it to who can't see it.
            if (step.keys.step === "remove-anyway" && step.keys.message.length > 0)
                message.Accessible.announce(step.keys.message)
        }
    }

    Label {
        id: message

        objectName: "keyMessage"
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Paragraph
        tone: Label.Soft
        wrapMode: Text.Wrap
        text: step.keys.message
    }

    KeyWait {
        keys: step.keys
    }

    buttons: [
        Button {
            id: cancel

            objectName: "keyCancelRemoval"
            variant: Button.Primary
            text: "Cancel"
            onClicked: step.cancelled()
        },
        TextButton {
            id: removeAnyway

            objectName: "keyRemoveAnyway"
            implicitHeight: Theme.controlLg
            tone: TextButton.Negative
            enabled: !step.keys.busy
            text: "Remove anyway"
            onClicked: step.keys.remove()
        }
    ]
}
