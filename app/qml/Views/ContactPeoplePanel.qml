pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// People to choose from (DESIGN §3.38), built from the category picker: "Add people…" of a group, and while writing the people of a
// group's chip, to see them or to leave somebody out. The core (`picker`) holds the rows, the mark and the words; the focus stays in the
// field, or on the list where nothing can be looked for.
PickerPopup {
    id: popup

    // The core's `GroupPeople`, or the `ChipPeople` of a mail.
    required property var picker

    property bool browsing: true

    function show(anchor: Item, fromKeyboard: bool) {
        find.clear()
        browsing = true
        openUnder(anchor, fromKeyboard)
    }

    objectName: "contactPeople"
    name: picker.title
    width: Math.min(Theme.scaled(Theme.pickerWidth), (parent?.Window.width ?? Theme.pickerWidth) - 2 * margins)
    initialFocusItem: picker.canSearch ? find : people

    onClosed: picker.close()

    Connections {
        target: popup.picker

        function onFinished() {
            popup.close()
        }
        function onMarkedTextChanged() {
            if (popup.opened && !people.visible && popup.picker.markedText.length > 0)
                popup.contentItem.Accessible.announce(popup.picker.markedText)
        }
    }

    function press(event: var) {
        if (event.key === Qt.Key_Space && event.modifiers === Qt.NoModifier && browsing && picker.boxes && picker.markedRow >= 0) {
            picker.toggle(picker.markedRow)
            event.accepted = true
        } else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && picker.boxes && picker.markedRow < 0) {
            // Nobody is marked until the core has found who was typed: it counts then.
            picker.toggle(-1)
            event.accepted = true
        } else if (people.press(event)) {
            browsing = true
        }
    }

    contentItem: Column {
        spacing: Theme.menuGap

        AnyScriptLabel {
            objectName: "peopleTitle"
            // The field says it where there is one.
            visible: !popup.picker.canSearch
            width: parent.width
            padding: Theme.space10
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Base
            weight: Theme.weightSemiBold
            text: popup.picker.title
            elide: Text.ElideRight
            maximumLineCount: 1
            Accessible.role: Accessible.Heading
        }
        Item {
            visible: popup.picker.canSearch
            width: parent.width
            implicitHeight: find.height + Theme.space10

            PickerField {
                id: find

                objectName: "peopleField"
                x: Theme.space4
                y: Theme.space4
                width: parent.width - 2 * x
                placeholderText: "Search contacts"
                onTextEdited: {
                    popup.browsing = length === 0
                    popup.picker.search(text)
                }
                Keys.onPressed: (event) => popup.press(event)
            }
        }
        Label {
            objectName: "peopleNone"
            visible: text.length > 0
            width: parent.width
            padding: Theme.space10
            textStyle: Label.Md
            tone: Label.Muted
            text: popup.picker.emptyText
            wrapMode: Text.Wrap
        }
        PickerList {
            id: people

            objectName: "peopleList"
            width: parent.width
            visible: count > 0
            activeFocusOnTab: !popup.picker.canSearch
            picker: popup.picker
            maximumHeight: Math.min(Theme.pickerRows / 2 * (Theme.contactRow + Theme.menuGap), popup.roomBelow)
            onChosen: (row) => { if (popup.picker.boxes) popup.picker.toggle(row) }
            Keys.onPressed: (event) => popup.press(event)
            Accessible.name: popup.picker.title

            delegate: Item {
                id: person

                required property int index
                required property string name
                required property string secondLine
                required property string initials
                required property string box
                required property string marks
                required property string secondMarks
                required property string spokenName

                readonly property bool marked: popup.picker.markedRow === index

                objectName: "person-" + index
                width: ListView.view.width
                implicitHeight: Theme.contactRow

                Rectangle {
                    objectName: "personMark"
                    anchors.fill: parent
                    radius: Theme.radiusControl
                    color: person.marked ? Theme.selection : !popup.picker.boxes ? Theme.none
                         : press.pressed ? Theme.press : hover.hovered ? Theme.hover : Theme.none
                    border.width: Theme.contrast && person.marked ? Theme.contrastFrame : 0
                    border.color: Theme.accent
                }
                CheckMark {
                    id: mark

                    objectName: "personBox"
                    visible: popup.picker.boxes
                    x: Theme.space10
                    anchors.verticalCenter: parent.verticalCenter
                    value: person.box === "on" ? CheckMark.On : CheckMark.Off
                    onSelection: person.marked
                }
                ContactFace {
                    id: face

                    x: mark.visible ? mark.x + mark.width + Theme.space10 : Theme.space10
                    anchors.verticalCenter: parent.verticalCenter
                    size: Theme.avatarSm
                    textSize: Theme.textSm
                    initials: person.initials
                }
                Column {
                    anchors.left: face.right
                    anchors.leftMargin: Theme.space10
                    anchors.right: parent.right
                    anchors.rightMargin: Theme.space10
                    anchors.verticalCenter: parent.verticalCenter

                    MatchText {
                        width: parent.width
                        height: Theme.textBaseLine
                        text: person.name
                        marks: person.marks
                    }
                    MatchText {
                        width: parent.width
                        height: Theme.textSmLine
                        text: person.secondLine
                        marks: person.secondMarks
                        pixelSize: Theme.textSm
                        color: person.marked ? Theme.textSoft : Theme.muted
                    }
                }
                HoverHandler {
                    id: hover
                }
                TapHandler {
                    id: press

                    enabled: popup.picker.boxes
                    onTapped: popup.picker.toggle(person.index)
                }

                Accessible.role: popup.picker.boxes ? Accessible.CheckBox : Accessible.ListItem
                Accessible.name: spokenName
                Accessible.checkable: popup.picker.boxes
                Accessible.checked: popup.picker.boxes && person.box === "on"
                Accessible.onPressAction: if (popup.picker.boxes) popup.picker.toggle(index)
            }
        }
        Item {
            visible: popup.picker.boxes
            width: parent.width
            implicitHeight: foot.implicitHeight + Theme.space8

            PickersButtons {
                id: foot

                x: Theme.space8
                width: parent.width - 2 * x
                actionText: popup.picker.actText
                onCancelled: popup.close()
                onConfirmed: popup.picker.act()
            }
        }
    }

    readonly property real roomBelow: {
        const window = parent ? parent.Window.window : null
        return window ? Math.max(2 * Theme.contactRow, window.height - 2 * margins - 6 * Theme.menuRowHeight) : Number.MAX_VALUE
    }
}
