import QtQuick
import QtQuick.Templates as T
import MyMail

// A name being typed in its own row, a folder's or a calendar's (DESIGN §3.12): the field stands over the name, 6 px
// before it, with the focus ring; for a new folder its text is ready to be typed over. Enter, or
// going elsewhere, keeps the name; Esc does not. A name the mailbox cannot have (`problem`, from
// the core) turns the field `negative`, is said under it, and the field stays open.
FocusScope {
    id: rename

    property string initialText
    property string problem
    // Where the folder's name starts in the row.
    property real nameStart: Theme.folderIndent
    property bool settled: false
    // What it stands on is not one plain ground: the problem has its own then.
    property bool grounded: false
    property string fieldName: "Folder name"
    property real fieldHeight: Theme.folderRowHeight

    signal accepted(string name)
    signal cancelled()

    readonly property bool invalid: problem.length > 0
    readonly property alias input: nameInput

    function start() {
        settled = false
        nameInput.text = initialText
        nameInput.forceActiveFocus(Qt.ShortcutFocusReason)
        nameInput.selectAll()
    }

    function finish(keep: bool) {
        if (settled)
            return
        settled = true
        if (keep)
            accepted(nameInput.text)
        else
            cancelled()
    }

    implicitHeight: nameInput.height + (invalid ? message.height + Theme.space8 : 0)

    // The core refused the name: the field is open again.
    onProblemChanged: {
        if (problem.length === 0)
            return
        settled = false
        message.Accessible.announce(problem, Accessible.Assertive)
        nameInput.forceActiveFocus(Qt.ShortcutFocusReason)
    }

    // A list takes the focus from its rows for a moment while others come in: only when it stays
    // away did the user go. A timer, because it ends with the field.
    Timer {
        id: away

        interval: 0
        onTriggered: {
            if (!nameInput.activeFocus)
                rename.finish(!rename.invalid)
        }
    }

    T.TextField {
        id: nameInput

        objectName: "renameInput"
        x: rename.nameStart - Theme.space6
        width: rename.width - x
        implicitHeight: rename.fieldHeight
        focus: true
        leftPadding: Theme.space6
        rightPadding: Theme.space6
        topPadding: 0
        bottomPadding: 0
        verticalAlignment: TextInput.AlignVCenter
        selectByMouse: true
        font.family: Theme.fontFamily
        font.pixelSize: Theme.textBase
        color: Theme.text
        selectionColor: Theme.textMarked
        selectedTextColor: Theme.textMarkedOn

        background: Rectangle {
            radius: Theme.radiusControl
            color: Theme.pane
            border.width: Theme.focusRingWidth
            border.color: rename.invalid ? Theme.negative : Theme.focusRing
        }

        // A text field lets Enter through when it has done with it, and the folder would open.
        Keys.onReturnPressed: rename.finish(true)
        Keys.onEnterPressed: rename.finish(true)
        Keys.onEscapePressed: (event) => {
            rename.finish(false)
            event.accepted = true
        }
        // A click elsewhere keeps what was typed, as in file managers; a name that was refused is
        // given up. Another window coming to the front changes nothing.
        onActiveFocusChanged: {
            if (!activeFocus && !nameMenu.taken && focusReason !== Qt.ActiveWindowFocusReason && Window.active)
                away.start()
        }

        FieldMenu {
            id: nameMenu

            target: nameInput
        }

        Accessible.role: Accessible.EditableText
        Accessible.name: rename.fieldName
        Accessible.description: rename.problem
    }

    Item {
        id: message

        objectName: "renameProblem"
        visible: rename.invalid
        x: nameInput.x
        y: nameInput.height + Theme.space6
        width: nameInput.width
        height: words.implicitHeight

        Rectangle {
            visible: rename.grounded
            anchors.fill: parent
            anchors.margins: -Theme.space4
            radius: Theme.radiusSmall
            color: Theme.raised
            border.width: Theme.borderWidth
            border.color: Theme.borderStrong
        }

        Icon {
            glyph: "error"
            size: Theme.iconInline
            y: Math.round((Theme.textSmLine - height) / 2)
            color: Theme.negative
        }

        Label {
            id: words

            objectName: "renameProblemText"
            x: Theme.iconInline + Theme.space6
            width: parent.width - x
            textStyle: Label.Sm
            tone: Label.Negative
            text: rename.problem
            wrapMode: Text.Wrap
        }
    }
}
