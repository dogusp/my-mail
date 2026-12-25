import QtQuick
import MyMail

// "What does encrypting do?", from the menu of Encrypt (DESIGN §3.40): what it does, and what it can't do (§3.41).
Dialog {
    id: dialog

    title: "What does encrypting do?"
    header: null
    preferredWidth: Theme.keyDialogWidth
    initialFocusItem: done

    contentItem: ScrollPage {
        id: page

        implicitHeight: column.height
        followed: column
        contentHeight: column.height

        Column {
            id: column

            readonly property real room: width - leftPadding - rightPadding

            width: page.width
            topPadding: Theme.space22
            bottomPadding: Theme.space20
            leftPadding: Theme.space24
            rightPadding: Theme.space24
            spacing: Theme.space12

            Label {
                width: column.room
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Xl
                wrapMode: Text.Wrap
                text: dialog.title
                Accessible.role: Accessible.Heading
            }

            Label {
                objectName: "encryptDoes"
                width: column.room
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Paragraph
                tone: Label.Soft
                wrapMode: Text.Wrap
                text: "Only the people it goes to, and you, can read the text and files. It is signed too, so they see that it is from you "
                      + "and that nobody changed it."
            }

            Label {
                width: column.room
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Base
                weight: Theme.weightSemiBold
                wrapMode: Text.Wrap
                text: "What it can't do"
                Accessible.role: Accessible.Heading
            }

            KeyLimitLines {
                width: column.room
            }

            Row {
                anchors.right: parent.right
                anchors.rightMargin: parent.rightPadding

                Button {
                    id: done

                    objectName: "encryptHelpClose"
                    variant: Button.Primary
                    text: "Close"
                    onClicked: dialog.close()
                }
            }
        }
    }
}
