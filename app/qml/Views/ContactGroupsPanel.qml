pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// "Groups…" (DESIGN §3.38), built from the category picker: the groups of the account with a box each, a field that finds one, and
// "New group", whose second step asks for its name. A dash in a box: some of the people are in it.
//
// The core (`picker`) holds the rows, the mark, the step and the words. The focus stays in the field: the arrows move the mark, Enter
// turns the marked one on or off, and so does Space as long as nothing is being typed. It stays open for the next one; Esc closes it.
PickerPopup {
    id: popup

    // The core's `ContactGroups`.
    required property var picker

    readonly property bool creating: picker.page === "create"
    // Space belongs to the mark until something is typed, and again after an arrow.
    property bool browsing: true

    function show(anchor: Item, fromKeyboard: bool) {
        find.clear()
        browsing = true
        openUnder(anchor, fromKeyboard)
    }
    function run(row: int) {
        if (row < groups.count)
            picker.toggle(row)
        else
            picker.startCreate()
    }

    objectName: "contactGroups"
    name: creating ? "New group" : "Groups"
    width: Math.min(Theme.pickerWidth, (parent?.Window.width ?? Theme.pickerWidth) - 2 * margins)
    padding: creating ? Theme.space14 : Theme.menuPadding
    initialFocusItem: creating ? nameField.input : find

    onClosed: picker.close()

    Connections {
        target: popup.picker

        function onFinished() {
            popup.close()
        }
        // The list says what is marked; hidden, it can't.
        function onMarkedTextChanged() {
            if (popup.opened && !popup.creating && !groups.visible && popup.picker.markedText.length > 0)
                popup.contentItem.Accessible.announce(popup.picker.markedText)
        }
        function onPageChanged() {
            if (popup.creating)
                nameField.text = popup.picker.newName
            if (popup.opened)
                (popup.creating ? nameField.input : find).forceActiveFocus(Qt.TabFocusReason)
        }
    }

    contentItem: Item {
        implicitHeight: popup.creating ? createPage.implicitHeight : listPage.implicitHeight

        Keys.onEscapePressed: (event) => {
            event.accepted = popup.creating
            if (event.accepted)
                popup.picker.back()
        }

        Column {
            id: listPage

            width: parent.width
            visible: !popup.creating
            spacing: Theme.menuGap

            Item {
                width: parent.width
                implicitHeight: find.height + Theme.space10

                PickerField {
                    id: find

                    objectName: "groupField"
                    x: Theme.space4
                    y: Theme.space4
                    width: parent.width - 2 * x
                    placeholderText: "Name of the group"
                    onTextEdited: {
                        popup.browsing = length === 0
                        popup.picker.search(text)
                    }
                    Keys.onPressed: (event) => {
                        if (event.key === Qt.Key_Space && event.modifiers === Qt.NoModifier && popup.browsing && popup.picker.markedRow >= 0) {
                            popup.run(popup.picker.markedRow)
                            event.accepted = true
                        } else if (groups.press(event)) {
                            popup.browsing = true
                        }
                    }
                }
            }
            Label {
                objectName: "groupNone"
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
                id: groups

                objectName: "groupList"
                width: parent.width
                visible: count > 0
                picker: popup.picker
                maximumHeight: Math.min(Theme.pickerRows * (Theme.menuRowHeight + Theme.menuGap), popup.roomBelow)
                onChosen: (row) => popup.run(row)
                Accessible.name: "Groups"

                delegate: Item {
                    id: entry

                    required property int index
                    // `account` heads its groups.
                    required property string kind
                    required property string name
                    // `on`, `off`, or `some` when only some of the people are in it.
                    required property string box
                    // What goes with this change ("The group goes with the last person in it.").
                    required property string note
                    required property string marks
                    required property string spokenName

                    readonly property int boxValue: box === "on" ? CheckMark.On : box === "some" ? CheckMark.Some : CheckMark.Off
                    readonly property bool heads: kind === "account"

                    objectName: "group-" + index
                    width: ListView.view.width
                    implicitHeight: heads ? heading.implicitHeight : row.implicitHeight + (noteText.visible ? noteText.height + Theme.space6 : 0)

                    MenuLabel {
                        id: heading

                        visible: entry.heads
                        width: parent.width
                        text: entry.name
                    }
                    PickerRow {
                        id: row

                        objectName: "groupRow"
                        visible: !entry.heads
                        width: parent.width
                        text: entry.heads ? "" : entry.name
                        marks: entry.marks
                        spokenName: entry.spokenName
                        marked: popup.picker.markedRow === entry.index
                        onActivated: popup.picker.toggle(entry.index)
                        leading: CheckMark {
                            objectName: "groupBox"
                            value: entry.boxValue
                            onSelection: row.marked
                        }

                        Accessible.role: Accessible.CheckBox
                        Accessible.checkable: true
                        Accessible.checked: entry.boxValue === CheckMark.On
                        Accessible.checkStateMixed: entry.boxValue === CheckMark.Some
                        Accessible.description: entry.note
                    }
                    Label {
                        id: noteText

                        objectName: "groupNote"
                        visible: !entry.heads && text.length > 0
                        x: Theme.space10 + Theme.checkBoxSize + Theme.space10
                        y: row.height
                        width: parent.width - x - Theme.space10
                        textStyle: Label.Sm
                        tone: Label.Muted
                        text: entry.note
                        wrapMode: Text.Wrap
                        Accessible.ignored: true
                    }
                }
            }
            Item {
                visible: groups.visible
                width: parent.width
                height: Theme.borderWidth + 2 * Theme.menuSeparatorMargin

                Rectangle {
                    anchors.verticalCenter: parent.verticalCenter
                    width: parent.width
                    height: Theme.borderWidth
                    color: Theme.border
                }
            }
            PickerRow {
                objectName: "groupCreate"
                width: parent.width
                iconName: "plus"
                text: popup.picker.createText
                marked: popup.picker.markedRow === groups.count
                keys: marked && find.length > 0 ? "Enter" : ""
                onActivated: popup.picker.startCreate()
            }
        }

        Column {
            id: createPage

            width: parent.width
            visible: popup.creating
            spacing: Theme.space14

            PickersHeader {
                width: parent.width
                title: "New group"
                onBackRequested: popup.picker.back()
            }
            TextField {
                id: nameField

                objectName: "newGroupName"
                width: parent.width
                label: "Name of the group"
                problem: popup.picker.problem
                onAccepted: popup.picker.create(text)
            }
            PickersButtons {
                width: parent.width
                actionText: popup.picker.createActionText
                onCancelled: popup.close()
                onConfirmed: popup.picker.create(nameField.text)
            }
        }
    }

    readonly property real roomBelow: {
        const window = parent ? parent.Window.window : null
        return window ? Math.max(3 * Theme.menuRowHeight, window.height - 2 * margins - 5 * Theme.menuRowHeight) : Number.MAX_VALUE
    }
}
