import QtQuick
import MyMail

// Before a damaged file with keys is deleted (DESIGN §3.41): nothing can bring back what is only there, so my-mail asks. Keeping it
// has the focus.
KeyStep {
    id: step

    readonly property bool several: keys.damagedFiles > 1

    firstItem: keep

    // Another question than the one before, about other files, or the core works on it: nobody deletes with a key that was meant for
    // what stood here a moment ago.
    Connections {
        target: step.keys

        function onPieceChanged() {
            if (deleteNow.activeFocus)
                keep.forceActiveFocus(deleteNow.visualFocus ? Qt.TabFocusReason : Qt.OtherFocusReason)
        }
    }

    Label {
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
            id: keep

            objectName: "damagedKeep"
            variant: Button.Primary
            text: step.several ? "Keep the files" : "Keep the file"
            onClicked: step.cancelled()
        },
        TextButton {
            id: deleteNow

            objectName: "damagedDeleteNow"
            implicitHeight: Theme.controlLg
            tone: TextButton.Negative
            enabled: !step.keys.busy
            text: step.several ? "Delete them" : "Delete it"
            onClicked: step.keys.deleteDamaged()
        }
    ]
}
