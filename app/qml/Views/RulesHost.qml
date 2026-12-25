pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Everything the rules open over the window (DESIGN §3.42): the editor, its short form, the folders to choose from,
// and the question before the first change at Microsoft. The main window has one, over Settings too.
Item {
    id: host

    required property var rules
    required property var editor
    required property var folderPicker

    readonly property alias editorDialog: whole
    readonly property alias likeDialog: like
    readonly property alias warning: question
    readonly property alias folders: folderList
    // One of them has the keys.
    readonly property bool engaged: whole.engaged || like.engaged || question.engaged || folderList.engaged

    function chooseFolder(line: int, anchor: Item, fromKeyboard: bool) {
        editor.chooseFolder(line)
        folderList.show("choose", anchor, fromKeyboard)
    }

    Connections {
        target: host.editor

        function onOpened() {
            if (host.editor.page === "like") {
                like.openFromKeyboard()
                return
            }
            // From the short form: it goes first, and what had the keyboard before it gets it back in the end.
            const before = like.visible ? like.returnFocusTo : null
            like.close()
            whole.openFromKeyboard()
            if (before)
                whole.returnFocusTo = before
        }

        function onFinished() {
            folderList.close()
            whole.close()
            like.close()
        }
    }

    Connections {
        target: host.rules

        function onWarningAsked() {
            question.openFromKeyboard()
        }
    }

    RulesEditor {
        id: whole

        objectName: "ruleEditor"
        editor: host.editor
        onFolderRequested: (line, anchor, fromKeyboard) => host.chooseFolder(line, anchor, fromKeyboard)
    }

    RulesLike {
        id: like

        objectName: "ruleLike"
        editor: host.editor
        onFolderRequested: (line, anchor, fromKeyboard) => host.chooseFolder(line, anchor, fromKeyboard)
    }

    PickersFolder {
        id: folderList

        objectName: "ruleFolders"
        picker: host.folderPicker
    }

    RulesWarning {
        id: question

        objectName: "rulesWarning"
        onAnswered: (change) => host.rules.answer(change)
    }
}
