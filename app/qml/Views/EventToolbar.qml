pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// What can be done with an event, in one line (DESIGN §3.28): the quick look's foot, and the bar over the event in its own window and
// beside the agenda. The core says what is offered: `kind` is `words` at the left or `icon` at the far edge. One Tab stop, as every
// toolbar: Left and Right go through it, Home and End to its ends.
FocusScope {
    id: bar

    required property string name
    // `[{ id, text, icon, kind, keys, note }]`; `note`, of one with words, is what it leads to
    required property var entries
    property real inset: Theme.space12

    signal chosen(string id, Item button, bool byKeyboard)

    // What stands there. All buttons are made anew when the core tells more: the one with the keyboard keeps it, by its name. Where it is gone
    // the one Tab goes to has it, and answers no press that was meant for it.
    property var standing: []
    readonly property var words: standing.filter(one => one.kind !== "icon")
    readonly property var signs: standing.filter(one => one.kind === "icon")

    onEntriesChanged: renew()
    Component.onCompleted: if (standing !== entries) renew()

    function renew() {
        const had = [...leading.children, ...trailing.children].find(one => one.activeFocus && one.actionId) ?? null
        const id = had?.actionId ?? ""
        const reason = had?.focusReason ?? Qt.OtherFocusReason
        const pressed = holdOf(had)?.last ?? 0
        standing = entries
        if (id.length === 0)
            return
        const same = buttonOf(id, 0)
        const next = same ?? buttonOf(stopId, 0)
        if (!next)
            return
        if (same)
            holdOf(same).last = pressed
        else
            holdOf(next).rest()
        next.forceActiveFocus(reason)
    }

    // The one Tab goes to: the one used last, or the first.
    property string last
    readonly property string stopId: standing.some(one => one.id === last) ? last : words[0]?.id ?? signs[0]?.id ?? ""
    readonly property Item stop: buttonOf(stopId, leading.children.length + trailing.children.length)

    // The hold of that one. It may be Delete, of another event than the one it was used for.
    readonly property KeyHold stopHold: holdOf(stop)

    function holdOf(button: Item): KeyHold {
        return (button as ToolbarButton)?.hold ?? (button as IconButton)?.hold ?? null
    }

    function buttonOf(id: string, count: int): Item {
        for (const one of [...leading.children, ...trailing.children]) {
            if (one.objectName === "tool-" + id)
                return one
        }
        return null
    }
    function go(index: int) {
        const all = [...words, ...signs]
        if (index >= 0 && index < all.length)
            buttonOf(all[index].id, 0)?.forceActiveFocus(Qt.TabFocusReason)
    }

    implicitHeight: Math.max(Theme.toolbarHeight, leading.implicitHeight + Theme.toolbarHeight - Theme.control)

    Flow {
        id: leading

        // Its first icon stands where the words above begin.
        x: bar.inset > 0 ? bar.inset : -Theme.space4
        width: Math.max(0, trailing.x - x)
        anchors.verticalCenter: parent.verticalCenter
        spacing: Theme.space2

        Repeater {
            model: bar.words

            ToolbarButton {
                id: tool

                required property var modelData
                readonly property string note: modelData.note ?? ""
                readonly property string actionId: modelData.id

                objectName: "tool-" + modelData.id
                iconName: modelData.icon
                text: modelData.text
                shortcut: modelData.keys ?? ""
                focusPolicy: modelData.id === bar.stopId ? Qt.TabFocus : Qt.NoFocus
                onActiveFocusChanged: if (activeFocus) bar.last = modelData.id
                onClicked: bar.chosen(modelData.id, this, visualFocus)
                Accessible.description: note.length > 0 ? note : shortcut.length > 0 ? "Shortcut: " + Session.shownKeys(shortcut) : ""

                ToolTip {
                    objectName: "tip-" + tool.modelData.id
                    visible: text.length > 0 && (tool.hovered || tool.visualFocus)
                    text: tool.note
                }
            }
        }
    }
    Row {
        id: trailing

        anchors.right: parent.right
        anchors.rightMargin: bar.inset
        anchors.top: leading.top
        spacing: Theme.space2

        Repeater {
            model: bar.signs

            IconButton {
                required property var modelData
                readonly property string actionId: modelData.id

                objectName: "tool-" + modelData.id
                iconName: modelData.icon
                text: modelData.text
                shortcut: modelData.keys ?? ""
                focusPolicy: modelData.id === bar.stopId ? Qt.TabFocus : Qt.NoFocus
                onActiveFocusChanged: if (activeFocus) bar.last = modelData.id
                onClicked: bar.chosen(modelData.id, this, visualFocus)
            }
        }
    }

    Keys.onPressed: (event) => {
        if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
            return
        const all = [...words, ...signs]
        const at = all.findIndex(one => one.id === last)
        if (event.key === Qt.Key_Left)
            go(at - 1)
        else if (event.key === Qt.Key_Right)
            go(at + 1)
        else if (event.key === Qt.Key_Home)
            go(0)
        else if (event.key === Qt.Key_End)
            go(all.length - 1)
        else
            return
        event.accepted = true
    }

    Accessible.role: Accessible.ToolBar
    Accessible.name: name
}
