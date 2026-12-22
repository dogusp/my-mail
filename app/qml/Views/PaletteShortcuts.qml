pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The keyboard shortcuts (DESIGN §3.14; `?`, `F1`): one page of three columns, from the core's own
// command list, so it never shows a key that does something else. Typing finds a shortcut by its
// name, its other words or its keys. In a window too small for the page it becomes narrower, with
// fewer columns, and scrolls.
Dialog {
    id: sheet

    // The core's object: `groups` (`title`, `column`, `rows` of `name` and `keys`), `emptyText`,
    // `search(text)`.
    required property var shortcuts

    title: "Keyboard shortcuts"
    preferredWidth: Theme.shortcutsWidth
    preferredHeight: Theme.shortcutsHeight
    initialFocusItem: find

    function show(fromKeyboard: bool) {
        shortcuts.search("")
        find.clear()
        page.contentY = 0
        if (fromKeyboard)
            openFromKeyboard()
        else
            openFromPointer()
    }

    // As many columns as there is room for: three as drawn, two, or one.
    readonly property int columns: {
        const room = width - Theme.settingsContentPaddingLeft - Theme.settingsContentPaddingRight
        const least = Theme.scaled(Theme.shortcutsFieldWidth)
        return Math.max(1, Math.min(3, Math.floor((room + Theme.shortcutsColumnGap)
                                                  / (least + Theme.shortcutsColumnGap))))
    }

    PickerField {
        id: find

        objectName: "shortcutField"
        parent: sheet.header
        anchors.right: parent.right
        anchors.rightMargin: Theme.dialogHeaderPaddingRight + Theme.control + Theme.space12
        anchors.verticalCenter: parent.verticalCenter
        width: Math.min(Theme.scaled(Theme.shortcutsFieldWidth), sheet.width / 3)
        small: true
        placeholderText: "Find a shortcut"
        KeyNavigation.tab: sheet.closeButton
        onTextEdited: {
            sheet.shortcuts.search(text)
            page.contentY = 0
        }

        // The page scrolls with the keys while the field keeps the focus.
        Keys.onPressed: (event) => {
            const step = event.key === Qt.Key_Down ? Theme.shortcutRowHeight
                       : event.key === Qt.Key_Up ? -Theme.shortcutRowHeight
                       : event.key === Qt.Key_PageDown ? page.height - Theme.shortcutRowHeight
                       : event.key === Qt.Key_PageUp ? Theme.shortcutRowHeight - page.height : 0
            if (step === 0)
                return
            page.contentY = Math.max(0, Math.min(page.contentHeight - page.height, page.contentY + step))
            event.accepted = true
        }
    }

    contentItem: Flickable {
        id: page

        objectName: "shortcutPage"
        contentWidth: width
        contentHeight: Math.max(height, grid.implicitHeight + Theme.settingsContentPaddingTop
                                        + Theme.settingsContentPaddingBottom)
        interactive: contentHeight > height
        boundsBehavior: Flickable.StopAtBounds
        clip: true

        T.ScrollBar.vertical: ScrollBar {}

        Row {
            id: grid

            x: Theme.settingsContentPaddingLeft
            y: Theme.settingsContentPaddingTop
            width: page.width - Theme.settingsContentPaddingLeft - Theme.settingsContentPaddingRight
            spacing: Theme.shortcutsColumnGap

            Repeater {
                model: sheet.columns

                Column {
                    id: column

                    required property int index
                    readonly property var groups: sheet.shortcuts.groups.filter(
                        group => Math.min(group.column, sheet.columns - 1) === index)

                    width: (grid.width - (sheet.columns - 1) * grid.spacing) / sheet.columns

                    Repeater {
                        model: column.groups

                        Column {
                            id: group

                            required property int index
                            required property var modelData

                            width: column.width

                            Label {
                                width: parent.width
                                topPadding: group.index > 0 ? Theme.space16 : 0
                                bottomPadding: Theme.space6
                                textStyle: Label.Sm
                                weight: Theme.weightMedium
                                tone: Label.Muted
                                text: group.modelData.title
                                Accessible.role: Accessible.Heading
                            }

                            Repeater {
                                model: group.modelData.rows

                                Item {
                                    id: line

                                    required property var modelData

                                    objectName: "shortcutRow"
                                    width: group.width
                                    height: Theme.shortcutRowHeight

                                    Label {
                                        anchors.left: parent.left
                                        anchors.right: keys.left
                                        anchors.rightMargin: Theme.space8
                                        anchors.verticalCenter: parent.verticalCenter
                                        text: line.modelData.name
                                        elide: Text.ElideRight
                                        Accessible.ignored: true
                                    }

                                    Kbd {
                                        id: keys

                                        anchors.right: parent.right
                                        anchors.verticalCenter: parent.verticalCenter
                                        keys: line.modelData.keys
                                    }

                                    Accessible.role: Accessible.ListItem
                                    Accessible.name: line.modelData.name + ", " + line.modelData.keys
                                }
                            }
                        }
                    }
                }
            }
        }

        Label {
            objectName: "shortcutNone"
            visible: text.length > 0
            x: Theme.settingsContentPaddingLeft
            y: Theme.settingsContentPaddingTop
            width: grid.width
            textStyle: Label.Base
            tone: Label.Muted
            text: sheet.shortcuts.emptyText
            wrapMode: Text.Wrap
        }
    }

    footer: Item {
        implicitHeight: note.implicitHeight + Theme.space12 + Theme.space16

        Rectangle {
            x: Theme.settingsContentPaddingLeft
            width: parent.width - Theme.settingsContentPaddingLeft - Theme.settingsContentPaddingRight
            height: Theme.borderWidth
            color: Theme.border
        }

        Flow {
            id: note

            x: Theme.settingsContentPaddingLeft
            y: Theme.space12
            width: parent.width - Theme.settingsContentPaddingLeft - Theme.settingsContentPaddingRight
            spacing: Theme.space4

            Label {
                tone: Label.Muted
                text: "Everything else is in the command palette: press"
            }
            Kbd {
                keys: sheet.shortcuts.paletteKeys
            }
            Label {
                tone: Label.Muted
                text: "and type what you want to do."
            }
        }
    }
}
