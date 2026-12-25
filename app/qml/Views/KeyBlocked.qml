import QtQuick
import MyMail

// In place of the question before a key is removed (DESIGN §3.41), while a damaged file that may have it too is kept.
KeyStep {
    id: step

    // To the notice about the file, in Settings → Encryption.
    signal shown()

    firstItem: showIt

    Label {
        objectName: "keyMessage"
        width: parent.width
        horizontalAlignment: Text.AlignLeft
        textStyle: Label.Paragraph
        tone: Label.Soft
        wrapMode: Text.Wrap
        text: step.keys.message
    }

    buttons: [
        Button {
            id: showIt

            objectName: "keyShowDamaged"
            variant: Button.Primary
            text: "Show it"
            onClicked: step.shown()
        },
        Button {
            objectName: "keyCloseBlocked"
            text: "Close"
            onClicked: step.cancelled()
        }
    ]
}
