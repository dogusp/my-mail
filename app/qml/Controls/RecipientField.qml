pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// A row of the people a mail goes to (DESIGN §3.2): the label, a chip for each, and the field for
// more, with suggestions under it. The core takes what is typed apart (`recipients`) and knows whom
// to suggest (`suggestions`).
//
// The field is one Tab stop. Enter, Tab, comma and semicolon make a chip of what is typed; Up and Down
// choose a suggestion, Enter and Tab take it, Esc closes them. Backspace or Left at the beginning goes
// to the last chip, Left and Right walk along them, and typing goes back to the field. While it is not
// being used it is at most three lines tall and says how many more there are.
FocusScope {
    id: field

    required property string label
    // "to", "cc" or "bcc".
    required property string fieldName
    required property var recipients
    required property var suggestions
    // Nothing more is taken.
    property bool readOnly: false
    property int labelWidth: Theme.composeLabelWidth
    // What sits at the row's far edge (the Cc and Bcc buttons).
    property alias trailing: trailingRow.data
    // Something here has to be put right; the words are under the row.
    property string problem

    readonly property alias input: inputField
    readonly property bool used: inputField.activeFocus || chipFocused
    property bool chipFocused: false
    readonly property bool folded: !used && !list.pointed
    property int hiddenCount: 0

    function chipAt(row: int): RecipientChip {
        return chips.itemAt(row) as RecipientChip
    }

    function focusChip(row: int) {
        if (row >= chips.count)
            inputField.forceActiveFocus(Qt.TabFocusReason)
        else if (row >= 0)
            chipAt(row).forceActiveFocus(Qt.TabFocusReason)
    }

    function commit() {
        suggestions.clear()
        if (inputField.text.trim().length > 0)
            recipients.commit(inputField.text)
        inputField.clear()
    }

    function accept(row: int) {
        // What was typed stands for the person now.
        inputField.clear()
        suggestions.accept(row)
        inputField.forceActiveFocus(Qt.OtherFocusReason)
    }

    function edit(row: int) {
        commit()
        const words = recipients.takeBack(row)
        inputField.forceActiveFocus(Qt.OtherFocusReason)
        inputField.text = words
        inputField.selectAll()
    }

    function removeChip(row: int, keepPlace: bool) {
        recipients.removeRow(row)
        if (keepPlace)
            Qt.callLater(() => focusChip(Math.min(row, chips.count)))
    }

    // Places the chips and the field on lines. (A Flow would take a chip that is hidden out of the
    // lines, and with it the reason to hide it.)
    function arrange() {
        const room = list.width
        const gap = Theme.space6
        const line = Theme.controlSm + gap
        const places = []
        let x = 0
        let row = 0
        for (let at = 0; at < chips.count; ++at) {
            const chip = chips.itemAt(at)
            if (!chip)
                return
            if (x > 0 && x + chip.implicitWidth > room) {
                x = 0
                ++row
            }
            places.push([x, row])
            x += chip.implicitWidth + gap
        }
        let shown = places.length
        if (folded && row >= Theme.composeRecipientLines) {
            // As many as leave the last line room for "14 more".
            shown = places.findIndex(place => place[1] >= Theme.composeRecipientLines)
            const end = at => places[at][0] + chips.itemAt(at).implicitWidth + gap
            hiddenCount = places.length - shown
            while (shown > 1 && end(shown - 1) + more.implicitWidth > room) {
                --shown
                hiddenCount = places.length - shown
            }
            more.x = end(shown - 1)
            more.y = places[shown - 1][1] * line
            row = places[shown - 1][1]
        } else {
            hiddenCount = 0
        }
        for (let at = 0; at < places.length; ++at) {
            const chip = chips.itemAt(at)
            chip.x = places[at][0]
            chip.y = places[at][1] * line
            chip.visible = at < shown
        }
        if (hiddenCount === 0 && x > 0 && x + Theme.composeInputMin > room) {
            x = 0
            // Nobody types there: no empty line for it.
            if (!folded)
                ++row
        }
        inputField.x = hiddenCount > 0 || (folded && x === 0 && row > 0) ? 0 : x
        inputField.y = hiddenCount > 0 ? 0 : row * line
        inputField.width = room - inputField.x
        list.lines = row + 1
    }

    readonly property bool foldedNow: folded
    onFoldedNowChanged: Qt.callLater(arrange)
    Component.onCompleted: arrange()

    implicitHeight: Math.max(Theme.controlXl, list.height + 2 * Theme.space8 + Theme.space2)

    Label {
        id: labelText

        x: Theme.space16
        width: field.labelWidth
        height: Theme.controlXl
        textStyle: Label.Md
        tone: Label.Muted
        text: field.label
        Accessible.ignored: true
    }

    // A click beside the field goes to it.
    TapHandler {
        onTapped: inputField.forceActiveFocus(Qt.MouseFocusReason)
    }

    Item {
        id: list

        property int lines: 1
        // A press inside keeps the lines where they are until it is over.
        readonly property bool pointed: pressed.active
        readonly property int lineCount: lines

        objectName: "recipientChips"
        anchors.left: labelText.right
        anchors.leftMargin: Theme.space8
        anchors.right: trailingRow.left
        anchors.rightMargin: trailingRow.width > 0 ? Theme.space8 : 0
        y: Math.round((Theme.controlXl - Theme.controlSm) / 2)
        height: lines * Theme.controlSm + (lines - 1) * Theme.space6
        onWidthChanged: Qt.callLater(field.arrange)

        PointHandler {
            id: pressed
        }

        Repeater {
            id: chips

            model: field.recipients
            onItemAdded: Qt.callLater(field.arrange)
            onItemRemoved: Qt.callLater(field.arrange)

            delegate: RecipientChip {
                id: chip

                objectName: field.fieldName + "Chip" + index
                maximumWidth: list.width
                width: implicitWidth
                // A chip that came a moment before its window closes is measured when the field has gone.
                onImplicitWidthChanged: if (field) Qt.callLater(field.arrange)
                onEditRequested: field.edit(index)
                onRemoveRequested: field.removeChip(index, activeFocus)
                onActiveFocusChanged: field.chipFocused = activeFocus

                Keys.onLeftPressed: field.focusChip(index - 1)
                Keys.onRightPressed: field.focusChip(index + 1)
                Keys.onPressed: (event) => {
                    if (event.key === Qt.Key_Home)
                        field.focusChip(0)
                    else if (event.key === Qt.Key_End)
                        field.focusChip(chips.count)
                    else if (event.text.length > 0 && event.text >= " " && event.key !== Qt.Key_Delete
                             && event.key !== Qt.Key_Backspace && event.key !== Qt.Key_Return
                             && event.key !== Qt.Key_Enter
                             && !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier))) {
                        inputField.forceActiveFocus(Qt.OtherFocusReason)
                        inputField.insert(inputField.length, event.text)
                    } else {
                        event.accepted = false
                        return
                    }
                    event.accepted = true
                }
            }
        }

        T.Button {
            id: more

            objectName: "moreRecipients"
            visible: field.hiddenCount > 0
            leftPadding: Theme.space10
            rightPadding: Theme.space10
            implicitWidth: implicitContentWidth + leftPadding + rightPadding
            implicitHeight: Theme.controlSm
            focusPolicy: Qt.NoFocus
            text: field.hiddenCount + " more"
            onClicked: inputField.forceActiveFocus(Qt.MouseFocusReason)

            contentItem: Label {
                textStyle: Label.Md
                tone: Label.Soft
                text: more.text
                Accessible.ignored: true
            }

            background: Rectangle {
                radius: height / 2
                color: more.down ? Theme.press : more.hovered ? Theme.hover : Theme.none
                border.width: Theme.borderWidth
                border.color: Theme.border
            }

            Accessible.role: Accessible.Button
            Accessible.name: "Show " + text
        }

        T.TextField {
            id: inputField

            objectName: field.fieldName + "Input"
            height: Theme.controlSm
            focus: true
            padding: 0
            verticalAlignment: TextInput.AlignVCenter
            selectByMouse: true
            readOnly: field.readOnly
            inputMethodHints: Qt.ImhEmailCharactersOnly | Qt.ImhNoAutoUppercase
            opacity: field.hiddenCount > 0 ? 0 : 1
            font.family: Theme.fontFamily
            font.pixelSize: Theme.textBase
            color: Theme.text
            selectionColor: Theme.textMarked
            selectedTextColor: Theme.textMarkedOn
            background: null

            onTextEdited: {
                const rest = field.recipients.typed(text)
                if (rest !== text)
                    text = rest
                field.suggestions.search(field.fieldName, text)
                completion.marked = 0
            }
            onActiveFocusChanged: {
                // What was typed is somebody to write to, also when the user goes on elsewhere.
                if (!activeFocus && !inputMenu.taken)
                    field.commit()
            }

            Keys.onPressed: (event) => {
                const plain = (event.modifiers & ~Qt.KeypadModifier) === 0
                const enter = event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                event.accepted = true
                if (plain && completion.visible && (enter || event.key === Qt.Key_Tab))
                    field.accept(completion.marked)
                else if (plain && completion.visible && event.key === Qt.Key_Down)
                    completion.mark(completion.marked + 1)
                else if (plain && completion.visible && event.key === Qt.Key_Up)
                    completion.mark(completion.marked - 1)
                else if (plain && completion.visible && event.key === Qt.Key_Escape)
                    field.suggestions.clear()
                else if (plain && text.length > 0 && (enter || event.key === Qt.Key_Tab))
                    field.commit()
                else if (plain && cursorPosition === 0 && selectedText.length === 0 && chips.count > 0
                         && (event.key === Qt.Key_Backspace && !event.isAutoRepeat || event.key === Qt.Key_Left))
                    field.focusChip(chips.count - 1)
                else
                    event.accepted = false
            }

            FieldMenu {
                id: inputMenu

                target: inputField
            }

            Accessible.role: Accessible.EditableText
            Accessible.name: field.label
            Accessible.description: field.problem.length > 0 ? field.problem
                                  : chips.count === 1 ? field.chipAt(0)?.spokenName ?? ""
                                  : chips.count > 1 ? chips.count + " people" : ""
        }
    }

    Row {
        id: trailingRow

        anchors.right: parent.right
        anchors.rightMargin: Theme.space12
        y: Math.round((Theme.controlXl - Theme.control) / 2)
    }

    T.Popup {
        id: completion

        property int marked: 0

        function mark(row: int) {
            marked = Math.max(0, Math.min(people.count - 1, row))
            const person = people.itemAt(marked)
            if (person)
                inputField.Accessible.announce(person.Accessible.name)
        }

        objectName: "completion"

        readonly property PopupName spokenName: PopupName {
            popup: completion
            name: "Suggestions"
        }

        parent: inputField
        y: inputField.height + Theme.space6
        margins: Theme.space6
        padding: Theme.menuPadding
        width: Theme.suggestionsWidth
        implicitHeight: implicitContentHeight + topPadding + bottomPadding
        focus: false
        closePolicy: T.Popup.NoAutoClose
        visible: inputField.activeFocus && people.count > 0

        background: FloatingSurface {}

        contentItem: Column {
            spacing: Theme.menuGap

            Repeater {
                id: people

                model: field.suggestions

                delegate: Item {
                    id: person

                    required property int index
                    required property string name
                    required property string nameMarks
                    required property string address
                    required property string addressMarks
                    required property string initials
                    readonly property bool marked: index === completion.marked

                    objectName: "suggestion" + index
                    width: completion.availableWidth
                    height: Math.max(Theme.controlXl, words.height + Theme.space8)

                    Rectangle {
                        anchors.fill: parent
                        radius: Theme.radiusControl
                        color: person.marked ? Theme.selection : pointer.hovered ? Theme.hover : Theme.none
                        border.width: Theme.contrast && person.marked ? Theme.contrastFrame : 0
                        border.color: Theme.accent
                    }

                    Avatar {
                        id: avatar

                        x: Theme.space8
                        anchors.verticalCenter: parent.verticalCenter
                        size: Theme.avatarMd
                        textSize: Theme.textSm
                        initials: person.initials
                    }

                    Column {
                        id: words

                        anchors.left: avatar.right
                        anchors.leftMargin: Theme.space10
                        anchors.right: enterHint.left
                        anchors.rightMargin: Theme.space8
                        anchors.verticalCenter: parent.verticalCenter

                        MatchText {
                            width: parent.width
                            text: person.name
                            marks: person.nameMarks
                        }
                        MatchText {
                            width: parent.width
                            text: person.address
                            marks: person.addressMarks
                            pixelSize: Theme.textSm
                            color: person.marked ? Theme.textSoft : Theme.muted
                        }
                    }

                    Kbd {
                        id: enterHint

                        anchors.right: parent.right
                        anchors.rightMargin: Theme.space8
                        anchors.verticalCenter: parent.verticalCenter
                        width: visible ? implicitWidth : 0
                        keys: person.marked ? "Enter" : ""
                        soft: true
                    }

                    HoverHandler {
                        id: pointer
                    }

                    // On press: a click must not take the focus out of the field first.
                    TapHandler {
                        gesturePolicy: TapHandler.ReleaseWithinBounds
                        onTapped: field.accept(person.index)
                    }

                    Accessible.role: Accessible.ListItem
                    Accessible.name: name + ", " + address
                    Accessible.selectable: true
                    Accessible.selected: marked
                    Accessible.onPressAction: field.accept(index)
                }
            }
        }
    }
}
