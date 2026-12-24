import QtQuick
import QtQuick.Templates as T
import MyMail

// What a one-line field of plain text has besides its words (DESIGN §3.2): the menu of the right button,
// `Menu` and `Shift+F10`, and, with `spelling`, the lines under misspelt words. It is put into the field:
//
//     T.TextField { id: name; FieldMenu { target: name } }
//
// Opening the menu takes the keyboard for a moment. A field that does something when it is left asks
// `taken` first.
Item {
    id: root

    required property T.TextField target
    property bool spelling: false
    readonly property alias menu: choices
    readonly property bool taken: choices.taken
    readonly property alias lines: waves.lines

    // What was checked last, and the start and length of each wrong word in it. (`Array.from` below: Qt
    // 6.12 makes [0] of an empty list a function returns.)
    property string known
    property list<int> wrong: []
    property int ticket: 0
    property string asked
    property int typing: -1
    property bool touched: false

    function openMenu(at: int, place: point, keyboard: bool) {
        const paragraph = target.text
        const misspelt = Spelling.misspeltAt(wrong, at)
        const start = misspelt.length > 0 ? misspelt[0] : 0
        const end = misspelt.length > 0 ? misspelt[1] : 0
        choices.start = start
        choices.end = end
        choices.selected = target.selectedText.length > 0
        choices.editable = !target.readOnly
        choices.pasteable = target.canPaste
        choices.everything = target.selectedText.length === target.length
        choices.openAt(place, keyboard, spelling ? Spelling.wordAt(paragraph, end > start ? start : at) : "",
                       end > start, paragraph)
    }

    // The user did it, which Qt says of keys and only of some of these.
    function change(how: var) {
        const before = target.text
        let told = false
        const hear = () => { told = true }
        target.textEdited.connect(hear)
        how()
        target.textEdited.disconnect(hear)
        if (!told && target.text !== before)
            target.textEdited()
    }

    function check() {
        if (!spelling || ticket > 0)
            return
        asked = target.text
        ticket = Spelling.checkLine(asked)
        if (ticket === 0)
            wrong = []
        draw()
    }

    function draw() {
        if (!spelling)
            return
        if (target.text !== known) {
            wrong = Array.from(Spelling.moved(wrong, known, target.text))
            known = target.text
        }
        if (touched)
            typing = target.cursorPosition
        else if (target.cursorPosition !== typing)
            typing = -1
        touched = false
        const lines = []
        const shown = Spelling.written(wrong, typing)
        for (let at = 0; at + 1 < shown.length; at += 2) {
            const from = target.positionToRectangle(shown[at])
            const to = target.positionToRectangle(shown[at] + shown[at + 1])
            lines.push(Math.min(from.x, to.x), from.y + metrics.ascent + Theme.space2, Math.abs(to.x - from.x))
        }
        waves.lines = lines
    }

    anchors.fill: parent
    clip: true
    Component.onCompleted: {
        target.Keys.forwardTo = [root]
        check()
    }

    Keys.onPressed: (event) => {
        const wanted = event.key === Qt.Key_Menu && event.modifiers === Qt.NoModifier
            || event.key === Qt.Key_F10 && event.modifiers === Qt.ShiftModifier || OwnKeys.opensMenu(event)
        event.accepted = wanted
        if (!wanted)
            return
        const cursor = target.cursorRectangle
        openMenu(target.cursorPosition, Qt.point(cursor.x, cursor.y + cursor.height + Theme.space4), true)
    }

    FontMetrics {
        id: metrics

        font: root.target.font
    }

    Timer {
        id: pause

        interval: Theme.searchDebounce
        onTriggered: root.check()
    }

    Connections {
        target: root.target
        enabled: root.spelling

        function onTextChanged() {
            root.touched = root.target.activeFocus
            pause.restart()
            Qt.callLater(root.draw)
        }
        function onCursorRectangleChanged() {
            Qt.callLater(root.draw)
        }
        function onWidthChanged() {
            Qt.callLater(root.draw)
        }
    }

    Connections {
        target: Spelling
        enabled: root.spelling

        function onChecked(ticket: int) {
            if (ticket !== root.ticket)
                return
            root.ticket = 0
            root.known = root.asked
            root.wrong = Array.from(Spelling.wrongWords(ticket))
            root.draw()
            if (root.target.text !== root.asked)
                root.check()
        }

        function onOutdated() {
            root.check()
        }
    }

    SpellingWaves {
        id: waves

        objectName: "spellingWaves"
    }

    MouseArea {
        objectName: "fieldPointer"
        anchors.fill: parent
        acceptedButtons: Qt.RightButton
        cursorShape: Qt.IBeamCursor
        onPressed: (mouse) => {
            const at = root.target.positionAt(mouse.x, mouse.y, TextInput.CursorBetweenCharacters)
            root.target.forceActiveFocus(Qt.MouseFocusReason)
            // What is selected stays so when the click is in it.
            if (root.target.selectedText.length === 0 || at < root.target.selectionStart || at > root.target.selectionEnd)
                root.target.cursorPosition = at
            root.openMenu(at, Qt.point(mouse.x, mouse.y), false)
        }
    }

    EditMenu {
        id: choices

        property int start: 0
        property int end: 0

        objectName: "fieldMenu"
        onCutRequested: root.change(() => root.target.cut())
        onCopyRequested: root.target.copy()
        onPasteRequested: root.change(() => root.target.paste())
        onSelectAllRequested: root.target.selectAll()
        onReplaceRequested: (by) => root.change(() => {
            root.target.remove(start, end)
            root.target.insert(start, by)
            root.target.cursorPosition = start + by.length
        })
    }
}
