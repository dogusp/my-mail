pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// What Gmail's labels mean (DESIGN §3.43): a row for each, with its meaning at the right, below the words where there is no room. The list is
// one stop: `Up` and `Down` go through it, `Enter`, `Space` or `Alt+Down` open the menu, typing goes to a label.
ListView {
    id: list

    required property var files
    property string typed

    objectName: "filesLabels"
    clip: true
    activeFocusOnTab: true
    keyNavigationEnabled: false
    boundsBehavior: Flickable.StopAtBounds
    acceptedButtons: Qt.NoButton
    interactive: contentHeight > height
    highlightMoveDuration: 0
    // No rows made ahead: a list that gets shorter than the row being made next has Qt look for a row that is gone.
    cacheBuffer: 0
    currentIndex: 0
    T.ScrollBar.vertical: ScrollBar {}

    function go(row: int) {
        if (row < 0 || row >= count)
            return
        currentIndex = row
        positionViewAtIndex(row, ListView.Contain)
    }

    Timer {
        id: rest

        interval: Theme.typeAheadRest
        onTriggered: list.typed = ""
    }

    Keys.onPressed: (event) => {
        const plain = event.modifiers === Qt.NoModifier || event.modifiers === Qt.KeypadModifier
        const letter = event.text.length === 1 && event.text > " " && !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))
        const opens = plain && (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter)
            || event.modifiers === Qt.AltModifier && event.key === Qt.Key_Down
        if (opens) {
            (currentItem as LabelRow)?.openMenu()
        } else if (plain && event.key === Qt.Key_Up) {
            go(currentIndex - 1)
        } else if (plain && event.key === Qt.Key_Down) {
            go(currentIndex + 1)
        } else if (plain && event.key === Qt.Key_Home) {
            go(0)
        } else if (plain && event.key === Qt.Key_End) {
            go(count - 1)
        } else if (letter) {
            typed += event.text
            rest.restart()
            go((model as MailFilesList).find(typed, typed.length > 1 ? currentIndex - 1 : currentIndex))
        } else {
            return
        }
        event.accepted = true
    }

    delegate: LabelRow {}

    component LabelRow: Item {
        id: row

        required property int index
        required property string name
        required property string note
        required property string spoken
        required property int value
        required property string current
        required property var choices

        readonly property bool stacked: width < Theme.scaled(Theme.labelBesideLeast)

        function openMenu() {
            meaning.openMenu()
        }

        objectName: "filesLabel" + index
        width: ListView.view.width
        implicitHeight: (stacked ? words.height + Theme.space6 + meaning.height : Math.max(words.height, meaning.height))
                        + 2 * Theme.space8 + Theme.borderWidth
        focus: ListView.isCurrentItem

        Rectangle {
            visible: row.index > 0
            width: parent.width
            height: Theme.borderWidth
            color: Theme.border
        }

        Column {
            id: words

            x: Theme.space8
            y: row.stacked ? Theme.space8 : Math.round((row.height - height) / 2)
            width: (row.stacked ? row.width : meaning.x - Theme.space12) - x

            AnyScriptLabel {
                id: title

                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Base
                weight: Theme.weightMedium
                elide: Text.ElideRight
                text: row.name
                Accessible.ignored: true

                HoverHandler {
                    id: titleHover
                }
                ToolTip {
                    visible: (titleHover.hovered || row.ListView.isCurrentItem && list.activeFocus) && title.truncated
                    text: row.name
                }
            }
            Label {
                width: parent.width
                horizontalAlignment: Text.AlignLeft
                textStyle: Label.Sm
                tone: Label.Muted
                wrapMode: Text.Wrap
                text: row.note
                Accessible.ignored: true
            }
        }

        DropDown {
            id: meaning

            objectName: "filesMeaning" + row.index
            x: row.stacked ? Theme.space8 : row.width - width - Theme.space8
            y: row.stacked ? words.y + words.height + Theme.space6 : Math.round((row.height - height) / 2)
            // The row has the keys.
            focusPolicy: Qt.NoFocus
            small: true
            menuLeft: row.stacked
            name: row.name
            choices: Array.from(row.choices)
            currentIndex: row.value
            // Without "(my-mail's guess)", which the menu says.
            text: row.current
            onChosen: (choice) => list.files.mean(row.index, choice)
            Accessible.ignored: true
        }

        TapHandler {
            onTapped: {
                list.currentIndex = row.index
                row.forceActiveFocus(Qt.MouseFocusReason)
            }
        }
        FocusRing {
            shown: row.activeFocus
            inside: true
            targetRadius: Theme.radiusControl
        }

        Accessible.role: Accessible.ComboBox
        Accessible.name: spoken
        Accessible.focusable: true
        Accessible.onPressAction: row.openMenu()
    }

    Accessible.role: Accessible.List
    Accessible.name: files.title
}
