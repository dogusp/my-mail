pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// "Mail like this one" (DESIGN §3.42): the short form of a new rule, from "Always do this with such mail…" in a
// message's menu. "More…" opens the whole editor, filled in.
Dialog {
    id: dialog

    required property var editor

    signal folderRequested(int line, Item anchor, bool fromKeyboard)

    readonly property var action: editor.actions[0] ?? ({})

    title: editor.title
    preferredWidth: Theme.ruleLikeWidth
    header: null
    initialFocusItem: folder

    onClosed: if (editor.page === "like") editor.close()

    Connections {
        target: dialog.editor
        enabled: dialog.visible

        function onRefused() {
            if (dialog.action.wrong)
                folder.forceActiveFocus(Qt.TabFocusReason)
        }

        function onAnnouncement(text: string) {
            page.Accessible.announce(text)
        }
    }

    contentItem: ScrollPage {
        id: page

        implicitHeight: form.height
        contentHeight: form.height
        followed: form
        clip: contentHeight > height

        Column {
            id: form

            readonly property real room: width - leftPadding - rightPadding

            width: page.width
            topPadding: Theme.space20
            leftPadding: Theme.space22
            rightPadding: Theme.space22
            bottomPadding: Theme.space20
            spacing: Theme.space12

            Label {
                objectName: "ruleLikeTitle"
                width: form.room
                textStyle: Label.Xl
                wrapMode: Text.Wrap
                text: dialog.editor.title
                Accessible.role: Accessible.Heading
            }

            Column {
                width: form.room

                CheckBox {
                    objectName: "likeFrom"
                    visible: dialog.editor.fromText.length > 0
                    x: -Theme.space8
                    width: Math.min(implicitWidth, parent.width - x)
                    showText: true
                    text: dialog.editor.fromText
                    value: dialog.editor.fromOn ? CheckMark.On : CheckMark.Off
                    onToggleRequested: dialog.editor.tick("from", !dialog.editor.fromOn)
                }

                CheckBox {
                    objectName: "likeWord"
                    visible: dialog.editor.wordText.length > 0
                    x: -Theme.space8
                    width: Math.min(implicitWidth, parent.width - x)
                    showText: true
                    text: dialog.editor.wordText
                    value: dialog.editor.wordOn ? CheckMark.On : CheckMark.Off
                    onToggleRequested: dialog.editor.tick("word", !dialog.editor.wordOn)
                }
            }

            Column {
                width: form.room
                spacing: Theme.space4

                SelectField {
                    id: folder

                    objectName: "likeFolder"
                    width: parent.width
                    label: "Move to"
                    iconName: "folder"
                    value: dialog.editor.folderText
                    onOpenRequested: dialog.folderRequested(0, folder, true)
                }

                Label {
                    objectName: "likeMistake"
                    visible: text.length > 0
                    width: parent.width
                    textStyle: Label.Sm
                    tone: Label.Negative
                    wrapMode: Text.Wrap
                    text: dialog.action.mistake ?? ""
                }
            }

            CheckBox {
                objectName: "likeAlso"
                x: Theme.space22 - Theme.space8
                width: Math.min(implicitWidth, form.room)
                showText: true
                text: dialog.editor.alsoText
                value: dialog.editor.also ? CheckMark.On : CheckMark.Off
                onToggleRequested: dialog.editor.chooseAlso(!dialog.editor.also)
            }

            NoticeBar {
                objectName: "likeNotice"
                visible: dialog.editor.notice.length > 0
                width: form.room
                iconName: "info"
                iconColor: Theme.muted
                message: dialog.editor.notice
            }

            Flow {
                width: form.room
                topPadding: Theme.space4
                spacing: Theme.space8

                Button {
                    objectName: "likeSave"
                    variant: Button.Primary
                    text: "Make the rule"
                    enabled: dialog.editor.canSave
                    onClicked: dialog.editor.save()
                }

                Button {
                    objectName: "likeMore"
                    text: "More…"
                    onClicked: dialog.editor.more()
                }

                Button {
                    objectName: "likeCancel"
                    text: "Cancel"
                    onClicked: {
                        dialog.closedFromKeyboard = visualFocus
                        dialog.close()
                    }
                }
            }
        }
    }
}
