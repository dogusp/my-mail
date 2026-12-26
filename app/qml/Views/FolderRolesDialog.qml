pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import MyMail

// "Which folder is which?" (DESIGN §3.34): a drop-down for each role, when the server doesn't say. It is there as
// long as the core asks (`FolderRoles`); `Esc` says nothing about any folder.
Dialog {
    id: dialog

    required property var roles
    readonly property alias confirmButton: confirm

    title: "Which folder is which?"
    preferredWidth: Theme.signInCardWidth
    initialFocusItem: rows.count > 0 ? (rows.itemAt(0) as RoleRow)?.button ?? confirm : confirm

    onClosed: if (dialog.roles.shown) dialog.roles.close()

    function follow() {
        // One that comes while the last fades away opens it again.
        if (dialog.roles.shown && (!dialog.visible || dialog.keeper.leaving))
            dialog.openFromKeyboard()
        else if (!dialog.roles.shown && dialog.visible)
            dialog.close()
    }

    Component.onCompleted: follow()

    Connections {
        target: dialog.roles

        function onShownChanged() {
            dialog.follow()
        }
    }

    contentItem: ScrollPage {
        id: page

        implicitWidth: Theme.signInCardWidth
        implicitHeight: content.implicitHeight + 2 * Theme.space28
        followed: content
        barLasts: true
        contentHeight: Math.max(height, implicitHeight)

        ColumnLayout {
            id: content

            x: Theme.space36
            y: Theme.space28
            width: page.width - 2 * x
            spacing: Theme.space14

            Label {
                Layout.fillWidth: true
                textStyle: Label.Paragraph
                tone: Label.Soft
                wrapMode: Text.Wrap
                text: "The server doesn't say. These are my-mail's guesses; nothing is moved before you have looked."
            }

            Repeater {
                id: rows

                // The rows stay when a choice changes what they show, and the keyboard stays with them.
                model: dialog.roles.rows.length

                delegate: RoleRow {}
            }

            Label {
                id: rolesProblem

                objectName: "rolesProblem"
                Layout.fillWidth: true
                visible: text.length > 0
                textStyle: Label.Note
                tone: Label.Negative
                wrapMode: Text.Wrap
                text: dialog.roles.problem
                onTextChanged: if (rolesProblem.text.length > 0 && dialog.visible) rolesProblem.Accessible.announce(rolesProblem.text)
            }

            RowLayout {
                spacing: Theme.space10

                Button {
                    id: confirm

                    objectName: "looksRight"
                    variant: Button.Primary
                    enabled: dialog.roles.canConfirm && !dialog.roles.busy
                    text: "Looks right"
                    onClicked: dialog.roles.confirm()
                }
                WaitingLine {
                    objectName: "rolesSaving"
                    waiting: dialog.roles.busy
                    words: "Saving your choice…"
                }
            }
        }
    }

    component RoleRow: ColumnLayout {
        id: row

        required property int index
        readonly property var modelData: dialog.roles.rows[index] ?? ({ label: "", choices: [], choice: -1, problem: "" })
        readonly property alias button: choice

        Layout.fillWidth: true
        spacing: Theme.space4

        RowLayout {
            Layout.fillWidth: true
            spacing: Theme.space12

            Label {
                Layout.preferredWidth: Theme.scaled(Theme.settingWordsLeast / 2)
                textStyle: Label.Base
                text: row.modelData.label
                Accessible.ignored: true
            }

            DropDown {
                id: choice

                objectName: "roleFolder" + row.index
                Layout.fillWidth: true
                menuLeft: true
                menuWidth: Math.max(Theme.menuWidth, width)
                enabled: !dialog.roles.busy
                name: row.modelData.label
                choices: row.modelData.choices
                currentIndex: row.modelData.choice
                onChosen: (index) => dialog.roles.choose(row.index, index)
                invalid: problem.length > 0
                problem: row.modelData.problem
            }
        }

        Label {
            objectName: "roleProblem" + row.index
            Layout.fillWidth: true
            Layout.leftMargin: Theme.scaled(Theme.settingWordsLeast / 2) + Theme.space12
            visible: text.length > 0
            textStyle: Label.Sm
            tone: Label.Negative
            wrapMode: Text.Wrap
            text: row.modelData.problem
        }
    }
}
