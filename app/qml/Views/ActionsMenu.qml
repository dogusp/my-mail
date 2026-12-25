pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// A menu of the core's commands (DESIGN §3.12): the message menu, a folder's menu, More. The core
// gives its lines (`command`, `text`, `keys`, `destructive`, `group`, and `available` when it can rest), already without what does
// not apply here; a line is drawn between groups. What is chosen is reported with `chosen` once the
// focus is back where it was, so a panel the command opens returns it there too.
Menu {
    id: actionsMenu

    signal chosen(string command)

    // Each line has its icon.
    property bool pictures: false

    // Words over the lines; none for most menus.
    property string heading

    // Draws a line that is no command (`special`: the colours of a calendar).
    property Component special: null

    // Shows `entries` at `at` in `item`; without a point, under the item (a button's menu),
    // `alignRight` with its far edge there. Nothing opens without entries.
    function show(entries: var, item: Item, at: var, fromKeyboard: bool, alignRight: bool) {
        while (count > 0) {
            const old = takeItem(0)
            if (old)
                old.destroy()
        }
        if (entries.length === 0)
            return
        if (heading.length > 0)
            addItem(words.createObject(actionsMenu.contentItem) as Item)
        let group = entries[0].group
        for (const entry of entries) {
            if (entry.group !== group)
                addItem(line.createObject(actionsMenu.contentItem) as Item)
            group = entry.group
            const kind = entry.special && special ? special : row
            addItem(kind.createObject(actionsMenu.contentItem, kind === row ? { entry: entry } : {}) as Item)
        }
        parent = item
        // It grows to its longest line after this.
        if (alignRight) {
            const edge = at ? at.x : item.width
            x = Qt.binding(() => edge - actionsMenu.width)
        } else {
            x = at ? at.x : 0
        }
        y = at ? at.y : item.height + Theme.space6
        if (fromKeyboard)
            openFromKeyboard()
        else
            open()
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
            iconName: actionsMenu.pictures ? entry.icon : ""
            destructive: entry.destructive
            // Shown, but nothing to do now: the first one cannot move up.
            enabled: entry.available ?? true
            // Why not, for a line that is off but can be reached.
            reason: entry.reason ?? ""
            below: entry.below ?? ""
            note: entry.note ?? ""
            markable: entry.marked !== undefined
            marked: entry.marked ?? false
            onTriggered: {
                const command = entry.command
                actionsMenu.keeper.giveBack()
                actionsMenu.chosen(command)
            }
        }
    }

    Component {
        id: words

        MenuLabel {
            objectName: "menuHeading"
            text: actionsMenu.heading
        }
    }

    Component {
        id: line

        MenuSeparator {}
    }
}
