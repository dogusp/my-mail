pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The editor of a rule (DESIGN §3.42). The core (`RuleEditor`, ARCHITECTURE §9.13) has every line, says where the
// rule would run and what is wrong with it, and keeps what is written until it is saved or thrown away; Esc leaves
// with "Changes discarded" and Undo.
Dialog {
    id: dialog

    required property var editor

    signal folderRequested(int line, Item anchor, bool fromKeyboard)

    readonly property alias tests: tests
    readonly property alias exceptions: exceptions
    readonly property alias actions: actions

    title: editor.title
    preferredWidth: Theme.ruleDialogWidth
    header: null
    initialFocusItem: nameField.input

    onAboutToShow: {
        nameField.text = editor.name
        page.contentY = 0
    }
    onClosed: if (editor.page === "editor") editor.close()

    Connections {
        target: dialog.editor
        enabled: dialog.visible

        function onRefused() {
            if (tests.focusWrong() || exceptions.focusWrong() || actions.focusWrong())
                return
            if (dialog.editor.actionMistake.length > 0)
                actions.addButton.forceActiveFocus(Qt.TabFocusReason)
            else if (dialog.editor.notice.length > 0)
                page.Accessible.announce(dialog.editor.notice)
        }

        function onAnnouncement(text: string) {
            page.Accessible.announce(text)
        }
    }

    Shortcut {
        sequence: "Ctrl+S"
        enabled: dialog.opened && dialog.editor.canSave
        onActivated: dialog.editor.save()
    }

    component Heading: Label {
        textStyle: Label.Base
        weight: Theme.weightMedium
        Accessible.role: Accessible.Heading
    }

    contentItem: Item {
        implicitHeight: page.contentHeight + foot.height
        // From the buttons too, which stand under what scrolls.
        Keys.onPressed: (event) => event.accepted = page.scrollWith(event)

        ScrollPage {
            id: page

            objectName: "rulePage"
            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.bottom: foot.top
            followed: form
            contentHeight: form.height
            clip: contentHeight > height

            Column {
                id: form

                readonly property real room: width - leftPadding - rightPadding

                width: page.width
                topPadding: Theme.space20
                leftPadding: Theme.space22
                rightPadding: Theme.space22
                bottomPadding: Theme.space16
                spacing: Theme.space14

                AnyScriptLabel {
                    objectName: "ruleEditorTitle"
                    width: form.room
                    textStyle: Label.Xl
                    elide: Text.ElideRight
                    text: dialog.editor.title
                    Accessible.role: Accessible.Heading
                }

                TextField {
                    id: nameField

                    objectName: "ruleName"
                    width: form.room
                    label: "Name"
                    placeholder: dialog.editor.sentence
                    input.onTextEdited: dialog.editor.writeName(text)
                }

                Column {
                    width: form.room
                    spacing: Theme.space8

                    Flow {
                        width: parent.width
                        spacing: Theme.space8

                        Heading {
                            height: Theme.control
                            verticalAlignment: Text.AlignVCenter
                            text: "When a message fits"
                        }

                        DropDown {
                            objectName: "ruleHowMany"
                            name: "When a message fits"
                            menuLeft: true
                            choices: ["all of these", "one of these"]
                            currentIndex: dialog.editor.oneIsEnough ? 1 : 0
                            onChosen: (index) => dialog.editor.chooseOneIsEnough(index === 1)
                        }
                    }

                    Label {
                        objectName: "ruleEveryMessage"
                        visible: text.length > 0
                        width: parent.width
                        textStyle: Label.Md
                        tone: Label.Muted
                        wrapMode: Text.Wrap
                        text: dialog.editor.everyMessage
                    }

                    RulesGroup {
                        id: tests

                        width: parent.width
                        editor: dialog.editor
                        group: "test"
                        lines: dialog.editor.tests
                        word: "Condition"
                        addText: "Add a condition"
                    }

                    Heading {
                        visible: dialog.editor.exceptions.length > 0
                        width: parent.width
                        topPadding: Theme.space6
                        text: "Except when"
                    }

                    RulesGroup {
                        id: exceptions

                        width: parent.width
                        editor: dialog.editor
                        group: "exception"
                        lines: dialog.editor.exceptions
                        word: "Exception"
                        addText: "Add an exception"
                    }
                }

                Column {
                    width: form.room
                    spacing: Theme.space8

                    Heading {
                        width: parent.width
                        text: "Do this"
                    }

                    RulesGroup {
                        id: actions

                        width: parent.width
                        editor: dialog.editor
                        group: "action"
                        lines: dialog.editor.actions
                        word: "Action"
                        addText: "Add an action"
                        onFolderRequested: (line, anchor, fromKeyboard) =>
                            dialog.folderRequested(line, anchor, fromKeyboard)
                    }

                    Label {
                        objectName: "ruleActionMistake"
                        visible: text.length > 0
                        width: parent.width
                        textStyle: Label.Sm
                        tone: Label.Negative
                        wrapMode: Text.Wrap
                        text: dialog.editor.actionMistake
                    }

                    CheckBox {
                        objectName: "ruleStops"
                        visible: dialog.editor.canStop
                        x: -Theme.space8
                        showText: true
                        text: "Then no other rule"
                        value: dialog.editor.stops ? CheckMark.On : CheckMark.Off
                        onToggleRequested: dialog.editor.chooseStops(!dialog.editor.stops)
                    }
                }

                NoticeBar {
                    objectName: "ruleNotice"
                    visible: dialog.editor.notice.length > 0
                    width: form.room
                    iconName: "info"
                    iconColor: Theme.muted
                    message: dialog.editor.notice
                    actionText: dialog.editor.noticeAction
                    onActed: dialog.editor.settle()
                }

                // The messages that are there already.
                Rectangle {
                    width: form.room
                    implicitHeight: already.height + 2 * Theme.space4
                    radius: Theme.radiusControl
                    color: Theme.none
                    border.width: Theme.borderWidth
                    border.color: Theme.border

                    Column {
                        id: already

                        x: Theme.space4
                        y: Theme.space4
                        width: parent.width - 2 * x

                        Item {
                            readonly property bool stacked: showThem.visible
                                && box.implicitWidth + showThem.implicitWidth > width

                            width: parent.width
                            implicitHeight: box.height + (stacked ? showThem.height : 0)

                            CheckBox {
                                id: box

                                objectName: "ruleAlso"
                                width: Math.min(implicitWidth, parent.width
                                                - (showThem.visible && !parent.stacked ? showThem.width : 0))
                                showText: true
                                text: dialog.editor.alsoText
                                value: dialog.editor.also ? CheckMark.On : CheckMark.Off
                                onToggleRequested: dialog.editor.chooseAlso(!dialog.editor.also)
                            }

                            TextButton {
                                id: showThem

                                objectName: "ruleShowThem"
                                visible: dialog.editor.canShowFound
                                x: parent.stacked ? 0 : parent.width - width
                                y: parent.stacked ? box.height : 0
                                text: "Show them"
                                Accessible.checkable: true
                                Accessible.checked: dialog.editor.foundShown
                                onClicked: dialog.editor.showFound(!dialog.editor.foundShown)
                            }
                        }

                        Column {
                            objectName: "ruleFound"
                            visible: dialog.editor.foundShown
                            width: parent.width
                            leftPadding: Theme.space8
                            rightPadding: Theme.space8
                            bottomPadding: Theme.space8
                            spacing: Theme.space4

                            readonly property real room: width - leftPadding - rightPadding

                            Label {
                                objectName: "ruleFoundTitle"
                                width: parent.room
                                textStyle: Label.Sm
                                weight: Theme.weightMedium
                                tone: Label.Muted
                                wrapMode: Text.Wrap
                                text: dialog.editor.foundTitle
                            }

                            Repeater {
                                model: dialog.editor.found

                                Item {
                                    id: message

                                    required property var modelData

                                    objectName: "ruleFoundMessage"
                                    width: already.width - 2 * Theme.space8
                                    implicitHeight: from.height
                                    Accessible.role: Accessible.StaticText
                                    Accessible.name: message.modelData.from + ", " + message.modelData.subject

                                    AnyScriptLabel {
                                        id: from

                                        width: Math.min(implicitWidth, Math.round(parent.width * 0.4))
                                        textStyle: Label.Md
                                        weight: Theme.weightMedium
                                        elide: Text.ElideRight
                                        text: message.modelData.from
                                        Accessible.ignored: true
                                    }

                                    AnyScriptLabel {
                                        x: from.width > 0 ? from.width + Theme.space8 : 0
                                        width: parent.width - x
                                        textStyle: Label.Md
                                        tone: Label.Soft
                                        elide: Text.ElideRight
                                        text: message.modelData.subject
                                        Accessible.ignored: true
                                    }
                                }
                            }

                            Label {
                                objectName: "ruleFoundMore"
                                visible: text.length > 0
                                width: parent.room
                                textStyle: Label.Sm
                                tone: Label.Muted
                                text: dialog.editor.foundMore
                            }
                        }
                    }
                }
            }
        }

        // Always in reach, however long the rule is.
        Item {
            id: foot

            readonly property bool stacked: buttons.width + Theme.space16 + runs.wanted > room
            readonly property real room: width - 2 * Theme.space22

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.bottom: parent.bottom
            implicitHeight: Theme.space12 + buttons.height + Theme.space20
                            + (stacked && runs.visible ? runs.height + Theme.space8 : 0)

            Rectangle {
                visible: page.contentHeight > page.height
                width: parent.width
                height: Theme.borderWidth
                color: Theme.border
            }

            Item {
                id: runs

                readonly property real wanted: Theme.icon + Theme.space6 + Math.ceil(measured.implicitWidth)

                objectName: "ruleRuns"
                visible: dialog.editor.runsText.length > 0
                x: foot.stacked ? Theme.space22 : foot.width - Theme.space22 - width
                y: Theme.space12 + (foot.stacked ? 0 : Math.round((buttons.height - height) / 2))
                width: Math.min(wanted, foot.room)
                implicitHeight: runsText.height

                Icon {
                    objectName: "ruleRunsIcon"
                    visible: dialog.editor.runsAtServer
                    y: Math.round((Theme.scaled(Theme.space16) - height) / 2)
                    glyph: "cloud"
                    color: Theme.muted
                }

                Label {
                    id: runsText

                    x: dialog.editor.runsAtServer ? Theme.icon + Theme.space6 : 0
                    width: parent.width - x
                    textStyle: Label.Sm
                    tone: Label.Muted
                    wrapMode: Text.Wrap
                    text: dialog.editor.runsText
                }

                Label {
                    id: measured

                    visible: false
                    textStyle: Label.Sm
                    text: dialog.editor.runsText
                }
            }

            Row {
                id: buttons

                x: Theme.space22
                y: Theme.space12 + (foot.stacked && runs.visible ? runs.height + Theme.space8 : 0)
                spacing: Theme.space8

                Button {
                    objectName: "ruleSave"
                    variant: Button.Primary
                    text: "Save"
                    enabled: dialog.editor.canSave
                    onClicked: dialog.editor.save()
                }

                Button {
                    objectName: "ruleCancel"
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
