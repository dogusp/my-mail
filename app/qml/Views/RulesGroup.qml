pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The conditions, the exceptions or the actions of a rule in its editor (DESIGN §3.42), under one another, and the
// button that adds one.
Column {
    id: list

    required property var editor
    // "test", "exception" or "action", as `RuleEditor` calls them.
    required property string group
    required property var lines
    // What one of them is called, for screen readers.
    required property string word
    required property string addText

    signal folderRequested(int line, Item anchor, bool fromKeyboard)

    readonly property alias addButton: add

    function lineAt(index: int): RulesLine {
        return rows.itemAt(index) as RulesLine
    }

    // The keyboard goes to the first line that has to be put right; whether there is one.
    function focusWrong(): bool {
        const at = lines.findIndex(line => line.wrong)
        if (at < 0)
            return false
        lineAt(at).takeFocus(Qt.TabFocusReason)
        return true
    }

    spacing: Theme.space8

    Repeater {
        id: rows

        // By their number: the lines stay, and the keyboard in them, while what they say changes.
        model: list.lines.length

        RulesLine {
            id: entry

            required property int index

            objectName: list.group + "-" + index
            width: list.width
            line: list.lines[index] ?? ({})
            place: list.word + " " + (index + 1)
            onWhatChosen: (what) => list.editor.chooseWhat(list.group, index, what)
            onHowChosen: (how) => list.editor.chooseHow(list.group, index, how)
            onWritten: (text) => list.editor.writeText(list.group, index, text)
            onChosen: (choice) => list.editor.choose(list.group, index, choice)
            onFolderRequested: (anchor, fromKeyboard) => list.folderRequested(index, anchor, fromKeyboard)
            onRemoveRequested: (fromKeyboard) => {
                const at = index
                const had = entry.activeFocus
                const reason = fromKeyboard ? Qt.TabFocusReason : Qt.OtherFocusReason
                // The line may be gone after this: `list` stays.
                const all = list
                all.editor.removeLine(all.group, at)
                if (!had)
                    return
                const next = all.lineAt(Math.min(at, all.lines.length - 1))
                if (next)
                    next.takeFocus(reason)
                else
                    all.addButton.forceActiveFocus(reason)
            }
        }
    }

    TextButton {
        id: add

        objectName: "add-" + list.group
        x: -leftPadding
        iconName: "plus"
        text: list.addText
        onClicked: {
            const reason = visualFocus ? Qt.TabFocusReason : Qt.OtherFocusReason
            list.editor.addLine(list.group)
            list.lineAt(list.lines.length - 1)?.takeFocus(reason)
        }
    }
}
