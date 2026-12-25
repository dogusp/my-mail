pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The folders of a file or of an account with their check boxes and numbers, and its calendars and contacts below them (DESIGN §3.43). The list is one stop: `Up`, `Down`, `Home` and `End` go through it,
// `Space` and `Enter` check, typing goes to a folder. The core decides what a check takes along (`MailFiles.want`).
ListView {
    id: list

    required property var files
    property string typed

    objectName: "filesFolders"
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
        if (plain && event.key === Qt.Key_Up) {
            go(currentIndex - 1)
        } else if (plain && event.key === Qt.Key_Down) {
            go(currentIndex + 1)
        } else if (plain && event.key === Qt.Key_Home) {
            go(0)
        } else if (plain && event.key === Qt.Key_End) {
            go(count - 1)
        } else if (plain && (event.key === Qt.Key_Space || event.key === Qt.Key_Return || event.key === Qt.Key_Enter)) {
            files.want(currentIndex)
        } else if (letter) {
            typed += event.text
            rest.restart()
            // A second letter goes on with the one that is there.
            go((model as MailFilesList).find(typed, typed.length > 1 ? currentIndex - 1 : currentIndex))
        } else {
            return
        }
        event.accepted = true
    }

    delegate: Item {
        id: row

        required property int index
        required property string name
        required property string note
        required property string sign
        required property string spoken
        required property int indent
        required property int value

        objectName: "filesFolder" + index
        width: ListView.view.width
        implicitHeight: Theme.control
        focus: ListView.isCurrentItem

        Rectangle {
            anchors.fill: parent
            radius: Theme.radiusControl
            color: hover.hovered ? Theme.hover : Theme.none
        }

        CheckMark {
            id: mark

            x: Theme.space8 + Math.min(row.indent * Theme.folderIndentStep, Math.round(row.width / 3))
            anchors.verticalCenter: parent.verticalCenter
            value: row.value === 2 ? CheckMark.On : row.value === 1 ? CheckMark.Some : CheckMark.Off
        }
        Icon {
            id: sign

            anchors.left: mark.right
            anchors.leftMargin: Theme.space10
            anchors.verticalCenter: parent.verticalCenter
            glyph: row.sign
            color: Theme.muted
        }
        AnyScriptLabel {
            anchors.left: sign.right
            anchors.leftMargin: Theme.space10
            anchors.right: count.left
            anchors.rightMargin: Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            horizontalAlignment: Text.AlignLeft
            textStyle: Label.Base
            elide: Text.ElideRight
            text: row.name
            Accessible.ignored: true
        }
        Label {
            id: count

            anchors.right: parent.right
            anchors.rightMargin: Theme.space12
            anchors.verticalCenter: parent.verticalCenter
            textStyle: Label.Note
            tone: Label.Muted
            text: row.note
            Accessible.ignored: true
        }

        FocusRing {
            shown: row.activeFocus
            inside: true
            targetRadius: Theme.radiusControl
        }
        HoverHandler {
            id: hover
        }
        TapHandler {
            onTapped: {
                list.currentIndex = row.index
                row.forceActiveFocus(Qt.MouseFocusReason)
                list.files.want(row.index)
            }
        }

        Accessible.role: Accessible.CheckBox
        Accessible.name: spoken
        Accessible.checkable: true
        Accessible.checked: value === 2
        Accessible.checkStateMixed: value === 1
        Accessible.focusable: true
        Accessible.onToggleAction: list.files.want(index)
        Accessible.onPressAction: list.files.want(index)
    }

    Accessible.role: Accessible.List
    Accessible.name: "Folders"
}
