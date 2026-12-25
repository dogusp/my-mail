pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The chosen message of the Outbox in place of the reading pane (DESIGN §3.8): what it waits for or
// what went wrong, in plain words, with what can be done about it (the core says what), and then its
// text. "Edit" makes it a draft again; my-mail never sends anything twice by itself.
Item {
    id: root

    required property var outbox
    // In the list's place: what the arrow back says; empty where the list stands beside it.
    property string backText

    signal leaveRequested()

    function focusPane(reason: int) {
        if (edit.visible)
            edit.forceActiveFocus(reason)
        else
            remove.takeKeys(reason)
    }

    // Back to the list, as in the reading pane.
    Keys.onEscapePressed: (event) => {
        event.accepted = event.modifiers === Qt.NoModifier
        if (event.accepted)
            root.leaveRequested()
    }

    Rectangle {
        objectName: "outboxGround"
        anchors.fill: parent
        color: Theme.pane
    }

    Toolbar {
        id: toolbar

        objectName: "outboxToolbar"
        anchors.left: parent.left
        anchors.right: parent.right
        name: "Message"
        visible: root.outbox.currentRow >= 0

        IconButton {
            objectName: "outboxBack"
            visible: root.backText.length > 0
            iconName: "chevron-left"
            text: root.backText
            shortcut: "Esc"
            onClicked: root.leaveRequested()
        }
        ToolbarPlace {
            text: root.backText.length > 0 ? "Outbox" : ""
            room: toolbar.width
        }
        ToolbarButton {
            id: edit

            objectName: "outboxEdit"
            visible: root.outbox.canEdit
            iconName: "pencil"
            text: "Edit"
            shortcut: "Enter"
            onClicked: root.outbox.act("edit")
        }
        ToolbarButton {
            id: remove

            objectName: "outboxDelete"
            iconName: "delete"
            text: "Delete"
            shortcut: "Delete"
            onClicked: root.outbox.act("delete")
        }

        trailing: IconButton {
            id: moreButton

            objectName: "outboxMore"
            visible: root.outbox.actions.length > 0
            iconName: "more"
            text: "More actions"
            onClicked: visualFocus ? more.openFromKeyboard() : more.open()

            Menu {
                id: more

                objectName: "outboxMoreMenu"
                name: moreButton.text
                x: moreButton.width - width
                y: moreButton.height + Theme.space4

                Repeater {
                    model: root.outbox.actionTexts

                    delegate: MenuItem {
                        required property int index
                        required property string modelData

                        text: modelData
                        onTriggered: root.outbox.act(root.outbox.actions[index])
                    }
                }
            }
        }
    }

    Rectangle {
        visible: toolbar.visible
        anchors.left: toolbar.left
        anchors.right: toolbar.right
        anchors.bottom: toolbar.bottom
        height: Theme.borderWidth
        color: Theme.border
    }

    Label {
        objectName: "outboxNothing"
        visible: root.outbox.currentRow < 0
        anchors.centerIn: parent
        width: parent.width - 2 * Theme.space32
        horizontalAlignment: Text.AlignHCenter
        textStyle: Label.Base
        tone: Label.Muted
        text: "Select a message to see what it waits for"
        wrapMode: Text.Wrap
    }

    Flickable {
        id: flick

        visible: root.outbox.currentRow >= 0
        anchors.top: toolbar.bottom
        anchors.left: parent.left
        anchors.right: parent.right
        anchors.bottom: parent.bottom
        contentWidth: width
        contentHeight: column.height
        boundsBehavior: Flickable.StopAtBounds
        clip: true

        T.ScrollBar.vertical: ScrollBar {}

        Column {
            id: column

            x: Theme.outboxPadding
            width: flick.width - 2 * x
            topPadding: Theme.space20
            bottomPadding: Theme.space24
            spacing: Theme.space14

            AnyScriptLabel {
                objectName: "outboxMessageSubject"
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.TitleLg
                text: root.outbox.subject
                wrapMode: Text.Wrap
                Accessible.role: Accessible.Heading
            }

            Item {
                width: parent.width
                height: Math.max(avatar.height, names.height)

                Avatar {
                    id: avatar

                    size: Theme.avatarLg
                    initials: root.outbox.initials
                }

                Column {
                    id: names

                    anchors.left: avatar.right
                    anchors.leftMargin: Theme.space12
                    anchors.right: parent.right
                    anchors.verticalCenter: parent.verticalCenter

                    Row {
                        width: parent.width
                        spacing: Theme.space4

                        AnyScriptLabel {
                            id: senderName

                            width: Math.min(implicitWidth, parent.width)
                            horizontalAlignment: Text.AlignLeft
                            textStyle: Label.Base
                            weight: Theme.weightSemiBold
                            text: root.outbox.sender
                            elide: Text.ElideRight
                        }
                        Label {
                            width: Math.min(implicitWidth, Math.max(0, parent.width - senderName.width - parent.spacing))
                            textStyle: Label.Base
                            tone: Label.Muted
                            text: "<" + root.outbox.address + ">"
                            elide: Text.ElideRight
                        }
                    }

                    AnyScriptLabel {
                        objectName: "outboxRecipients"
                        width: parent.width
                        horizontalAlignment: Text.AlignLeft
                        textStyle: Label.Md
                        tone: Label.Muted
                        text: root.outbox.recipients
                        wrapMode: Text.Wrap
                    }
                }
            }

            Rectangle {
                id: card

                objectName: "outboxCard"
                visible: root.outbox.problemTitle.length > 0
                width: parent.width
                height: words.height + 2 * Theme.space14
                radius: Theme.radiusCard
                color: Theme.window
                border.width: Theme.borderWidth
                border.color: Theme.border

                Icon {
                    objectName: "outboxCardIcon"
                    x: Theme.space16
                    y: Theme.space14
                    size: Theme.iconLg
                    glyph: root.outbox.kind === "unsure" ? "warning"
                         : root.outbox.kind === "failed" || root.outbox.kind === "sign-in" ? "error"
                         : root.outbox.kind === "offline" ? "offline" : "clock"
                    color: root.outbox.kind === "unsure" ? Theme.warning
                         : root.outbox.kind === "failed" || root.outbox.kind === "sign-in" ? Theme.negative
                         : Theme.muted
                }

                Column {
                    id: words

                    x: Theme.space16 + Theme.iconLg + Theme.space12
                    y: Theme.space14
                    width: parent.width - x - Theme.space16

                    Label {
                        objectName: "outboxProblem"
                        width: parent.width
                        textStyle: Label.Lg
                        weight: Theme.weightSemiBold
                        text: root.outbox.problemTitle
                        wrapMode: Text.Wrap
                    }
                    Label {
                        objectName: "outboxProblemText"
                        width: parent.width
                        textStyle: Label.Paragraph
                        tone: Label.Soft
                        text: root.outbox.problemText
                        wrapMode: Text.Wrap
                    }

                    Item {
                        width: 1
                        height: Theme.space12
                        visible: progress.visible
                    }
                    ProgressBar {
                        id: progress

                        objectName: "outboxProgress"
                        visible: root.outbox.progress >= 0
                        width: parent.width
                        radius: Theme.radiusProgress
                        value: root.outbox.progress
                        name: "Uploading"
                    }

                    UnlockForm {
                        objectName: "outboxUnlock"
                        visible: root.outbox.asksPassphrase
                        width: Math.min(parent.width, Theme.scaled(Theme.keyDialogWidth))
                        piece: root.outbox.passphrasePiece
                        problem: root.outbox.passphraseProblem
                        busy: root.outbox.unlocking
                        onUnlockRequested: (passphrase, kept) => root.outbox.unlock(passphrase, kept)
                    }

                    Flow {
                        width: parent.width
                        topPadding: Theme.space12
                        spacing: Theme.space8
                        visible: root.outbox.actions.length > 0

                        Repeater {
                            model: root.outbox.actionTexts

                            delegate: Button {
                                required property int index
                                required property string modelData

                                objectName: "outboxAction" + index
                                size: Button.Small
                                // What the core advises, if it advises anything.
                                variant: index === 0 && root.outbox.hasPrimary ? Button.Primary : Button.Secondary
                                text: modelData
                                onClicked: root.outbox.act(root.outbox.actions[index])
                            }
                        }
                    }
                }

                Accessible.role: Accessible.Grouping
                Accessible.name: root.outbox.problemTitle
            }

            AnyScriptLabel {
                objectName: "outboxBody"
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Lg
                text: root.outbox.bodyText
                wrapMode: Text.Wrap
            }
        }
    }
}
