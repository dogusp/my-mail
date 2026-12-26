pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// "View source" (DESIGN §3.12): a message as it is on the wire, as plain text. It is made of parts that are
// there already: the dialog of the shortcuts and the text box of the licences.
Dialog {
    id: dialog

    // The core's object: `state`, `text`, `note`, `problem`, `tryAgain()`, `close()`.
    required property var source

    title: "Message source"
    preferredWidth: Theme.shortcutsWidth
    preferredHeight: Theme.shortcutsHeight
    initialFocusItem: source.state === "shown" ? box.area : closeButton
    onClosed: source.close()

    function show(fromKeyboard: bool) {
        if (fromKeyboard)
            openFromKeyboard()
        else
            openFromPointer()
    }

    Connections {
        target: dialog.source
        enabled: dialog.engaged

        // What it waited for is there: the keys scroll it, unless the user went elsewhere.
        function onStateChanged() {
            if (!dialog.closeButton.activeFocus && !failed.button.activeFocus)
                return
            const reason = dialog.keyboardFocus ? Qt.TabFocusReason : Qt.PopupFocusReason
            if (dialog.source.state === "shown")
                box.area.forceActiveFocus(reason)
            else if (dialog.source.state === "failed") {
                failed.button.forceActiveFocus(reason)
                failed.Accessible.announce(failed.title + ". " + dialog.source.problem)
            } else
                dialog.closeButton.forceActiveFocus(reason)
        }
    }

    contentItem: Item {
        PlainTextBox {
            id: box

            objectName: "sourceBox"
            textName: "sourceText"
            visible: dialog.source.state === "shown"
            anchors.fill: parent
            anchors.leftMargin: Theme.settingsContentPaddingLeft
            anchors.rightMargin: Theme.settingsContentPaddingRight
            anchors.topMargin: Theme.space12
            anchors.bottomMargin: note.visible ? note.height + 2 * Theme.space12 : Theme.space16
            name: "Source of the message"
            text: dialog.source.text
        }

        Label {
            id: note

            objectName: "sourceNote"
            visible: text.length > 0
            anchors.left: box.left
            anchors.right: box.right
            anchors.bottom: parent.bottom
            anchors.bottomMargin: Theme.space12
            textStyle: Label.Note
            tone: Label.Muted
            wrapMode: Text.Wrap
            text: dialog.source.note
        }

        Column {
            objectName: "sourceLoading"
            visible: dialog.source.state === "loading"
            anchors.fill: box
            topPadding: Theme.space14
            spacing: Theme.space14
            Accessible.role: Accessible.StaticText
            Accessible.name: "Getting the source"

            Repeater {
                model: [0.48, 0.70, 0.62]

                PlaceholderBar {
                    required property real modelData

                    part: modelData
                    space: box.width
                    height: Theme.space12
                }
            }
        }

        EmptyPicture {
            id: failed

            objectName: "sourceFailed"
            visible: dialog.source.state === "failed"
            anchors.fill: parent
            glyph: "warning"
            title: "Couldn't load the source"
            note: dialog.source.problem
            action: "Try again"
            onActed: dialog.source.tryAgain()
        }
    }
}
