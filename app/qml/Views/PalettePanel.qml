pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The command palette (DESIGN §3.4): one field over one list of commands, folders, accounts and
// settings, at the top of the window without a scrim. The core (`CommandPalette`) finds and ranks
// the lines, says what each acts on and why one cannot run now, and which one is marked; Enter or a
// click runs it. A command that asks for more continues here: its name stands before the field as a
// chip, and Esc goes one step back before it closes. With several messages selected their number
// stands there instead.
PickerPopup {
    id: panel

    required property var commandPalette
    // The core's `Commands`, for the keys that opened it: pressed again, they close it.
    required property var commands

    function show() {
        if (engaged) {
            close()
            return
        }
        commandPalette.open()
        field.clear()
        openOnTop(true)
    }

    name: "Command palette"
    width: Math.min(Theme.paletteWidth, parent ? parent.width - 2 * margins : Theme.paletteWidth)
    padding: 0
    initialFocusItem: field

    onClosed: commandPalette.close()

    Connections {
        target: panel.commandPalette

        function onFinished() {
            panel.close()
        }

        // Another step, or the one before: the words typed belong to the step they were typed in.
        function onStepChanged() {
            field.text = panel.commandPalette.query
            field.forceActiveFocus(Qt.TabFocusReason)
        }
    }

    // The keys that opened it close it: the window's own shortcuts wait while it is open.
    Instantiator {
        model: panel.commands

        delegate: Shortcut {
            required property string commandId
            required property string keys

            sequences: [keys]
            enabled: panel.engaged && commandId === "command-palette"
            onActivated: panel.close()
        }
    }

    contentItem: Column {
        Keys.onEscapePressed: (event) => {
            event.accepted = panel.commandPalette.canGoBack
            if (event.accepted)
                panel.commandPalette.back()
        }

        Item {
            width: parent.width
            height: Theme.paletteInputHeight

            IconButton {
                id: back

                objectName: "paletteBack"
                visible: panel.commandPalette.canGoBack
                x: Theme.space8
                anchors.verticalCenter: parent.verticalCenter
                iconName: "chevron-left"
                text: "Back"
                shortcut: "Esc"
                onClicked: panel.commandPalette.back()
            }

            Rectangle {
                id: chip

                objectName: "paletteChip"
                visible: panel.commandPalette.chip.length > 0
                x: back.visible ? back.x + back.width + Theme.space10 : Theme.space16
                anchors.verticalCenter: parent.verticalCenter
                width: Math.min(chipText.implicitWidth, parent.width / 2) + 2 * Theme.space10
                height: Theme.controlSm
                radius: height / 2
                color: Theme.selectionInactive

                Text {
                    id: chipText

                    anchors.fill: parent
                    anchors.leftMargin: Theme.space10
                    anchors.rightMargin: Theme.space10
                    verticalAlignment: Text.AlignVCenter
                    text: panel.commandPalette.chip
                    textFormat: Text.PlainText
                    font.family: Theme.fontFamily
                    font.pixelSize: Theme.textMd
                    color: Theme.text
                    elide: Text.ElideRight
                }
            }

            T.TextField {
                id: field

                objectName: "paletteField"
                anchors.left: chip.visible ? chip.right : parent.left
                anchors.leftMargin: chip.visible ? Theme.space10 : Theme.space16
                anchors.right: parent.right
                anchors.rightMargin: Theme.space16
                height: parent.height
                padding: 0
                verticalAlignment: TextInput.AlignVCenter
                selectByMouse: true
                font.family: Theme.fontFamily
                font.pixelSize: Theme.textXl
                color: Theme.text
                selectionColor: Theme.textMarked
                selectedTextColor: Theme.textMarkedOn
                onTextEdited: panel.commandPalette.search(text)

                Text {
                    objectName: "palettePlaceholder"
                    anchors.fill: parent
                    visible: field.length === 0 && field.preeditText.length === 0
                    verticalAlignment: Text.AlignVCenter
                    text: panel.commandPalette.placeholder
                    textFormat: Text.PlainText
                    font: field.font
                    color: Theme.muted
                    elide: Text.ElideRight
                    Accessible.ignored: true
                }

                FieldMenu {
                    target: field
                }

                Keys.onPressed: (event) => {
                    // An empty field has nothing for Backspace to take: it takes the step.
                    if (event.key === Qt.Key_Backspace && length === 0 && panel.commandPalette.canGoBack) {
                        panel.commandPalette.back()
                        event.accepted = true
                    } else {
                        results.press(event)
                    }
                }

                Accessible.role: Accessible.EditableText
                Accessible.name: panel.commandPalette.chip.length > 0
                                 ? panel.commandPalette.chip + ", " + panel.commandPalette.placeholder : panel.commandPalette.placeholder
                Accessible.searchEdit: true
            }

            Rectangle {
                anchors.bottom: parent.bottom
                width: parent.width
                height: Theme.borderWidth
                color: Theme.border
            }
        }

        Column {
            width: parent.width
            padding: Theme.menuPadding

            readonly property real room: width - 2 * padding

            Label {
                objectName: "paletteNone"
                visible: text.length > 0
                width: parent.room
                leftPadding: Theme.space10
                rightPadding: Theme.space10
                topPadding: Theme.space12
                bottomPadding: Theme.space10
                textStyle: Label.Base
                tone: Label.Muted
                text: panel.commandPalette.emptyText
                wrapMode: Text.Wrap
            }

            PickerList {
                id: results

                objectName: "paletteList"
                width: parent.room
                spacing: 0
                picker: panel.commandPalette
                // Its rows and the two headings of the empty field, and never past the window.
                maximumHeight: Math.min(Theme.paletteRows * Theme.paletteRowHeight + 2 * Theme.groupHeaderHeight,
                                        Math.max(3 * Theme.paletteRowHeight, panel.roomBelow))
                onChosen: (row) => panel.commandPalette.run(row)
                Accessible.name: "Results"

                delegate: Column {
                    id: entry

                    required property int index
                    required property string heading
                    required property string icon
                    required property string name
                    required property string marks
                    required property string detail
                    required property string keys
                    required property bool available
                    required property string spokenName

                    width: ListView.view.width

                    Label {
                        visible: entry.heading.length > 0
                        width: parent.width
                        leftPadding: Theme.space10
                        rightPadding: Theme.space10
                        topPadding: Theme.space8
                        bottomPadding: Theme.space4
                        textStyle: Label.Sm
                        weight: Theme.weightMedium
                        tone: Label.Muted
                        text: entry.heading
                        elide: Text.ElideRight
                        Accessible.role: Accessible.Heading
                    }

                    PickerRow {
                        objectName: "result-" + entry.index
                        width: parent.width
                        rowHeight: Theme.paletteRowHeight
                        gap: Theme.space12
                        iconName: entry.icon
                        text: entry.name
                        marks: entry.marks
                        trailing: entry.detail
                        keys: entry.keys
                        available: entry.available
                        marked: panel.commandPalette.markedRow === entry.index
                        spokenName: entry.spokenName
                        onActivated: panel.commandPalette.run(entry.index)
                    }
                }
            }
        }

        // What the keys do here.
        Item {
            width: parent.width
            height: Theme.paletteFooterHeight

            Rectangle {
                width: parent.width
                height: Theme.borderWidth
                color: Theme.border
            }

            Row {
                x: Theme.space16
                anchors.verticalCenter: parent.verticalCenter
                spacing: Theme.space16

                Repeater {
                    model: [["Up / Down", "choose"], ["Enter", panel.commandPalette.enterText],
                            ["Esc", panel.commandPalette.canGoBack ? "back" : "close"]]

                    Row {
                        id: hint

                        required property var modelData

                        spacing: Theme.space6

                        Kbd {
                            anchors.verticalCenter: parent.verticalCenter
                            keys: hint.modelData[0]
                        }

                        Label {
                            objectName: "paletteHint"
                            textStyle: Label.Sm
                            tone: Label.Muted
                            text: hint.modelData[1]
                        }
                    }
                }
            }
        }
    }

    readonly property real roomBelow: parent ? parent.height - Theme.paletteTop - margins
        - Theme.paletteInputHeight - Theme.paletteFooterHeight - 2 * Theme.menuPadding : Number.MAX_VALUE
}
