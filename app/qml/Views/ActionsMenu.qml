pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// A menu of the core's commands (DESIGN §3.12): the message menu, a folder's menu, More. The core
// gives its lines (`command`, `text`, `keys`, `destructive`, `group`, and `available` when it can rest), already without what does
// not apply here; a line is drawn between groups. What is chosen is reported with `chosen` once the
// focus is back where it was, so a panel the command opens returns it there too.
Menu {
    id: actionsMenu

    signal chosen(string command)

    // Shows `entries` at `at` in `item`; without a point, under the item (a button's menu),
    // `alignRight` with its far edge. Nothing opens without entries.
    function show(entries: var, item: Item, at: var, fromKeyboard: bool, alignRight: bool) {
        while (count > 0) {
            const old = takeItem(0)
            if (old)
                old.destroy()
        }
        if (entries.length === 0)
            return
        let group = entries[0].group
        for (const entry of entries) {
            if (entry.group !== group)
                addItem(line.createObject(actionsMenu.contentItem) as Item)
            group = entry.group
            addItem(row.createObject(actionsMenu.contentItem, { entry: entry }) as Item)
        }
        parent = item
        x = at ? at.x : alignRight ? item.width - width : 0
        y = at ? at.y : item.height + Theme.space6
        if (fromKeyboard)
            openFromKeyboard()
        else
            open()
    }

    // The focus goes back now rather than when the menu has faded.
    function giveBackFocus() {
        const target = returnFocusTo
        if (!target)
            return
        returnFocusTo = null
        const reason = openedFromKeyboard ? Qt.TabFocusReason : Qt.PopupFocusReason
        target.forceActiveFocus(reason)
        const focused = target as T.Control
        if (focused)
            focused.focusReason = reason
    }

    // As drawn: a menu of one kind is as wide as the board has it, whatever its longest line.
    property int leastWidth: Theme.menuWidth

    width: Math.max(leastWidth, Math.ceil(implicitWidth))
    margins: Theme.space6

    Component {
        id: row

        MenuItem {
            required property var entry

            objectName: "menu-" + entry.command
            text: entry.text
            shortcut: entry.keys
            destructive: entry.destructive
            // Shown, but nothing to do now: the first one cannot move up.
            enabled: entry.available ?? true
            onTriggered: {
                const command = entry.command
                actionsMenu.giveBackFocus()
                actionsMenu.chosen(command)
            }
        }
    }

    Component {
        id: line

        MenuSeparator {}
    }
}
