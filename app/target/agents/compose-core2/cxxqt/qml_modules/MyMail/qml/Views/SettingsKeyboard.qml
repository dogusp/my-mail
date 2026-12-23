pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Settings → Keyboard (DESIGN §3.20): every key my-mail has, from the core's own command list (`shortcuts`,
// ARCHITECTURE §9.13), in two columns. Typing finds one by its name, its other words or its keys, in one
// list. Keys can be read here, not changed.
SettingsPage {
    id: page

    required property var shortcuts
    readonly property bool searching: shortcuts.countText.length > 0
    readonly property bool nothing: shortcuts.emptyText.length > 0
    // Two columns while both have room for a name and its keys.
    readonly property int columns: !searching && column.width >= 2 * Theme.scaled(Theme.shortcutsFieldWidth) ? 2 : 1

    signal paletteRequested()

    title: "Keyboard"

    Component.onCompleted: shortcuts.search("")

    titleSide: PickerField {
        id: find

        objectName: "keyField"
        width: Math.min(Theme.scaled(Theme.shortcutsFieldWidth), page.column.width)
        small: true
        clearable: true
        placeholderText: "Find a shortcut"
        onTextEdited: {
            page.shortcuts.search(text)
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

    Label {
        objectName: "keyNote"
        visible: !page.nothing
        width: parent.width
        textStyle: Label.Note
        tone: Label.Muted
        wrapMode: Text.Wrap
        text: page.searching ? page.shortcuts.countText
                             : "The keys Outlook uses, wherever Linux doesn't need them for something else."
        onTextChanged: () => { if (find.activeFocus && page.searching) Accessible.announce(page.shortcuts.countText) }
    }

    EmptyPicture {
        objectName: "keyNone"
        visible: page.nothing
        width: parent.width
        height: visible ? Math.max(Theme.scaled(Theme.settingWordsLeast), page.room - y) : 0
        glyph: "empty-search"
        title: page.shortcuts.emptyText
        note: "Every command is in the command palette, with or without a key."
        action: "Open the command palette"
        actionSize: Button.Small
        onActed: page.paletteRequested()
        onVisibleChanged: if (visible) Accessible.announce(title)
    }

    Row {
        id: grid

        width: parent.width
        spacing: Theme.shortcutsColumnGap

        Repeater {
            model: page.nothing ? 0 : page.columns

            Column {
                id: side

                required property int index
                readonly property var groups: page.shortcuts.groups.filter(
                    group => Math.min(group.column, page.columns - 1) === index)

                width: (grid.width - (page.columns - 1) * grid.spacing) / page.columns

                Repeater {
                    model: side.groups

                    Column {
                        id: group

                        required property var modelData

                        width: side.width

                        Label {
                            width: parent.width
                            topPadding: Theme.space10
                            bottomPadding: Theme.space4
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

                                objectName: "keyRow"
                                width: group.width
                                height: Theme.shortcutRowHeight

                                MatchText {
                                    id: name

                                    width: Math.min(implicitWidth, keys.x - Theme.space8)
                                    anchors.verticalCenter: parent.verticalCenter
                                    text: line.modelData.name
                                    marks: line.modelData.marks
                                    pixelSize: Theme.textMd
                                }

                                // Why it was found, when its name does not say it: "also: mark".
                                Label {
                                    anchors.left: name.right
                                    anchors.right: keys.left
                                    anchors.leftMargin: Theme.space4
                                    anchors.rightMargin: Theme.space8
                                    anchors.verticalCenter: parent.verticalCenter
                                    tone: Label.Muted
                                    text: line.modelData.note.length > 0 ? "· " + line.modelData.note : ""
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
}
