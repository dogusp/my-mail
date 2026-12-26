pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// "Are these the same person?" (DESIGN §3.38): two contacts of one account side by side, and what one of them would be. The core (`twins`)
// brings one pair after the other. Esc and "Later" leave them as they are, to be asked again.
Dialog {
    id: dialog

    // The core's `ContactTwins`.
    required property var twins

    // It was closed by an answer.
    property bool settled: false
    readonly property bool below: width < Theme.scaled(Theme.contactFormWidth) - Theme.space8

    function show(byKeyboard: bool) {
        settled = false
        if (byKeyboard)
            openFromKeyboard()
        else
            openFromPointer()
    }

    objectName: "contactTwins"
    title: twins.title
    header: null
    preferredWidth: Theme.scaled(Theme.contactFormWidth)
    leftPadding: Theme.space22
    rightPadding: Theme.space22
    topPadding: Theme.space20
    bottomPadding: Theme.space20
    initialFocusItem: joinButton
    initialHold: joinButton.hold

    onAboutToHide: {
        if (!settled) {
            settled = true
            twins.later()
        }
    }

    Connections {
        target: dialog.twins

        function onFinished() {
            dialog.settled = true
            dialog.close()
        }
        // The next pair is said, as the keyboard stays on its button.
        function onCountTextChanged() {
            // A quick second press was meant for the pair before.
            joinButton.hold.rest()
            if (dialog.opened)
                dialog.contentItem.Accessible.announce(dialog.twins.countText)
        }
    }

    component Side: Rectangle {
        id: side

        required property var person

        implicitHeight: words.height + 2 * Theme.space12
        radius: Theme.radiusCard
        color: Theme.window
        border.width: Theme.borderWidth
        border.color: Theme.border

        Column {
            id: words

            x: Theme.space14
            y: Theme.space12
            width: parent.width - 2 * x
            spacing: Theme.space8

            Item {
                width: parent.width
                implicitHeight: Math.max(face.height, who.height)

                ContactFace {
                    id: face

                    anchors.verticalCenter: parent.verticalCenter
                    size: Theme.avatarSm
                    textSize: Theme.textSm
                    initials: side.person.initials ?? ""
                }
                Column {
                    id: who

                    anchors.left: face.right
                    anchors.leftMargin: Theme.space10
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter

                    AnyScriptLabel {
                        objectName: "twinName"
                        width: parent.width
                        horizontalAlignment: Text.AlignLeft
                        textStyle: Label.Base
                        weight: Theme.weightMedium
                        text: side.person.name ?? ""
                        wrapMode: Text.Wrap
                        Accessible.ignored: true
                    }
                    AnyScriptLabel {
                        width: parent.width
                        horizontalAlignment: Text.AlignLeft
                        textStyle: Label.Sm
                        tone: Label.Muted
                        text: side.person.place ?? ""
                        wrapMode: Text.Wrap
                        Accessible.ignored: true
                    }
                }
            }
            Column {
                width: parent.width

                Repeater {
                    model: side.person.lines ?? []

                    AnyScriptLabel {
                        required property string modelData

                        width: words.width
                        horizontalAlignment: Text.AlignLeft
                        textStyle: Label.Md
                        tone: Label.Soft
                        text: modelData
                        wrapMode: Text.Wrap
                        Accessible.ignored: true
                    }
                }
            }
        }

        Accessible.role: Accessible.StaticText
        Accessible.name: [person.name, person.place, ...(person.lines ?? [])].filter(part => part).join(", ")
    }

    contentItem: FocusScope {
        implicitHeight: column.height + buttons.height + Theme.space18
        // From the buttons, which stand under what scrolls.
        Keys.onPressed: (event) => event.accepted = middle.scrollWith(event)

        ScrollPage {
            id: middle

            objectName: "twinsMiddle"
            width: parent.width
            height: Math.max(0, parent.height - buttons.height - Theme.space18)
            followed: column
            barLasts: true
            contentHeight: column.height
            clip: interactive

            Column {
                id: column

                width: parent.width
                spacing: Theme.space14

                Column {
                    width: parent.width

                    Label {
                        objectName: "twinsTitle"
                        width: parent.width
                        textStyle: Label.Heading
                        text: dialog.twins.title
                        wrapMode: Text.Wrap
                        Accessible.role: Accessible.Heading
                    }
                    Label {
                        objectName: "twinsCount"
                        width: parent.width
                        textStyle: Label.Md
                        tone: Label.Muted
                        text: dialog.twins.countText
                        wrapMode: Text.Wrap
                    }
                }
                Flow {
                    id: pair

                    readonly property real side: dialog.below ? width : Math.floor((width - spacing) / 2)
                    readonly property real tallest: dialog.below ? 0 : Math.max(leftSide.implicitHeight, rightSide.implicitHeight)

                    width: parent.width
                    spacing: Theme.space12

                    Side {
                        id: leftSide

                        objectName: "twinLeft"
                        width: pair.side
                        height: Math.max(implicitHeight, pair.tallest)
                        person: dialog.twins.left
                    }
                    Side {
                        id: rightSide

                        objectName: "twinRight"
                        width: pair.side
                        height: Math.max(implicitHeight, pair.tallest)
                        person: dialog.twins.right
                    }
                }
                AnyScriptLabel {
                    objectName: "twinsTogether"
                    width: parent.width
                    horizontalAlignment: Text.AlignLeft
                    textStyle: Label.Md
                    tone: Label.Muted
                    text: dialog.twins.togetherText
                    wrapMode: Text.Wrap
                }
                CalendarNotice {
                    objectName: "twinsLoss"
                    width: parent.width
                    notice: ({ icon: "warning", text: dialog.twins.lossText })
                    onPane: true
                }
            }
        }

        Flow {
            id: buttons

            anchors.bottom: parent.bottom
            width: parent.width
            spacing: Theme.space8

            Button {
                id: joinButton

                objectName: "twinsJoin"
                variant: Button.Primary
                text: "Make them one"
                onClicked: dialog.twins.join()
            }
            Button {
                id: apartButton

                objectName: "twinsApart"
                text: "Leave them apart"
                onClicked: dialog.twins.keepApart()
            }
            // The rest of the line, so that "Later" stands at the right where it fits.
            Item {
                readonly property real rest: buttons.width - joinButton.width - apartButton.width - laterButton.width - 3 * buttons.spacing

                visible: rest > 0
                width: Math.max(0, rest)
                height: Theme.space2
            }
            TextButton {
                id: laterButton

                objectName: "twinsLater"
                text: "Later"
                onClicked: dialog.close()
            }
        }
    }
}
