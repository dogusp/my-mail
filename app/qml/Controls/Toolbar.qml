pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// A row of buttons that is one Tab stop (DESIGN §4.3): Tab reaches the button used last, or the
// first that works; Left and Right go to the one before and after, Home and End to the ends.
// Disabled and hidden buttons are passed over. What is in `trailing` sits at the far edge. When the
// buttons do not fit beside each other (a narrow pane with large text), they wrap to another line.
FocusScope {
    id: bar

    required property string name
    default property alias leading: leadingRow.data
    property alias trailing: trailingRow.data
    // How many lines the leading buttons take. The Flow only knows once it has laid them out, which is too
    // late for a height that others are placed by.
    readonly property int lines: {
        const room = leadingRow.width
        let count = 1
        let used = 0
        for (const item of leadingRow.children) {
            if (!item.visible || item.implicitWidth <= 0 || room <= 0)
                continue
            const wanted = used > 0 ? used + leadingRow.spacing + item.implicitWidth : item.implicitWidth
            if (wanted > room && used > 0) {
                count += 1
                used = item.implicitWidth
            } else {
                used = wanted
            }
        }
        return count
    }

    readonly property list<T.AbstractButton> buttons: {
        const found = []
        for (const item of [...leadingRow.children, ...trailingRow.children]) {
            if (item instanceof T.AbstractButton)
                found.push(item)
        }
        return found
    }
    readonly property list<T.AbstractButton> usable: buttons.filter(button => button.enabled && button.visible)
    // The button used last, and the one Tab goes to.
    property T.AbstractButton last: null
    readonly property T.AbstractButton stop: usable.includes(last) ? last : usable.length > 0 ? usable[0] : null

    function go(index: int) {
        if (index >= 0 && index < usable.length)
            usable[index].forceActiveFocus(Qt.TabFocusReason)
    }

    implicitHeight: Math.max(Theme.toolbarHeight,
                             leadingRow.implicitHeight + Theme.toolbarHeight - Theme.control)

    Instantiator {
        model: bar.buttons
        delegate: QtObject {
            id: part

            required property T.AbstractButton modelData
            readonly property Binding policy: Binding {
                target: part.modelData
                property: "focusPolicy"
                // One that is hidden with the keyboard on it keeps it until that has gone on.
                value: part.modelData === bar.stop || part.modelData.activeFocus ? Qt.TabFocus : Qt.NoFocus
            }
            readonly property Connections watch: Connections {
                target: part.modelData

                function onActiveFocusChanged() {
                    if (part.modelData.activeFocus)
                        bar.last = part.modelData
                }
            }
        }
    }

    Flow {
        id: leadingRow

        anchors.left: parent.left
        anchors.leftMargin: Theme.space12
        anchors.right: trailingRow.left
        anchors.rightMargin: Theme.space2
        anchors.verticalCenter: parent.verticalCenter
        spacing: Theme.space2
    }

    Row {
        id: trailingRow

        anchors.right: parent.right
        anchors.rightMargin: Theme.space12
        // On the first line of the leading buttons, or where that would be when there are none.
        y: Math.round((Theme.toolbarHeight - Theme.control) / 2)
        spacing: Theme.space2
    }

    Keys.onPressed: (event) => {
        if (event.modifiers !== Qt.NoModifier && event.modifiers !== Qt.KeypadModifier)
            return
        const at = usable.findIndex(button => button.activeFocus)
        if (at < 0)
            return
        if (event.key === Qt.Key_Left)
            go(at - 1)
        else if (event.key === Qt.Key_Right)
            go(at + 1)
        else if (event.key === Qt.Key_Home)
            go(0)
        else if (event.key === Qt.Key_End)
            go(usable.length - 1)
        else
            return
        event.accepted = true
    }

    Accessible.role: Accessible.ToolBar
    Accessible.name: name
}
