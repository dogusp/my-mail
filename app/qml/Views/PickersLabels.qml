pragma ComponentBehavior: Bound

import QtQuick
import MyMail

// An account's labels to choose from (DESIGN §3.35, §3.36): where a new one goes, and which the folder list shows. A field that
// filters, and the labels as a tree with their dots, with a box each where several can be on. The rows are the core's; the focus stays
// in the field, and only which row the arrows are on is kept here. With boxes, "Show all" and "Hide all" under the list are for those that
// are listed.
Column {
    id: labels

    // What it is for, for screen readers.
    required property string name
    // The core's rows: name, depth, label (the top of an account is none), colour, shown, marks and spokenName.
    required property var rows
    property string emptyText
    // Each has a box: Space and Enter turn it on or off, and the list stays.
    property bool boxes: false
    // The most the list grows to before it scrolls.
    property real maximumHeight: Theme.pickerRows * (Theme.menuRowHeight + Theme.menuGap)
    readonly property alias field: find
    // Space belongs to the mark until something is typed, and again after an arrow.
    property bool browsing: true

    signal searched(string text)
    signal chosen(int row)
    signal allChosen(bool shown)

    // What a screen reader is told of the marked row: a box says whether it is on.
    function said(row: int): string {
        const one = labels.rows[row]
        return !one ? labels.emptyText
             : !labels.boxes ? one.spokenName
             : one.spokenName + (one.shown ? ", checked" : ", not checked")
    }

    function start() {
        find.clear()
        labels.browsing = true
        labels.searched("")
        mark.markedRow = 0
    }

    // The rows are a new array whenever one of them changes: the mark stays where it is, inside them.
    onRowsChanged: mark.markedRow = Math.max(0, Math.min(mark.markedRow, rows.length - 1))

    spacing: Theme.menuGap

    QtObject {
        id: mark

        property int markedRow: 0
        readonly property string markedText: labels.said(markedRow)

        function moveMark(step: int) {
            markedRow = Math.max(0, Math.min(markedRow + step, labels.rows.length - 1))
        }
    }

    Item {
        width: parent.width
        implicitHeight: find.height + Theme.space10

        PickerField {
            id: find

            objectName: "labelsField"
            x: Theme.space4
            y: Theme.space4
            width: parent.width - 2 * x
            placeholderText: "Find a label"
            Accessible.name: labels.name
            onTextEdited: {
                labels.browsing = length === 0
                mark.markedRow = 0
                labels.searched(find.text)
            }

            Keys.onPressed: (event) => {
                if (labels.boxes && event.key === Qt.Key_Space && event.modifiers === Qt.NoModifier && labels.browsing
                        && list.count > 0) {
                    labels.chosen(mark.markedRow)
                    event.accepted = true
                } else if (list.count > 0 && list.press(event)) {
                    labels.browsing = true
                }
            }
        }
    }

    Label {
        objectName: "labelsNone"
        visible: text.length > 0
        width: parent.width
        leftPadding: Theme.space10
        rightPadding: Theme.space10
        topPadding: Theme.space8
        bottomPadding: Theme.space8
        textStyle: Label.Md
        tone: Label.Muted
        text: labels.emptyText
        wrapMode: Text.Wrap
        onTextChanged: if (visible) Accessible.announce(labels.emptyText)
    }

    PickerList {
        id: list

        objectName: "labelsList"
        width: parent.width
        visible: count > 0
        picker: mark
        // Its length: the rows stay where they are when one of them changes.
        model: labels.rows.length
        maximumHeight: labels.maximumHeight
        onChosen: (row) => labels.chosen(row)
        Accessible.name: labels.name

        delegate: PickerRow {
            id: entry

            required property int index
            readonly property var one: labels.rows[index] ?? ({ name: "", depth: 0, label: false, colour: "", shown: false, marks: "", spokenName: "" })

            objectName: "label-" + index
            width: ListView.view.width
            text: one.name
            marks: one.marks
            indent: Math.min(one.depth * Theme.folderIndentStep, width / 2)
            marked: mark.markedRow === index
            spokenName: one.spokenName
            onActivated: {
                mark.markedRow = index
                labels.chosen(index)
            }

            leading: [
                CheckMark {
                    id: tick

                    objectName: "labelBox"
                    visible: labels.boxes
                    value: entry.one.shown ? CheckMark.On : CheckMark.Off
                    onSelection: entry.marked
                },
                CategoryDot {
                    x: labels.boxes ? tick.width + Theme.space10 : 0
                    anchors.verticalCenter: tick.verticalCenter
                    visible: entry.one.label
                    colour: entry.one.colour
                }
            ]

            Accessible.role: labels.boxes ? Accessible.CheckBox : Accessible.ListItem
            Accessible.checkable: labels.boxes
            Accessible.checked: labels.boxes && one.shown
        }
    }

    component AllButton: TextButton {
        // What it makes of every label that is listed.
        required property bool shows

        // There is nothing to do when all of them are so already.
        enabled: labels.rows.some(one => one.shown !== shows)
        onClicked: {
            // It is about to have nothing to do: the keys go to the field, not nowhere.
            if (visualFocus)
                find.forceActiveFocus(Qt.TabFocusReason)
            labels.allChosen(shows)
        }
    }

    MenuSeparator {
        visible: labels.boxes
        width: parent.width
    }

    Flow {
        visible: labels.boxes
        width: parent.width
        spacing: Theme.space4

        AllButton {
            objectName: "labelsShowAll"
            shows: true
            text: "Show all"
        }

        AllButton {
            objectName: "labelsHideAll"
            shows: false
            text: "Hide all"
        }
    }
}
