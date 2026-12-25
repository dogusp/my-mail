pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A line of the rule editor (DESIGN §3.42): what is looked at or done, how, and with what, and × to take it away.
// `line` is what the core shows of it (`RuleEditor.tests[n]`). The field goes under the rest where there is too
// little room, and what is wrong stands under the line.
FocusScope {
    id: entry

    required property var line
    // "condition 2", for screen readers.
    required property string place

    signal whatChosen(int what)
    signal howChosen(int how)
    signal written(string text)
    signal chosen(int choice)
    signal folderRequested(Item anchor, bool fromKeyboard)
    signal removeRequested(bool fromKeyboard)

    readonly property bool wrong: line.wrong ?? false
    readonly property string mistake: line.mistake ?? ""
    readonly property string field: line.field ?? "none"
    readonly property var hows: line.hows ?? []
    readonly property real beside: what.width + Theme.space6 + (how.visible ? how.width + Theme.space6 : 0)
    readonly property bool stacked: field !== "none"
        && width - beside - Theme.space6 - remove.width < Theme.ruleFieldLeast
    readonly property real fieldX: stacked ? 0 : beside
    readonly property real fieldY: stacked ? Theme.controlLg + Theme.space6 : 0
    readonly property real fieldWidth: (stacked ? width : width - beside) - remove.width - Theme.space6

    // The keyboard goes to where something is to be put right, or to its beginning.
    function takeFocus(reason: int) {
        if (wrong && field === "text")
            words.input.forceActiveFocus(reason)
        else if (wrong && field === "choice")
            choice.forceActiveFocus(reason)
        else if (wrong && field === "folder")
            folder.forceActiveFocus(reason)
        else
            what.forceActiveFocus(reason)
    }

    // Written elsewhere (Undo, another thing to look at): what is typed here is the same already.
    onLineChanged: {
        const text = line.text ?? ""
        if (field === "text" && words.text !== text)
            words.text = text
    }

    implicitHeight: fieldY + Theme.controlLg + (problem.visible ? problem.height + Theme.space4 : 0)

    DropDown {
        id: what

        objectName: "lineWhat"
        width: Math.min(Theme.ruleWhatWidth, entry.width - remove.width - Theme.space6)
        height: Theme.controlLg
        name: entry.place
        menuLeft: true
        choices: entry.line.whats ?? []
        currentIndex: entry.line.what ?? -1
        onChosen: (index) => entry.whatChosen(index)
    }

    DropDown {
        id: how

        objectName: "lineHow"
        visible: entry.hows.length > 0
        x: what.width + Theme.space6
        width: Theme.ruleHowWidth
        height: Theme.controlLg
        name: entry.place
        menuLeft: true
        choices: entry.hows
        currentIndex: entry.line.how ?? -1
        onChosen: (index) => entry.howChosen(index)
    }

    TextField {
        id: words

        objectName: "lineText"
        visible: entry.field === "text"
        x: entry.fieldX
        y: entry.fieldY
        width: entry.fieldWidth
        placeholder: entry.line.placeholder ?? ""
        name: [what.text, how.visible ? how.text : ""].join(" ").trim()
        wrong: entry.wrong
        spokenProblem: entry.mistake
        input.onTextEdited: entry.written(text)
        // Its start is shown until somebody writes in it: the name stands there.
        Component.onCompleted: {
            text = entry.line.text ?? ""
            words.input.cursorPosition = 0
        }
    }

    DropDown {
        id: choice

        objectName: "lineChoice"
        visible: entry.field === "choice"
        x: entry.fieldX
        y: entry.fieldY
        width: entry.fieldWidth
        height: Theme.controlLg
        name: what.text
        menuLeft: true
        choices: entry.line.choices ?? []
        currentIndex: entry.line.choice ?? -1
        // Several categories of a rule made elsewhere are named here, and none is the chosen one.
        text: choices[currentIndex] ?? (entry.line.text || entry.line.placeholder || "")
        invalid: entry.wrong
        problem: entry.mistake
        onChosen: (index) => entry.chosen(index)
    }

    SelectButton {
        id: folder

        objectName: "lineFolder"
        visible: entry.field === "folder"
        x: entry.fieldX
        y: entry.fieldY
        width: entry.fieldWidth
        height: Theme.controlLg
        text: entry.line.text || entry.line.placeholder || ""
        spokenName: what.text + ": " + text
        invalid: entry.wrong
        problem: entry.mistake
        onClicked: entry.folderRequested(folder, visualFocus)
    }

    IconButton {
        id: remove

        objectName: "lineRemove"
        x: entry.width - width
        y: Math.round((Theme.controlLg - height) / 2)
        iconName: "window-close"
        iconSize: Theme.iconSm
        text: "Remove this line"
        Accessible.description: entry.place
        onClicked: entry.removeRequested(visualFocus)
    }

    Label {
        id: problem

        objectName: "lineMistake"
        visible: entry.mistake.length > 0
        y: entry.fieldY + Theme.controlLg + Theme.space4
        width: parent.width
        textStyle: Label.Sm
        tone: Label.Negative
        wrapMode: Text.Wrap
        text: entry.mistake
        Accessible.ignored: true
    }
}
