import QtQuick
import MyMail

// A new category (DESIGN §3.13): its name, one of Outlook's 25 colours, whose name stands over
// them, and "Create and add" (or "Create", from the management dialog). The core (`CategoryPicker`)
// proposes the name and the colour, and says what is wrong with a name. A label can go in another one:
// "Inside" opens the labels in the place of the page (§3.36).
Column {
    id: page

    required property var picker
    // The step has one before it to go back to.
    property bool canGoBack: true
    readonly property alias nameInput: nameField.input
    // Where a new label goes is being chosen.
    property bool choosingPlace: false

    signal backRequested()
    signal cancelled()

    function start() {
        choosingPlace = false
        nameField.text = picker.newName
    }

    // The name stays as it was typed.
    function leavePlaces() {
        choosingPlace = false
        nameField.input.forceActiveFocus(Qt.TabFocusReason)
    }

    // One step back at a time.
    Keys.onEscapePressed: (event) => {
        event.accepted = choosingPlace
        if (choosingPlace)
            leavePlaces()
    }

    spacing: Theme.space14

    PickersHeader {
        visible: page.choosingPlace
        width: parent.width
        title: "Inside"
        onBackRequested: page.leavePlaces()
    }

    PickersLabels {
        id: places

        objectName: "newLabelPlaces"
        visible: page.choosingPlace
        width: parent.width
        name: "Inside"
        rows: page.picker.places
        emptyText: page.picker.placesEmpty
        onSearched: (text) => page.picker.findPlace(text)
        onChosen: (row) => {
            page.picker.choosePlace(row)
            page.leavePlaces()
        }
    }

    PickersHeader {
        visible: page.canGoBack && !page.choosingPlace
        width: parent.width
        title: page.picker.labels ? "New label" : "New category"
        onBackRequested: page.backRequested()
    }

    Label {
        objectName: "newCategoryTitle"
        visible: !page.canGoBack && !page.choosingPlace
        width: parent.width
        textStyle: Label.Base
        weight: Theme.weightSemiBold
        text: page.picker.labels ? "New label" : "New category"
        Accessible.role: Accessible.Heading
    }

    TextField {
        id: nameField

        objectName: "newCategoryName"
        visible: !page.choosingPlace
        width: parent.width
        label: "Name"
        problem: page.picker.problem
        onAccepted: page.picker.create(text)
    }

    SelectField {
        objectName: "newLabelPlace"
        visible: page.picker.labels && !page.choosingPlace
        width: parent.width
        label: "Inside"
        iconName: "tag"
        value: page.picker.newPlace
        onOpenRequested: {
            page.choosingPlace = true
            places.start()
            places.field.forceActiveFocus(Qt.TabFocusReason)
        }
    }

    Column {
        visible: !page.choosingPlace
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
            objectName: "newCategoryHint"
            // Gmail's labels and the keywords of a mail server are no categories of Outlook.
            visible: page.picker.outlook
            width: parent.width
            topPadding: Theme.space8
            textStyle: Label.Sm
            tone: Label.Muted
            text: "Outlook has the same 25 colours."
            wrapMode: Text.Wrap
        }
    }

    PickersButtons {
        visible: !page.choosingPlace
        width: parent.width
        actionText: page.picker.createActionText
        onCancelled: page.cancelled()
        onConfirmed: page.picker.create(nameField.text)
    }
}
