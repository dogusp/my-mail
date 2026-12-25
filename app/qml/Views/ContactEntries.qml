pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The addresses, numbers or websites of a contact being written (DESIGN §3.37): a line each with its kind and a × to take it away, and
// the way to one more, or why there is none.
Column {
    id: list

    required property string title
    // What one line is called by a screen reader.
    required property string entryName
    property string placeholder
    // `[{ id, value, kinds: [{ id, text, chosen }], problem, locked }]`
    required property var entries
    property string addText
    property string note

    signal typed(string id, string text)
    signal kindChosen(string id, string kind)
    signal removed(string id)
    signal added()
    // The line with the keyboard was the last one, and nothing here can take it now.
    signal emptied(int reason)

    // Puts the keyboard on the line of an entry, or on the last one.
    function focusEntry(id: string) {
        const at = entries.findIndex(one => one.id === id)
        lineOf(at < 0 ? entries.length - 1 : at)?.value.input.forceActiveFocus(Qt.OtherFocusReason)
    }
    function lineOf(index: int): Line {
        return lines.itemAt(index) as Line
    }
    // The last line, or the way to a first one; false when neither can be written in.
    function focusLast(reason: int): bool {
        const target = lineOf(lines.count - 1)?.value.input ?? (more.visible ? more : null)
        if (!target || !visible)
            return false
        target.forceActiveFocus(reason)
        return true
    }
    // Which line has the keyboard, or -1.
    function heldLine(): int {
        for (let at = Window.activeFocusItem; at && at !== list; at = at.parent) {
            const line = at as Line
            if (line)
                return line.index
        }
        return -1
    }
    // The items stay and what they show moves up, so the keyboard goes along with what it was on; from a line that is gone it goes to
    // the next one.
    function takeAway(at: int, id: string, byKeyboard: bool) {
        const held = heldLine()
        removed(id)
        if (held >= 0)
            Qt.callLater(list.keepKeys, held > at ? held - 1 : held, byKeyboard ? Qt.TabFocusReason : Qt.OtherFocusReason)
    }
    function keepKeys(row: int, reason: int) {
        const line = lineOf(Math.min(row, lines.count - 1))
        if (line)
            line.value.input.forceActiveFocus(reason)
        else if (!focusLast(reason))
            emptied(reason)
    }

    spacing: Theme.space8

    component Line: Item {
        id: line

        required property int index
        readonly property var entry: list.entries[index] ?? ({ id: "", value: "", kinds: [], problem: "", locked: false })
        readonly property alias value: valueField
        readonly property bool hasKinds: entry.kinds.length > 0

        implicitHeight: valueField.implicitHeight

        TextField {
            id: valueField

            objectName: "entryValue"
            width: (line.hasKinds ? kind.x : remove.x) - Theme.space8
            name: list.entryName
            placeholder: list.placeholder
            text: line.entry.value
            problem: line.entry.problem
            input.readOnly: line.entry.locked

            Connections {
                target: valueField.input

                function onTextEdited() {
                    list.typed(line.entry.id, valueField.text)
                }
            }
        }
        EventChoice {
            id: kind

            objectName: "entryKind"
            visible: line.hasKinds
            enabled: !line.entry.locked
            x: remove.x - Theme.space8 - width
            width: Theme.scaled(Theme.contactKindWidth)
            height: Theme.controlLg
            name: "Kind"
            text: line.entry.kinds.find(one => one.chosen)?.text ?? ""
            choices: line.entry.kinds
            menuWidth: Theme.scaled(Theme.contactKindWidth)
            onPicked: (index) => list.kindChosen(line.entry.id, line.entry.kinds[index].id)
        }
        IconButton {
            id: remove

            objectName: "entryRemove"
            enabled: !line.entry.locked
            x: parent.width - width
            y: Math.round((Theme.controlLg - height) / 2)
            iconName: "window-close"
            iconSize: Theme.iconSm
            text: "Remove"
            Accessible.name: line.entry.value.length > 0 ? "Remove " + line.entry.value : "Remove"
            onClicked: list.takeAway(line.index, line.entry.id, visualFocus)
        }
    }

    Label {
        width: parent.width
        textStyle: Label.Md
        weight: Theme.weightSemiBold
        text: list.title
        Accessible.role: Accessible.Heading
    }
    Repeater {
        id: lines

        // Their number: a line that is typed in stays the same item and keeps the keyboard.
        model: list.entries.length

        Line {
            objectName: "entry" + index
            width: list.width
        }
    }
    TextButton {
        id: more

        objectName: "entryAdd"
        visible: text.length > 0
        leftPadding: 0
        small: true
        iconName: "plus"
        text: list.addText
        onClicked: {
            list.added()
            Qt.callLater(() => list.focusEntry(""))
        }
    }
    Label {
        objectName: "entriesNote"
        visible: text.length > 0
        width: parent.width
        textStyle: Label.Sm
        tone: Label.Muted
        text: list.note
        wrapMode: Text.Wrap
    }
}
