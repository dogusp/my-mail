pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// How links to addresses come to open in my-mail (DESIGN §3.23): three steps in the desktop's settings, or a
// command, and a link to try. my-mail cannot do it itself, and says so.
Dialog {
    id: dialog

    // The core's (ARCHITECTURE §9.13): `linkCommand`, `copyLinkCommand()`, `tryMailLink()`.
    required property var notices

    readonly property var steps: [["Open your desktop's settings."], ["Find ", "Default applications", "."],
                                  ["For ", "Mail", ", choose ", "my-mail", "."]]

    title: "Open mail links in my-mail"
    preferredWidth: Theme.mailLinkWidth
    header: null
    initialFocusItem: done

    contentItem: Flickable {
        id: page

        // Large text in a low window: it scrolls.
        implicitHeight: column.implicitHeight
        contentWidth: width
        contentHeight: column.implicitHeight
        interactive: contentHeight > height
        boundsBehavior: Flickable.StopAtBounds
        clip: true

        Column {
            id: column

            readonly property real room: width - leftPadding - rightPadding

            width: page.width
            topPadding: Theme.space22
            leftPadding: Theme.space24
            rightPadding: Theme.space24
            bottomPadding: Theme.space20
            spacing: Theme.space10

            Label {
                width: column.room
                textStyle: Label.Xl
                wrapMode: Text.Wrap
                text: dialog.title
                Accessible.role: Accessible.Heading
            }

            Label {
                width: column.room
                textStyle: Label.Paragraph
                tone: Label.Soft
                wrapMode: Text.Wrap
                text: "Your desktop decides which app opens them, and apps can't change that for you."
            }

            Repeater {
                model: dialog.steps

                Item {
                    id: step

                    required property int index
                    required property var modelData

                    width: column.room
                    implicitHeight: Math.max(number.height, words.implicitHeight)

                    Rectangle {
                        id: number

                        width: Theme.stepNumber
                        height: width
                        radius: width / 2
                        color: Theme.selectionInactive

                        Label {
                            anchors.centerIn: parent
                            textStyle: Label.Sm
                            weight: Theme.weightSemiBold
                            tone: Label.Soft
                            text: step.index + 1
                            Accessible.ignored: true
                        }
                    }

                    Flow {
                        id: words

                        x: number.width + Theme.space12
                        width: parent.width - x

                        // Every second part is a name to look for.
                        Repeater {
                            model: step.modelData

                            Label {
                                required property int index
                                required property string modelData

                                textStyle: Label.Base
                                weight: index % 2 === 1 ? Theme.weightSemiBold : Theme.weightRegular
                                tone: index % 2 === 1 ? Label.Normal : Label.Soft
                                text: modelData
                                Accessible.ignored: true
                            }
                        }
                    }

                    Accessible.role: Accessible.ListItem
                    Accessible.name: (index + 1) + ". " + modelData.join("")
                }
            }

            Label {
                width: column.room
                topPadding: Theme.space6
                textStyle: Label.Note
                tone: Label.Muted
                wrapMode: Text.Wrap
                text: "Or run this in a terminal; it works on most desktops:"
            }

            CopyBox {
                objectName: "linkCommand"
                width: column.room
                whole: true
                text: dialog.notices.linkCommand
                buttonName: "Copy the command"
                onCopyRequested: dialog.notices.copyLinkCommand()
            }

            Item {
                width: column.room
                implicitHeight: buttons.implicitHeight + Theme.space8

                Flow {
                    id: buttons

                    y: Theme.space8
                    width: parent.width
                    spacing: Theme.space8
                    layoutDirection: Qt.RightToLeft

                    Button {
                        id: done

                        objectName: "linkDone"
                        variant: Button.Primary
                        text: "Done"
                        onClicked: {
                            dialog.closedFromKeyboard = visualFocus
                            dialog.close()
                        }
                    }

                    Button {
                        objectName: "linkTry"
                        text: "Try a mail link"
                        onClicked: dialog.notices.tryMailLink()
                    }
                }
            }
        }
    }
}
