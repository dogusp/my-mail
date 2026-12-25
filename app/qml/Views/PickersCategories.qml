pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// The categories of the selected messages (DESIGN §3.13): a field that filters or names a new one,
// a row for each category with its box, and under them "New category…" and "Manage categories…". A
// dash in a box: some of the messages have it. The second step gives a new one its colour.
//
// The core (`CategoryPicker`) holds the rows, the mark, the step and the words. The focus stays in
// the field: the arrows move the mark, Enter turns the marked one on or off, and so does Space as
// long as nothing is being typed. It stays open for the next one; Esc closes it.
PickerPopup {
    id: popup

    required property var picker

    signal manageRequested()
    // What a screen reader is told beside what the list says of its marked row.
    signal announced(string text)

    onAnnounced: (text) => contentItem.Accessible.announce(text)

    readonly property bool creating: picker.page === "create"
    // Space belongs to the mark until something is typed, and again after an arrow.
    property bool browsing: true

    function show(anchor: Item, fromKeyboard: bool) {
        picker.open()
        find.clear()
        browsing = true
        openUnder(anchor, fromKeyboard)
    }

    function manage() {
        const target = returnFocusTo
        returnFocusTo = null
        close()
        if (target)
            target.forceActiveFocus(openedFromKeyboard ? Qt.TabFocusReason : Qt.PopupFocusReason)
        manageRequested()
    }

    // 0 for "New category…", 1 for "Manage categories…", under the rows; -1 for neither.
    readonly property int footMark: picker.markedRow - categories.count

    function run(row: int) {
        if (row < categories.count)
            picker.toggle(row)
        else if (row === categories.count)
            picker.startCreate()
        else
            manage()
    }

    name: creating ? picker.labels ? "New label" : "New category" : picker.labels ? "Labels" : "Categories"
    width: Theme.pickerWidth
    padding: creating ? Theme.space14 : Theme.menuPadding
    initialFocusItem: creating ? createPage.nameInput : find

    onClosed: picker.close()

    Connections {
        target: popup.picker

        function onFinished() {
            popup.close()
        }

        // The list says what is marked; hidden, it cannot: nothing was found.
        function onMarkedTextChanged() {
            if (popup.opened && !popup.creating && !categories.visible && popup.picker.markedText.length > 0)
                popup.announced(popup.picker.markedText)
        }

        function onPageChanged() {
            if (popup.creating)
                createPage.start()
            if (!popup.opened)
                return
            if (popup.creating)
                createPage.nameInput.forceActiveFocus(Qt.TabFocusReason)
            else
                find.forceActiveFocus(Qt.TabFocusReason)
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

                    objectName: "categoryField"
                    x: Theme.space4
                    y: Theme.space4
                    width: parent.width - 2 * x
                    placeholderText: popup.picker.labels ? "Find or make a label" : "Find or create a category"
                    onTextEdited: {
                        popup.browsing = length === 0
                        popup.picker.search(text)
                    }

                    Keys.onPressed: (event) => {
                        if (event.key === Qt.Key_Space && event.modifiers === Qt.NoModifier && popup.browsing
                                && popup.picker.markedRow >= 0) {
                            popup.run(popup.picker.markedRow)
                            event.accepted = true
                        } else if (categories.press(event)) {
                            popup.browsing = true
                        }
                    }
                }
            }

            Label {
                objectName: "categoryNone"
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
                id: categories

                objectName: "categoryList"
                width: parent.width
                visible: count > 0
                picker: popup.picker
                maximumHeight: Math.min(Theme.pickerRows * (Theme.menuRowHeight + Theme.menuGap),
                                        popup.roomBelow)
                onChosen: (row) => popup.run(row)
                Accessible.name: popup.picker.labels ? "Labels" : "Categories"

                delegate: PickerRow {
                    id: entry

                    required property int index
                    required property string name
                    required property string colour
                    // "on", "off", or "some" when only some of the messages have it.
                    required property string box
                    required property string countText
                    required marks
                    required spokenName

                    readonly property int boxValue: box === "on" ? CheckMark.On
                                                  : box === "some" ? CheckMark.Some : CheckMark.Off

                    objectName: "category-" + index
                    width: ListView.view.width
                    text: name
                    trailing: countText
                    marked: popup.picker.markedRow === index
                    onActivated: popup.picker.toggle(index)

                    leading: [
                        CheckMark {
                            id: tick

                            objectName: "categoryBox"
                            value: entry.boxValue
                            onSelection: entry.marked
                        },
                        CategoryDot {
                            anchors.left: tick.right
                            anchors.leftMargin: Theme.space10
                            anchors.verticalCenter: tick.verticalCenter
                            colour: entry.colour
                        }
                    ]

                    Accessible.role: Accessible.CheckBox
                    Accessible.checkable: true
                    Accessible.checked: boxValue === CheckMark.On
                    Accessible.checkStateMixed: boxValue === CheckMark.Some
                }
            }

            Item {
                visible: categories.visible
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
                objectName: "categoryCreate"
                width: parent.width
                iconName: "plus"
                text: popup.picker.createText
                marked: popup.footMark === 0
                keys: marked && find.length > 0 ? "Enter" : ""
                onActivated: popup.picker.startCreate()
            }

            PickerRow {
                objectName: "categoryManage"
                width: parent.width
                iconName: "settings"
                text: popup.picker.labels ? "Manage labels…" : "Manage categories…"
                marked: popup.footMark === 1
                onActivated: popup.manage()
            }
        }

        PickersNewCategory {
            id: createPage

            width: parent.width
            visible: popup.creating
            picker: popup.picker
            onBackRequested: popup.picker.back()
            onCancelled: popup.close()
        }
    }

    readonly property real roomBelow: {
        const window = parent ? parent.Window.window : null
        return window ? Math.max(3 * Theme.menuRowHeight, window.height - 2 * margins
                                 - 5 * Theme.menuRowHeight) : Number.MAX_VALUE
    }
}
