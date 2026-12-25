import QtQuick
import MyMail

// A new category (DESIGN §3.13): its name, one of Outlook's 25 colours, whose name stands over
// them, and "Create and add" (or "Create", from the management dialog). The core (`CategoryPicker`)
// proposes the name and the colour, and says what is wrong with a name.
Column {
    id: page

    required property var picker
    // The step has one before it to go back to.
    property bool canGoBack: true
    readonly property alias nameInput: nameField.input

    signal backRequested()
    signal cancelled()

    function start() {
        nameField.text = picker.newName
    }

    spacing: Theme.space14

    PickersHeader {
        visible: page.canGoBack
        width: parent.width
        title: page.picker.labels ? "New label" : "New category"
        onBackRequested: page.backRequested()
    }

    Label {
        objectName: "newCategoryTitle"
        visible: !page.canGoBack
        width: parent.width
        textStyle: Label.Base
        weight: Theme.weightSemiBold
        text: page.picker.labels ? "New label" : "New category"
        Accessible.role: Accessible.Heading
    }

    TextField {
        id: nameField

        objectName: "newCategoryName"
        width: parent.width
        label: "Name"
        problem: page.picker.problem
        onAccepted: page.picker.create(text)
    }

    Column {
        width: parent.width
        spacing: Theme.space6

        Label {
            objectName: "colourName"
            width: parent.width
            textStyle: Label.Sm
            tone: Label.Muted
            text: page.picker.colourText
            elide: Text.ElideRight
        }

        CategorySwatches {
            objectName: "newCategoryColours"
            colours: page.picker.colours
            current: page.picker.newColour
            onChosen: (colour) => page.picker.chooseColour(colour)
        }

        Label {
            width: parent.width
            topPadding: Theme.space8
            textStyle: Label.Sm
            tone: Label.Muted
            text: "Outlook has the same 25 colours."
            wrapMode: Text.Wrap
        }
    }

    PickersButtons {
        width: parent.width
        actionText: page.picker.createActionText
        onCancelled: page.cancelled()
        onConfirmed: page.picker.create(nameField.text)
    }
}
