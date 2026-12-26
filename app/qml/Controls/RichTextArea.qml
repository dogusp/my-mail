pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Templates as T
import MyMail

// The text of a mail being written (DESIGN §3.2, ARCHITECTURE §9.7): formatted text, with a quote's
// bar and the frame of a chosen picture. It is the one place where text is not plain: what it shows
// is only what `load` was given by the core and what `Editor` put in, never a binding, and the
// clipboard reaches it through Rust alone (keys, middle click). `app/tests/qml.rs` keeps it so.
//
// Keys (DESIGN §4.2): Ctrl+B, I, U, Ctrl+Shift+8 or L (bulleted), 7 (numbered), 9 (quote), Ctrl+\
// (clear), Ctrl+K (link), Ctrl+Shift+V (paste as plain text), Menu or Shift+F10 (the menu: a picture's,
// or EditMenu). Tab leaves: nobody gets caught in it. Up in the first line and Down in the last one leave too.
T.TextArea {
    id: area

    required property string name
    property real minimumLineHeight: Theme.textLgLine
    // What is on at the cursor or in all of the selection.
    property list<string> formats: []
    // The text's colour: empty for the theme's, "mixed" for several.
    property string colour
    // Where the link around the cursor goes, and its place.
    property string link
    property list<int> linkRange: []
    // The chosen picture's position, -1 for none: the selection is exactly that picture.
    property int picture: -1
    property rect pictureRect
    property list<int> bars: []
    // Whether its words are checked (SpellingText).
    property bool spelling: false
    readonly property alias editMenu: choices

    readonly property bool bold: formats.includes("bold")
    readonly property bool italic: formats.includes("italic")
    readonly property bool underline: formats.includes("underline")
    readonly property bool bulleted: formats.includes("bulleted")
    readonly property bool numbered: formats.includes("numbered")
    readonly property bool quoted: formats.includes("quote")
    // The widest a picture can be shown.
    readonly property int pictureRoom: Math.max(Theme.iconEmpty, Math.floor(width - leftPadding - rightPadding))

    // The user changed the text.
    signal edited()
    signal linkRequested()
    signal linkOpened(string target)
    signal pictureMenuRequested()
    // The clipboard holds these for the draft to take.
    signal picturePasted()
    signal filesPasted()
    // Only the words of what was pasted came: the rest is too long to be taken.
    signal pastedInPart()
    signal leftUp()
    signal leftDown()

    // Whether `load` is putting text in, which is no edit; nor is what Qt does before there is any.
    property bool loading: true
    // The edit that was told last. Qt says `textChanged` also when the text is only laid out again.
    property int known: 0

    function load(html: string) {
        loading = true
        Editor.load(textDocument, html, minimumLineHeight, Theme.composeQuoteIndent)
        loading = false
        known = Editor.revision(textDocument)
        refresh()
    }

    function html(): string {
        return Editor.html(textDocument)
    }

    function toggle(what: string) {
        Editor.toggle(textDocument, selectionStart, selectionEnd, what)
        refresh()
    }

    function setColour(wanted: color) {
        Editor.setColour(textDocument, selectionStart, selectionEnd, wanted)
        refresh()
    }

    function clearFormat() {
        Editor.clearFormat(textDocument, selectionStart, selectionEnd)
        refresh()
    }

    function pasteFrom(primary: bool, plain: bool) {
        if (readOnly)
            return
        const what = Editor.paste(textDocument, selectionStart, selectionEnd, primary, plain)
        if (what === "picture")
            picturePasted()
        else if (what === "files")
            filesPasted()
        else if (what === "part")
            pastedInPart()
        refresh()
    }

    function copySelection() {
        if (selectionEnd > selectionStart)
            Editor.copy(textDocument, selectionStart, selectionEnd)
    }

    function cutSelection() {
        if (readOnly || selectionEnd <= selectionStart)
            return
        copySelection()
        remove(selectionStart, selectionEnd)
    }

    // The menu of what is at `at`, which opens at `place`.
    function openMenu(at: int, place: point, keyboard: bool) {
        const paragraph = spelling ? Spelling.paragraph(textDocument, at) : ""
        const misspelt = spelling ? Spelling.wrongAt(textDocument, at) : []
        const start = spelling ? Spelling.paragraphStart(textDocument, at) : 0
        choices.start = misspelt.length > 0 ? misspelt[0] : 0
        choices.end = misspelt.length > 0 ? misspelt[1] : 0
        choices.selected = selectionEnd > selectionStart
        choices.editable = !readOnly
        choices.pasteable = Editor.canPaste(false)
        choices.pasteableWords = Editor.canPaste(true)
        choices.everything = selectionEnd - selectionStart === length
        choices.openAt(place, keyboard, Spelling.wordAt(paragraph, (misspelt.length > 0 ? misspelt[0] : at) - start),
                       misspelt.length > 0, paragraph)
    }

    function insertPicture(pictureName: string) {
        Editor.insertPicture(textDocument, cursorPosition, pictureName, pictureRoom)
        refresh()
    }

    function choosePicture(at: int) {
        select(at, at + 1)
        refresh()
    }

    function resizePicture(to: int) {
        const at = picture
        if (at < 0)
            return
        Editor.setPictureWidth(textDocument, at, Math.min(to, pictureRoom))
        choosePicture(at)
    }

    // Reads what the bar and the panels show; once per change, however many signals it sends.
    function refresh() {
        const start = selectionStart
        const end = selectionEnd
        formats = Editor.states(textDocument, start, end)
        colour = Editor.colour(textDocument, start, end)
        linkRange = Array.from(Editor.linkRange(textDocument, cursorPosition))
        link = linkRange.length > 0 ? Editor.linkAt(textDocument, cursorPosition) : ""
        const chosen = end - start === 1 && Editor.pictureAt(textDocument, start) === start
        picture = chosen ? start : -1
        if (chosen) {
            const size = Editor.pictureSize(textDocument, start)
            const before = positionToRectangle(start)
            pictureRect = Qt.rect(Math.min(before.x, positionToRectangle(start + 1).x), before.y, size[0], size[1])
        }
        bars = Editor.quoteBars(textDocument)
    }

    // The keys that are the editor's while it has the focus, also where the window has another use
    // for them (Ctrl+B hides the folders); what each does.
    function keyAction(event: var): var {
        // Text that can only be read: selecting, copying and going on are all there is.
        if (readOnly && !event.matches(StandardKey.Copy)
                && ![Qt.Key_Tab, Qt.Key_Backtab, Qt.Key_Menu, Qt.Key_F10].includes(event.key) && !OwnKeys.opensMenu(event))
            return null
        if (OwnKeys.opensMenu(event))
            return () => menuHere()
        if (OwnKeys.pastesPlain(event))
            return () => pasteFrom(false, true)
        if (event.matches(StandardKey.Paste))
            return () => pasteFrom(false, false)
        if (event.matches(StandardKey.Copy))
            return () => copySelection()
        if (event.matches(StandardKey.Cut))
            return () => cutSelection()
        if (event.matches(StandardKey.Redo))
            return () => redo()
        const ctrl = event.modifiers === Qt.ControlModifier
        const both = event.modifiers === (Qt.ControlModifier | Qt.ShiftModifier)
        switch (event.key) {
        case Qt.Key_B: return ctrl ? () => toggle("bold") : null
        case Qt.Key_I: return ctrl ? () => toggle("italic") : null
        case Qt.Key_U: return ctrl ? () => toggle("underline") : null
        case Qt.Key_K: return ctrl ? () => linkRequested() : null
        case Qt.Key_L: return both ? () => toggle("bulleted") : null
        case Qt.Key_V: return both ? () => pasteFrom(false, true) : null
        case Qt.Key_Y: return ctrl ? () => redo() : null
        // Nothing here, and not the window's (a flag) either.
        case Qt.Key_Insert: return event.modifiers === Qt.NoModifier ? () => {} : null
        case Qt.Key_Tab:
        case Qt.Key_Backtab:
            if (event.modifiers & Qt.ControlModifier)
                return null
            return () => nextItemInFocusChain(event.key === Qt.Key_Tab && !(event.modifiers & Qt.ShiftModifier))
                             .forceActiveFocus(event.key === Qt.Key_Tab ? Qt.TabFocusReason : Qt.BacktabFocusReason)
        case Qt.Key_Menu:
        case Qt.Key_F10:
            if (event.key === Qt.Key_F10 && event.modifiers !== Qt.ShiftModifier)
                return null
            return () => menuHere()
        }
        return null
    }

    // The menu of what the cursor is at, by the keyboard.
    function menuHere() {
        const at = Editor.pictureAt(textDocument, picture >= 0 ? picture : cursorPosition)
        if (at >= 0) {
            choosePicture(at)
            pictureMenuRequested()
            return
        }
        const cursor = cursorRectangle
        openMenu(cursorPosition, Qt.point(cursor.x, cursor.y + cursor.height + Theme.space4), true)
    }

    implicitWidth: contentWidth + leftPadding + rightPadding
    implicitHeight: Math.max(contentHeight, minimumLineHeight) + topPadding + bottomPadding
    padding: 0
    textFormat: TextEdit.RichText
    wrapMode: TextEdit.Wrap
    selectByMouse: true
    persistentSelection: true
    font.family: Theme.fontFamily
    font.pixelSize: Theme.textLg
    color: Theme.text
    selectionColor: Theme.textMarked
    selectedTextColor: Theme.textMarkedOn

    onCursorPositionChanged: {
        Editor.cursorMoved(textDocument, cursorPosition)
        Qt.callLater(refresh)
    }
    onSelectedTextChanged: Qt.callLater(refresh)
    onContentHeightChanged: Qt.callLater(refresh)
    onWidthChanged: Qt.callLater(refresh)
    onTextChanged: {
        const revision = Editor.revision(textDocument)
        if (!loading && revision !== known) {
            known = revision
            edited()
            checkedWords.edited()
        } else {
            checkedWords.check()
        }
        Qt.callLater(refresh)
    }

    // The look follows the theme without touching the text.
    readonly property color linkInk: Theme.link
    readonly property color markInk: Theme.warning
    readonly property list<color> shownInks: Theme.inksShown()
    onLinkInkChanged: takeLook()
    onMarkInkChanged: takeLook()
    onShownInksChanged: takeLook()
    Component.onCompleted: takeLook()

    function takeLook() {
        Editor.look(textDocument, linkInk, markInk, Theme.inks(), shownInks)
    }

    // Points at words ("attached", without a file); none at none. The mark moves with the text and goes
    // when the words change.
    function mark(words: string) {
        Editor.mark(textDocument, words)
    }

    Keys.onShortcutOverride: (event) => event.accepted = keyAction(event) !== null
    Keys.onPressed: (event) => {
        const action = keyAction(event)
        if (action) {
            action()
            event.accepted = true
            return
        }
        event.accepted = false
        // A character that is to look other than the one before it. An input method's text has no key:
        // `Editor` gives it its format when it is there.
        if (selectionStart === selectionEnd && event.text.length > 0 && event.text >= " " && event.text !== "\u007f"
                && !(event.modifiers & (Qt.ControlModifier | Qt.AltModifier | Qt.MetaModifier))
                && Editor.typeText(textDocument, cursorPosition, event.text)) {
            event.accepted = true
            return
        }
        if (event.modifiers & ~Qt.KeypadModifier)
            return
        const line = positionToRectangle(cursorPosition)
        if ((event.key === Qt.Key_Return || event.key === Qt.Key_Enter) && selectionStart === selectionEnd) {
            event.accepted = Editor.endEmptyLine(textDocument, cursorPosition)
            if (event.accepted)
                refresh()
        } else if (event.key === Qt.Key_Up && line.y <= positionToRectangle(0).y) {
            leftUp()
        } else if (event.key === Qt.Key_Down && line.y >= positionToRectangle(length).y) {
            leftDown()
        }
    }

    // On any keyboard layout, wherever these signs are.
    Shortcut {
        sequence: "Ctrl+Shift+8"
        enabled: area.activeFocus
        onActivated: area.toggle("bulleted")
    }
    Shortcut {
        sequence: "Ctrl+Shift+7"
        enabled: area.activeFocus
        onActivated: area.toggle("numbered")
    }
    Shortcut {
        sequence: "Ctrl+Shift+9"
        enabled: area.activeFocus
        onActivated: area.toggle("quote")
    }
    Shortcut {
        sequence: "Ctrl+\\"
        enabled: area.activeFocus
        onActivated: area.clearFormat()
    }

    // What the text itself must not see: a middle click pastes the primary selection, as text fields
    // do on Linux, but through Rust; Ctrl+click opens a link; a click on a picture chooses it.
    MouseArea {
        id: pointer

        objectName: "editorPointer"
        anchors.fill: parent
        acceptedButtons: Qt.LeftButton | Qt.MiddleButton | Qt.RightButton
        cursorShape: Qt.IBeamCursor

        function pictureUnder(x: real, y: real): int {
            const near = area.positionAt(x, y)
            for (const at of [near - 1, near]) {
                if (at < 0 || Editor.pictureAt(area.textDocument, at) !== at)
                    continue
                const size = Editor.pictureSize(area.textDocument, at)
                const place = area.positionToRectangle(at)
                const left = Math.min(place.x, area.positionToRectangle(at + 1).x)
                if (x >= left && x < left + size[0] && y >= place.y && y < place.y + size[1])
                    return at
            }
            return -1
        }

        onPressed: (mouse) => {
            const link = area.linkAt(mouse.x, mouse.y)
            const at = pictureUnder(mouse.x, mouse.y)
            if (mouse.button === Qt.LeftButton && (mouse.modifiers & Qt.ControlModifier) && link.length > 0) {
                // It may have come with what is quoted, and its words can name another place. So the first press shows where it leads, in the
                // bar under it, and only then it opens.
                const isShown = area.activeFocus && area.link === link && area.selectedText.length === 0
                if (isShown) {
                    area.linkOpened(link)
                } else {
                    area.forceActiveFocus(Qt.MouseFocusReason)
                    area.cursorPosition = area.positionAt(mouse.x, mouse.y)
                    area.refresh()
                }
            } else if (at >= 0 && mouse.button !== Qt.MiddleButton) {
                area.forceActiveFocus(Qt.MouseFocusReason)
                area.choosePicture(at)
                if (mouse.button === Qt.RightButton)
                    area.pictureMenuRequested()
            } else if (mouse.button === Qt.MiddleButton) {
                area.forceActiveFocus(Qt.MouseFocusReason)
                area.cursorPosition = area.positionAt(mouse.x, mouse.y)
                area.pasteFrom(true, false)
            } else if (mouse.button === Qt.RightButton) {
                const place = area.positionAt(mouse.x, mouse.y)
                area.forceActiveFocus(Qt.MouseFocusReason)
                // What is selected stays so when the click is in it.
                if (area.selectionStart === area.selectionEnd || place < area.selectionStart || place > area.selectionEnd)
                    area.cursorPosition = place
                area.openMenu(place, Qt.point(mouse.x, mouse.y), false)
            } else {
                mouse.accepted = false
            }
        }
    }

    // The lines under misspelt words.
    Loader {
        id: checkedWords

        function edited() {
            const checked = item as SpellingText
            if (checked)
                checked.edited()
        }

        function check() {
            const checked = item as SpellingText
            if (checked)
                checked.check()
        }

        anchors.fill: parent
        active: area.spelling
        sourceComponent: SpellingText {
            target: area
        }
    }

    EditMenu {
        id: choices

        // Where the misspelt word is.
        property int start: 0
        property int end: 0

        objectName: "editMenu"
        formatted: true
        onCutRequested: area.cutSelection()
        onCopyRequested: area.copySelection()
        onPasteRequested: (plain) => area.pasteFrom(false, plain)
        onSelectAllRequested: area.selectAll()
        onReplaceRequested: (by) => {
            Spelling.replace(area.textDocument, start, end, by)
            area.cursorPosition = start + by.length
        }
    }

    // A quote's bars, one for each level.
    Repeater {
        model: Math.floor(area.bars.length / 3)

        delegate: Item {
            id: quotedPart

            required property int index
            readonly property int level: area.bars[index * 3 + 2] ?? 0

            x: area.leftPadding
            y: area.topPadding + (area.bars[index * 3] ?? 0)
            height: area.bars[index * 3 + 1] ?? 0

            Repeater {
                model: quotedPart.level

                delegate: Rectangle {
                    required property int index

                    objectName: "quoteBar"
                    x: index * Theme.composeQuoteIndent
                    width: Theme.quoteBarWidth
                    height: quotedPart.height
                    color: Theme.borderStrong
                }
            }
        }
    }

    // The chosen picture: its frame, and corners that resize it.
    Rectangle {
        id: frame

        objectName: "pictureFrame"
        visible: area.picture >= 0
        // While a corner is dragged the frame shows the size it will get.
        property int dragged: 0
        readonly property real ratio: area.pictureRect.width > 0 ? area.pictureRect.height / area.pictureRect.width : 1
        readonly property int shownWidth: dragged > 0 ? dragged : area.pictureRect.width

        x: area.pictureRect.x - border.width
        y: area.pictureRect.y - border.width
        width: shownWidth + 2 * border.width
        height: Math.round(shownWidth * ratio) + 2 * border.width
        color: Theme.none
        border.width: Theme.pictureOutline
        border.color: Theme.accent

        Repeater {
            model: 4

            delegate: Rectangle {
                id: corner

                required property int index
                readonly property bool atRight: index % 2 === 1
                readonly property bool atBottom: index > 1

                objectName: "pictureCorner" + index
                width: Theme.pictureHandle + 2 * Theme.pictureOutline
                height: width
                x: (atRight ? frame.width : 0) - width / 2
                y: (atBottom ? frame.height : 0) - height / 2
                radius: Theme.radiusProgress
                color: Theme.window
                border.width: Theme.pictureOutline
                border.color: Theme.accent

                MouseArea {
                    anchors.centerIn: parent
                    width: Theme.space24
                    height: Theme.space24
                    preventStealing: true
                    cursorShape: corner.atRight === corner.atBottom ? Qt.SizeFDiagCursor : Qt.SizeBDiagCursor

                    property real from: 0
                    property int start: 0

                    onPressed: (mouse) => {
                        from = mapToItem(area, mouse.x, 0).x
                        start = area.pictureRect.width
                    }
                    onPositionChanged: (mouse) => {
                        const moved = mapToItem(area, mouse.x, 0).x - from
                        frame.dragged = Math.max(Theme.icon, Math.min(area.pictureRoom,
                                                                      start + (corner.atRight ? moved : -moved)))
                    }
                    onReleased: {
                        if (frame.dragged > 0)
                            area.resizePicture(frame.dragged)
                        frame.dragged = 0
                    }
                    onCanceled: frame.dragged = 0
                }
            }
        }
    }

    Accessible.role: Accessible.EditableText
    Accessible.name: name
    Accessible.multiLine: true
}
