pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// "Find a key for Paul Novak" (DESIGN §3.40): his mail domain and the public list, asked only when Look is pressed, and a file
// he gave the user. The words of what came of it are the core's (`KeySearch`, ARCHITECTURE §9.18).
Dialog {
    id: dialog

    required property var search

    // For this person; nobody is asked.
    function openFor(address: string, name: string, fromKeyboard: bool) {
        search.open(address, name)
        if (fromKeyboard)
            openFromKeyboard()
        else
            openFromPointer()
    }

    title: search.title
    header: null
    preferredWidth: Theme.findKeyWidth
    initialFocusItem: look
    // Others are asked only by a press of its own.
    initialHold: look.hold
    onClosed: search.close()

    Connections {
        target: dialog.search

        function onFinished() {
            dialog.close()
        }
        function onResultChanged() {
            if (dialog.search.result.length === 0)
                return
            const note = dialog.search.resultNote
            page.Accessible.announce(note.length > 0 ? dialog.search.result + " " + note : dialog.search.result)
        }
        function onFileProblemChanged() {
            if (dialog.search.fileProblem.length > 0)
                page.Accessible.announce(dialog.search.fileProblem)
        }
    }

    contentItem: ScrollPage {
        id: page

        implicitHeight: column.height
        followed: column
        contentHeight: column.height

        Column {
            id: column

            readonly property real room: width - leftPadding - rightPadding

            width: page.width
            topPadding: Theme.space20
            bottomPadding: Theme.space20
            leftPadding: Theme.space22
            rightPadding: Theme.space22
            spacing: Theme.space12

            Label {
                objectName: "findTitle"
                width: column.room
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Xl
                wrapMode: Text.Wrap
                text: dialog.title
                Accessible.role: Accessible.Heading
            }

            Label {
                objectName: "findMessage"
                width: column.room
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Note
                tone: Label.Muted
                wrapMode: Text.Wrap
                text: dialog.search.message
            }

            Column {
                width: column.room

                SettingRow {
                    objectName: "findPlaces"
                    width: parent.width
                    name: dialog.search.places
                    note: "Their own mail server first, then the public list"

                    Button {
                        id: look

                        objectName: "findLook"
                        size: Button.Small
                        enabled: !dialog.search.busy
                        text: dialog.search.lookText
                        onClicked: dialog.search.look()
                    }
                }

                // What came of it, under the places it came from.
                Item {
                    objectName: "findResult"
                    visible: dialog.search.result.length > 0
                    width: parent.width
                    implicitHeight: Math.max(found.implicitHeight, use.visible ? use.height : 0) + Theme.space10

                    Icon {
                        id: sign

                        y: Math.round((Theme.noteLine - height) / 2)
                        glyph: dialog.search.found ? "key" : "info"
                        color: Theme.muted
                    }

                    Column {
                        id: found

                        x: sign.width + Theme.space10
                        width: parent.width - x - (use.visible ? use.width + Theme.space12 : 0)

                        Label {
                            objectName: "findResultText"
                            width: parent.width
                            horizontalAlignment: Text.AlignLeft
                            textStyle: Label.Note
                            tone: Label.Soft
                            wrapMode: Text.Wrap
                            text: dialog.search.result
                        }
                        Label {
                            objectName: "findResultNote"
                            visible: text.length > 0
                            width: parent.width
                            horizontalAlignment: Text.AlignLeft
                            textStyle: Label.Note
                            tone: Label.Muted
                            wrapMode: Text.Wrap
                            text: dialog.search.resultNote
                        }
                    }

                    Button {
                        id: use

                        objectName: "findUse"
                        anchors.right: parent.right
                        visible: dialog.search.found
                        size: Button.Small
                        enabled: !dialog.search.busy
                        text: "Use it"
                        onClicked: dialog.search.useFound()
                    }
                }

                SettingRow {
                    objectName: "findFile"
                    width: parent.width
                    name: "A file they gave you"
                    note: "Key or certificate: .asc, .gpg, .cer, .pem"
                    last: true

                    Button {
                        objectName: "findChoose"
                        size: Button.Small
                        enabled: !dialog.search.busy
                        text: "Choose…"
                        onClicked: dialog.search.chooseFile()
                    }
                }

                Label {
                    objectName: "findFileProblem"
                    visible: text.length > 0
                    width: parent.width
                    topPadding: Theme.space8
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Note
                    tone: Label.Negative
                    wrapMode: Text.Wrap
                    text: dialog.search.fileProblem
                }
            }

            Button {
                objectName: "findClose"
                text: "Close"
                onClicked: {
                    dialog.closedFromKeyboard = visualFocus
                    dialog.close()
                }
            }
        }
    }
}
