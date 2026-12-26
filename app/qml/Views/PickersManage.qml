pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// Managing an account's categories (DESIGN §3.13): each with its colour, which a click changes, how
// many messages have it, and Delete, which can be undone from its toast. Microsoft does not let a
// category be renamed, so nothing here offers it. The list is one Tab stop where Up and Down move;
// Tab goes on to the row's two buttons.
Dialog {
    id: dialog

    required property var picker

    title: picker.manageTitle
    preferredWidth: Theme.categoriesWidth
    initialFocusItem: rows.count > 0 ? rows : create

    onClosed: picker.close()

    function show(fromKeyboard: bool) {
        picker.manage()
        rows.currentIndex = 0
        if (fromKeyboard)
            openFromKeyboard()
        else
            openFromPointer()
    }

    contentItem: Item {
        id: body

        implicitHeight: (hint.visible ? hint.height : 0) + rows.contentHeight + foot.height + Theme.space14 + Theme.space10

        Label {
            id: hint

            x: Theme.space20
            y: Theme.space14
            width: parent.width - 2 * x
            objectName: "manageHint"
            // Gmail's labels and the keywords of a mail server are no categories of Outlook.
            visible: dialog.picker.outlook
            textStyle: Label.Note
            tone: Label.Muted
            text: "They are kept in your mailbox, so Outlook shows the same ones."
            wrapMode: Text.Wrap
        }

        ListView {
            id: rows

            objectName: "manageList"
            anchors.top: hint.visible ? hint.bottom : hint.top
            anchors.topMargin: Theme.space10
            anchors.bottom: foot.top
            x: Theme.space20
            width: parent.width - 2 * x
            clip: true
            model: dialog.picker
            activeFocusOnTab: true
            boundsBehavior: Flickable.StopAtBounds
            interactive: contentHeight > height
            highlightFollowsCurrentItem: false

            T.ScrollBar.vertical: ScrollBar {}

            // Up and Down also when the list is too short to scroll.
            keyNavigationEnabled: true

            // The keys stay where the deleted row was.
            function deleteRow(row: int, byKeyboard: bool) {
                const words = dialog.picker.deleteQuestion(row)
                if (words.length === 0) {
                    deleteNow(row)
                    return
                }
                [question.title, question.message] = words.split("\n")
                if (byKeyboard)
                    question.openFromKeyboard()
                else
                    question.openFromPointer()
            }

            function deleteNow(row: int) {
                dialog.picker.deleteCategory(row)
                currentIndex = Math.min(row, count - 1)
            }

            Keys.onPressed: (event) => {
                if (event.key === Qt.Key_Home)
                    currentIndex = 0
                else if (event.key === Qt.Key_End)
                    currentIndex = count - 1
                else if (event.key === Qt.Key_Delete && currentIndex >= 0 && currentIndex < count)
                    deleteRow(currentIndex, true)
                else if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter
                          || event.key === Qt.Key_Space) && currentItem)
                    (currentItem as ManageRow).chooseColour(true)
                else
                    return
                event.accepted = true
            }

            delegate: ManageRow {}

            Accessible.role: Accessible.List
            Accessible.name: dialog.title
        }

        Item {
            id: foot

            anchors.bottom: parent.bottom
            x: Theme.space20
            width: parent.width - 2 * x
            height: Theme.space16 + create.height + Theme.space20

            Rectangle {
                width: parent.width
                height: Theme.borderWidth
                color: Theme.border
            }

            Button {
                id: create

                objectName: "manageCreate"
                y: Theme.space16
                size: Button.Small
                iconName: "plus"
                text: dialog.picker.labels ? "New label" : "New category"
                onClicked: {
                    dialog.picker.startCreate()
                    newPage.start()
                    newPanel.openUnder(create, visualFocus)
                }
            }
        }
    }

    component ManageRow: Item {
        id: row

        required property int index
        required property string name
        required property string colour
        required property string messagesText
        // "Hidden in the folder list", of a label.
        required property string note
        readonly property bool cursor: ListView.isCurrentItem

        function chooseColour(fromKeyboard: bool) {
            colourPanel.row = index
            colourPanel.colour = Qt.binding(() => row.colour)
            colourPanel.openUnder(colourButton, fromKeyboard)
        }

        width: ListView.view.width
        height: Theme.categoryRowHeight + Theme.borderWidth

        Rectangle {
            width: parent.width
            height: Theme.borderWidth
            color: Theme.border
        }

        Item {
            id: line

            y: Theme.borderWidth
            width: parent.width
            height: Theme.categoryRowHeight

            Rectangle {
                anchors.fill: parent
                color: Theme.hover
                visible: over.hovered || colourPanel.opened && colourPanel.row === row.index
            }

            HoverHandler {
                id: over
            }

            FocusRing {
                shown: row.cursor && rows.activeFocus && !colourPanel.opened
                inside: true
                targetRadius: Theme.radiusControl
            }

            IconButton {
                id: colourButton

                objectName: "colourOf"
                x: Theme.space4
                anchors.verticalCenter: parent.verticalCenter
                text: "Colour of " + row.name
                focusPolicy: row.cursor ? Qt.TabFocus : Qt.NoFocus
                onClicked: row.chooseColour(visualFocus)

                CategoryDot {
                    anchors.centerIn: parent
                    size: Theme.categoryDotButton
                    colour: row.colour
                }
            }

            AnyScriptLabel {
                id: called

                // Up to the number, less what the note takes: that gets two thirds of it at most.
                readonly property real room: Math.max(0, count.x - x - Theme.space8)

                anchors.left: colourButton.right
                anchors.leftMargin: Theme.space8
                anchors.verticalCenter: parent.verticalCenter
                width: Math.min(implicitWidth, hidden.visible ? room - hidden.width - Theme.space8 : room)
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Base
                weight: Theme.weightMedium
                text: row.name
                elide: Text.ElideRight
            }

            Label {
                id: hidden

                objectName: "labelNote"
                visible: text.length > 0
                anchors.left: called.right
                anchors.leftMargin: Theme.space8
                anchors.verticalCenter: parent.verticalCenter
                width: Math.min(implicitWidth, Math.max(0, called.room * 2 / 3 - Theme.space8))
                textStyle: Label.Sm
                tone: Label.Muted
                text: row.note
                elide: Text.ElideRight
            }

            Label {
                id: count

                objectName: "manageCount"
                anchors.right: remove.left
                anchors.rightMargin: Theme.space8
                anchors.verticalCenter: parent.verticalCenter
                textStyle: Label.Sm
                tone: Label.Muted
                text: row.messagesText
            }

            IconButton {
                id: remove

                objectName: "deleteCategory"
                anchors.right: parent.right
                anchors.rightMargin: Theme.space4
                anchors.verticalCenter: parent.verticalCenter
                iconName: "delete"
                text: "Delete " + row.name
                focusPolicy: row.cursor ? Qt.TabFocus : Qt.NoFocus
                onClicked: {
                    // The row goes: the keys go to the list, not nowhere.
                    const byKeyboard = visualFocus
                    if (byKeyboard)
                        rows.forceActiveFocus(Qt.TabFocusReason)
                    rows.deleteRow(row.index, byKeyboard)
                }
            }
        }

        Accessible.role: Accessible.ListItem
        Accessible.name: [name, note, messagesText].filter(part => part.length > 0).join(", ")
        Accessible.focusable: true
        Accessible.focused: cursor && rows.activeFocus
    }

    // A label goes at Gmail too: that is asked first.
    ConfirmDialog {
        id: question

        objectName: "labelQuestion"
        actionText: "Delete the label"
        onConfirmed: {
            for (let row = 0; row < rows.count; ++row) {
                // The list may have changed meanwhile: the title names the label.
                if (dialog.picker.deleteQuestion(row).split("\n")[0] === title) {
                    rows.deleteNow(row)
                    return
                }
            }
        }
    }

    // The colours of one category, under its button.
    PickerPopup {
        id: colourPanel

        property int row: -1
        property string colour

        objectName: "manageColours"
        name: "Colour"
        padding: Theme.space10
        initialFocusItem: swatches

        contentItem: CategorySwatches {
            id: swatches

            colours: dialog.picker.colours
            current: colourPanel.colour
            onChosen: (colour) => dialog.picker.recolour(colourPanel.row, colour)
            Keys.onReturnPressed: colourPanel.close()
            Keys.onEnterPressed: colourPanel.close()
        }
    }

    PickerPopup {
        id: newPanel

        objectName: "manageNew"
        name: dialog.picker.labels ? "New label" : "New category"
        width: Theme.pickerWidth
        padding: Theme.space14
        initialFocusItem: newPage.nameInput
        onClosed: dialog.picker.back()

        contentItem: PickersNewCategory {
            id: newPage

            picker: dialog.picker
            canGoBack: false
            onCancelled: newPanel.close()
        }

        Connections {
            target: dialog.picker

            function onFinished() {
                newPanel.close()
            }
        }
    }
}
