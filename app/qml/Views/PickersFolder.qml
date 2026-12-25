pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// Choosing a folder (DESIGN §3.13): "Move to…" and "Go to folder…". A field that filters, the
// folders used last, then the account's tree, and creating one at the foot, always in reach. The
// second step names the new folder and where it goes; "Inside" opens the same list to choose from.
//
// The core (`FolderPicker`) decides everything: which rows there are and in which order, what is
// marked, which step is shown and what a choice does. The focus stays in the field; the arrows move
// the mark. Esc goes one step back, then closes.
PickerPopup {
    id: popup

    required property var picker

    readonly property bool creating: picker.page === "create"
    readonly property bool choosingPlace: picker.page === "inside"

    // What a screen reader is told beside what the list says of its marked row.
    signal announced(string text)

    onAnnounced: (text) => contentItem.Accessible.announce(text)

    // Shows it for `purpose` ("move" or "go-to") under `anchor`.
    function show(purpose: string, anchor: Item, fromKeyboard: bool) {
        picker.open(purpose)
        find.clear()
        openUnder(anchor, fromKeyboard)
    }

    name: creating ? "New folder" : choosingPlace ? "Inside" : picker.title
    width: Theme.pickerWidth
    padding: creating ? Theme.space14 : Theme.menuPadding
    initialFocusItem: creating ? nameField.input : find

    onClosed: picker.close()

    Connections {
        target: popup.picker

        function onFinished() {
            popup.close()
        }

        // The list says what is marked; hidden, it cannot: nothing was found.
        function onMarkedTextChanged() {
            if (popup.opened && !popup.creating && !folders.visible && popup.picker.markedText.length > 0)
                popup.announced(popup.picker.markedText)
        }

        function onPageChanged() {
            if (popup.creating && !popup.wasInside)
                nameField.text = popup.picker.newName
            else if (!popup.creating)
                find.clear()
            popup.wasInside = popup.choosingPlace
            if (!popup.opened)
                return
            if (popup.creating)
                nameField.input.forceActiveFocus(Qt.TabFocusReason)
            else
                find.forceActiveFocus(Qt.TabFocusReason)
        }
    }

    // Coming back from choosing the place keeps the name as it was typed.
    property bool wasInside: false

    contentItem: Item {
        implicitHeight: popup.creating ? createPage.implicitHeight : listPage.implicitHeight

        Keys.onEscapePressed: (event) => {
            event.accepted = popup.picker.page !== "folders"
            if (event.accepted)
                popup.picker.back()
        }

        // --- The folders ---------------------------------------------------------------------------

        Column {
            id: listPage

            width: parent.width
            visible: !popup.creating
            spacing: Theme.menuGap

            PickersHeader {
                visible: popup.choosingPlace
                x: Theme.space10
                width: parent.width - 2 * x
                title: "Inside"
                onBackRequested: popup.picker.back()
            }

            Item {
                width: parent.width
                implicitHeight: find.height + Theme.space10

                PickerField {
                    id: find

                    objectName: "folderField"
                    x: Theme.space4
                    y: Theme.space4
                    width: parent.width - 2 * x
                    placeholderText: "Find a folder"
                    onTextEdited: popup.picker.search(text)

                    Keys.onPressed: (event) => {
                        const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                        const plain = event.modifiers === Qt.NoModifier || event.modifiers === Qt.KeypadModifier
                        if (enter && plain && popup.picker.createMarked) {
                            popup.picker.startCreate()
                            event.accepted = true
                        } else {
                            folders.press(event)
                        }
                    }
                }
            }

            Label {
                objectName: "folderNone"
                visible: text.length > 0
                width: parent.width
                leftPadding: Theme.space10
                rightPadding: Theme.space10
                topPadding: Theme.space8
                bottomPadding: Theme.space8
                textStyle: Label.Md
                tone: Label.Muted
                text: popup.picker.emptyText
                wrapMode: Text.Wrap
            }

            PickerList {
                id: folders

                objectName: "folderList"
                width: parent.width
                visible: count > 0
                picker: popup.picker
                maximumHeight: Math.min(Theme.pickerRows * (Theme.menuRowHeight + Theme.menuGap),
                                        popup.roomBelow)
                onChosen: (row) => popup.picker.choose(row)
                Accessible.name: "Folders"

                delegate: Column {
                    id: entry

                    required property int index
                    required property string heading
                    required property string name
                    required property string marks
                    required property string place
                    required property int depth
                    required property string spokenName
                    // A label, with the colour of its dot.
                    required property bool label
                    required property string colour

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
                        objectName: "folder-" + entry.index
                        width: parent.width
                        iconName: entry.label ? "" : "folder"
                        // As wide as the icon of a folder: the names stand under each other.
                        leading: Item {
                            width: Theme.icon
                            height: Theme.icon

                            CategoryDot {
                                objectName: "labelDot"
                                anchors.centerIn: parent
                                visible: entry.label
                                colour: entry.colour
                            }
                        }
                        text: entry.name
                        marks: entry.marks
                        note: entry.place
                        // Deep trees stay readable: the names keep at least half the row.
                        indent: Math.min(entry.depth * Theme.folderIndentStep, width / 2)
                        marked: popup.picker.markedRow === entry.index
                        keys: marked && find.length > 0 ? "Enter" : ""
                        spokenName: entry.spokenName
                        onActivated: popup.picker.choose(entry.index)
                    }
                }
            }

            Rectangle {
                visible: folders.visible && create.visible
                width: parent.width
                height: Theme.borderWidth + 2 * Theme.menuSeparatorMargin
                color: Theme.none

                Rectangle {
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width
                    height: Theme.borderWidth
                    color: Theme.border
                }
            }

            PickerRow {
                id: create

                objectName: "folderCreate"
                visible: popup.picker.createText.length > 0
                width: parent.width
                iconName: "plus"
                text: popup.picker.createText
                marked: popup.picker.createMarked
                keys: marked && find.length > 0 ? "Enter" : ""
                onActivated: popup.picker.startCreate()
            }
        }

        // --- A new one -----------------------------------------------------------------------------

        Column {
            id: createPage

            width: parent.width
            visible: popup.creating
            spacing: Theme.space14

            PickersHeader {
                width: parent.width
                title: "New folder"
                onBackRequested: popup.picker.back()
            }

            TextField {
                id: nameField

                objectName: "newFolderName"
                width: parent.width
                label: "Name"
                problem: popup.picker.problem
                onAccepted: popup.picker.create(text)
            }

            SelectField {
                objectName: "newFolderPlace"
                width: parent.width
                label: "Inside"
                iconName: "folder"
                value: popup.picker.newPlace
                onOpenRequested: popup.picker.choosePlace()
            }

            PickersButtons {
                width: parent.width
                actionText: popup.picker.createActionText
                onCancelled: popup.close()
                onConfirmed: popup.picker.create(nameField.text)
            }
        }
    }

    // What the window leaves the list under the field and above the foot.
    readonly property real roomBelow: {
        const window = parent ? parent.Window.window : null
        return window ? Math.max(3 * Theme.menuRowHeight, window.height - 2 * margins
                                 - 4 * Theme.menuRowHeight) : Number.MAX_VALUE
    }
}
