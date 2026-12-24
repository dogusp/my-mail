import QtQuick
import QtQuick.Templates as T
import QtTest
import MyMail

// Run by editor.rs in the application's engine: the real `Editor` changes a real text. Every check that
// fails is printed, and any makes the exit code 2.
Window {
    id: root

    width: 640
    height: 480
    visible: true

    property int failed: 0
    property int edits: 0

    function check(name: string, holds: bool) {
        if (!holds) {
            console.warn("FAILED " + name)
            failed += 1
        }
    }

    function equal(name: string, actual: var, expected: var) {
        if (JSON.stringify(actual) !== JSON.stringify(expected)) {
            console.warn("FAILED " + name + ": " + JSON.stringify(actual) + ", not " + JSON.stringify(expected))
            failed += 1
        }
    }

    function states(from: int, to: int): string {
        return Array.from(Editor.states(area.textDocument, from, to)).join(" ")
    }

    function words(): string {
        return area.getText(0, area.length).replace(/\u2029/g, "\n")
    }

    // The text around `at` as the user would hear of it.
    function load(html: string) {
        area.load(html)
        area.deselect()
        area.cursorPosition = 0
    }

    // Presses the keys of `text`, one after the other.
    function type(text: string) {
        for (const key of text) {
            if (key === "\r")
                keys.keyClick(Qt.Key_Return, Qt.NoModifier, -1)
            else
                keys.keyClickChar(key, key === key.toLowerCase() ? Qt.NoModifier : Qt.ShiftModifier, -1)
        }
    }

    function formats() {
        load("<p>one two three</p>")
        equal("nothing is on", states(0, 3), "")
        area.select(0, 3)
        area.toggle("bold")
        equal("bold", states(0, 3), "bold")
        equal("only there", states(3, 7), "")
        equal("not all of it", states(0, 7), "")
        area.select(0, 7)
        area.toggle("bold")
        equal("what is partly bold becomes bold", states(0, 7), "bold")
        area.toggle("italic")
        area.toggle("underline")
        equal("several", states(0, 7), "bold italic underline")
        area.toggle("bold")
        equal("and off", states(0, 7), "italic underline")
        area.undo()
        area.undo()
        equal("undo takes one step back at a time", states(0, 7), "bold italic")
        area.redo()
        equal("redo", states(0, 7), "bold italic underline")
        // (Undo and redo leave nothing selected.)
        area.select(0, 7)
        area.clearFormat()
        equal("cleared", states(0, 7), "")
        equal("the words are the same", words(), "one two three")

        area.setColour("#c7162b")
        equal("a colour", Editor.colour(area.textDocument, 0, 7), "#c7162b")
        equal("two colours", Editor.colour(area.textDocument, 0, 9), "mixed")
        area.setColour("transparent")
        equal("none", Editor.colour(area.textDocument, 0, 7), "")
    }

    // The theme and the accent change under a text, and a word of it is marked: it is the same text, with the same
    // steps back and forth, and nobody is told of an edit.
    function repaints() {
        const looks = {
            "the theme": () => Editor.look(area.textDocument, "#7ab8ff", Theme.warning, [Theme.inkGrey], ["#939aa5"]),
            "the accent": () => Editor.look(area.textDocument, "#c7162b", Theme.warning, [], []),
            "a mark": () => Editor.mark(area.textDocument, "two"),
            "no mark": () => Editor.mark(area.textDocument, ""),
            "our own look": () => area.takeLook()
        }
        for (const [name, repaint] of Object.entries(looks)) {
            load("<p>one two <a href=\"https://example.com/\">three</a></p>")
            const loaded = Editor.revision(area.textDocument)
            const before = edits
            repaint()
            test.wait(20)
            equal(name + " is no edit", edits, before)
            equal(name + " is no revision", Editor.revision(area.textDocument), loaded)
            check(name + " can not be undone", !area.canUndo && !area.canRedo)

            // Between the steps of somebody who writes.
            area.cursorPosition = area.length
            type("ab")
            area.undo()
            const undone = words()
            const html = area.html()
            const told = edits
            const revision = Editor.revision(area.textDocument)
            check(name + ": a redo is there", area.canRedo)
            repaint()
            equal(name + " tells nothing while it is written", edits, told)
            equal(name + " leaves the revision", Editor.revision(area.textDocument), revision)
            equal(name + " leaves the words", words(), undone)
            equal(name + " leaves the formats", area.html(), html)
            check(name + " leaves the redo", area.canRedo)
            area.redo()
            equal(name + ": and it works", words(), "one two threeab")
            check(name + ": an edit after it is told", edits > told)

            // Bold was chosen for what comes next: that is not what stands behind the cursor.
            load("<p>one two</p>")
            area.cursorPosition = 3
            area.toggle("bold")
            repaint()
            equal(name + " makes nothing bold", states(4, 7), "")
            type("x")
            equal(name + " leaves what was chosen", states(3, 4), "bold")
        }

        // A marked word stays marked through another theme.
        load("<p>one two</p>")
        Editor.mark(area.textDocument, "two")
        area.takeLook()
        area.cursorPosition = 0
        type("x")
        test.wait(50)
        check("the mark is still there", pixelsOf(Theme.warning) > 5)
        Editor.mark(area.textDocument, "")
        test.wait(50)
        equal("and goes when it is taken away", pixelsOf(Theme.warning), 0)
    }

    function pixelsOf(colour: color): int {
        const image = test.grabImage(area)
        let found = 0
        for (let y = 0; y < Math.min(area.height, 60); ++y)
            for (let x = 0; x < 200; ++x)
                if (Qt.colorEqual(image.pixel(x, y), colour))
                    ++found
        return found
    }

    // DESIGN §2.12: a colour of text is shown in a shade that reads on this theme; the text keeps the one
    // that is sent, whatever is done to it. "•" is in our own font, and large enough its colour is on the screen.
    function shades() {
        const dark = { sent: Theme.inkGrey, shown: "#939aa5" }
        const inTheme = Theme.inkShown(Theme.inkGrey)
        check("the theme shows another shade", !Qt.colorEqual(inTheme, Theme.inkGrey))
        const usual = area.font.pixelSize
        area.font.pixelSize = 40
        load("<p>\u2022\u2022\u2022 two</p>")
        area.select(0, 3)
        area.setColour(Theme.inkGrey)
        area.deselect()
        area.cursorPosition = area.length
        test.wait(50)
        check("shown in its shade", pixelsOf(inTheme) > 20)
        equal("and never in the other", pixelsOf(Theme.inkGrey), 0)
        const kept = () => Editor.colour(area.textDocument, 0, 3)
        const sent = Theme.inkGrey.toString()
        equal("the text has the one that is sent", kept(), sent)
        check("it is saved so", area.html().includes(sent) && !area.html().includes(inTheme.toString()))
        const revision = Editor.revision(area.textDocument)
        // The theme turns dark while it is written.
        Editor.look(area.textDocument, Theme.link, Theme.warning, [dark.sent], [dark.shown])
        test.wait(50)
        check("shown in the other theme's shade", pixelsOf(dark.shown) > 20)
        equal("the text is the same", kept(), sent)
        equal("which is no edit", Editor.revision(area.textDocument), revision)
        // Copy, paste, cut and undo.
        const paste = () => {
            area.pasteFrom(false, false)
            check("no shade is pasted", !area.html().includes(dark.shown) && !area.html().includes(inTheme.toString()))
        }
        Editor.copy(area.textDocument, 0, 3)
        area.cursorPosition = area.length
        paste()
        area.undo()
        equal("after undo", kept(), sent)
        area.remove(0, 3)
        area.undo()
        equal("taken out and put back", kept(), sent)
        const html = area.html()
        load(html)
        equal("loaded again", kept(), sent)
        test.wait(50)
        check("and shown so again", pixelsOf(dark.shown) > 20)
        // A colour that is none of the ten is shown as it is.
        load("<p><span style=\"color:#123456\">\u2022\u2022\u2022</span></p>")
        test.wait(50)
        check("somebody else's colour stays", pixelsOf("#123456") > 20)
        area.takeLook()
        area.font.pixelSize = usual
    }

    function typing() {
        load("<p>one</p>")
        area.cursorPosition = 3
        area.toggle("bold")
        equal("bold is on for typing", states(3, 3), "bold")
        equal("and changes no word", states(0, 3), "")
        type("X")
        equal("it is typed", words(), "oneX")
        equal("typed bold", states(3, 4), "bold")
        type("Y")
        equal("and goes on", states(4, 5), "bold")
        area.undo()
        area.undo()
        equal("undo removes what was typed with its format", words(), "one")
        area.cursorPosition = 3
        area.toggle("italic")
        area.cursorPosition = 1
        area.cursorPosition = 3
        equal("elsewhere the choice is over", states(3, 3), "")
    }

    function paragraphs() {
        load("<p>one</p><p>two</p><p>three</p>")
        area.select(0, 7)
        area.toggle("bulleted")
        equal("a list", states(0, 7), "bulleted")
        equal("not all", states(0, 9), "")
        area.toggle("numbered")
        equal("of another kind", states(0, 7), "numbered")
        area.select(8, 9)
        area.toggle("numbered")
        check("the third goes on with it", (area.html().match(/<ol/g) ?? []).length === 1)
        area.select(0, 9)
        area.toggle("numbered")
        equal("no list", states(0, 9), "")
        check("nor its indent", !area.html().includes("<li"))

        area.select(0, 7)
        area.toggle("quote")
        equal("a quote", states(0, 7), "quote")
        const bars = Array.from(Editor.quoteBars(area.textDocument))
        equal("one bar for both", bars.length, 3)
        check("of two lines", bars[1] >= 48 && bars[2] === 1)
        check("written as a quote", area.html().includes("margin-left:40px; margin-right:40px;"))
        area.toggle("quote")
        equal("none", Array.from(Editor.quoteBars(area.textDocument)), [])
        check("nor written", !area.html().includes("40px"))

        load("<blockquote><p>a</p><blockquote><p>b</p></blockquote></blockquote><p>c</p>")
        equal("a quote in a quote", Array.from(Editor.quoteBars(area.textDocument)).filter((bar, at) => at % 3 === 2), [1, 2])

        load("<ul><li>one</li></ul>")
        area.cursorPosition = 3
        type("\r")
        equal("Enter begins another item", states(4, 4), "bulleted")
        check("an empty item ends the list", Editor.endEmptyLine(area.textDocument, 4))
        equal("there", states(4, 4), "")
        equal("not before", states(0, 3), "bulleted")
        check("then there is nothing to end", !Editor.endEmptyLine(area.textDocument, 4))
        check("nor in one with words", !Editor.endEmptyLine(area.textDocument, 1))
    }

    function lines() {
        load("<p>one</p><p>two</p>")
        check("a line is 24 high", area.contentHeight >= 48)
        load("<p>\u0645\u0631\u062d\u0628\u0627</p><p>two</p>")
        equal("a right-to-left paragraph says so", (area.html().match(/dir=['"]rtl['"]/g) ?? []).length, 1)
        check("it starts at the right", area.positionToRectangle(0).x > area.width / 2)
        check("the other at the left", area.positionToRectangle(6).x < area.width / 2)
        area.cursorPosition = 5
        type("\r")
        check("the next one begins there too", area.positionToRectangle(6).x > area.width / 2)
        area.undo()
        area.cursorPosition = 0
        type("x ")
        check("one that starts otherwise does not", !area.html().includes("rtl"))
    }

    function links() {
        load("<p>see here now</p>")
        check("no address, no link", !Editor.setLink(area.textDocument, 4, 8, "here", "javascript:alert(1)"))
        check("a link", Editor.setLink(area.textDocument, 4, 8, "here", "example.com/a"))
        equal("its place", Array.from(Editor.linkRange(area.textDocument, 6)), [4, 8])
        equal("where it goes", Editor.linkAt(area.textDocument, 6), "https://example.com/a")
        equal("right after it too", Editor.linkAt(area.textDocument, 8), "https://example.com/a")
        equal("not elsewhere", Editor.linkAt(area.textDocument, 2), "")
        check("its look is not in the text", !area.html().includes(Theme.link.toString()))
        area.cursorPosition = 8
        type("X")
        equal("what is typed after it is not the link", Array.from(Editor.linkRange(area.textDocument, 6)), [4, 8])
        area.cursorPosition = 6
        type("Y")
        equal("what is typed in it is", Array.from(Editor.linkRange(area.textDocument, 6)), [4, 9])
        area.select(0, 12)
        area.clearFormat()
        equal("clearing keeps it", Editor.linkAt(area.textDocument, 6), "https://example.com/a")
        Editor.removeLink(area.textDocument, 6)
        equal("removed", Editor.linkAt(area.textDocument, 6), "")
        equal("the words stay", words(), "see heYreX now")
        load("<p></p>")
        check("without words", Editor.setLink(area.textDocument, 0, 0, "", "example.com"))
        equal("the address stands for them", words(), "example.com")
        // A link that comes in looks like the theme's.
        load("<p><a href=\"https://example.com/\"><span style=\"color:#ff0000\">x</span></a> y</p>")
        check("whatever its colour was", !area.html().includes("ff0000"))
        // The mark is no part of the text.
        const before = area.html()
        area.mark("y")
        equal("the mark is not in the text", area.html(), before)
    }

    // A red picture, 4 by 2 (BMP: a header of 54 bytes, then the two rows).
    function dot(): var {
        const bytes = new Uint8Array(78)
        const view = new DataView(bytes.buffer)
        bytes.set([0x42, 0x4d])
        for (const [at, value] of [[2, 78], [10, 54], [14, 40], [18, 4], [22, 2]])
            view.setUint32(at, value, true)
        view.setUint16(26, 1, true)
        view.setUint16(28, 24, true)
        for (let at = 56; at < 78; at += 3)
            bytes[at] = 0xff
        return bytes.buffer
    }

    function pictures() {
        load("<p>ab</p>")
        const buffer = dot()
        check("no picture", !Editor.addPicture(area.textDocument, "image://compose/bad", new Uint8Array([1, 2, 3]).buffer))
        check("a picture", Editor.addPicture(area.textDocument, "image://compose/a", buffer))
        Editor.insertPicture(area.textDocument, 1, "image://compose/bad", 100)
        equal("an unknown one is not put in", area.length, 2)
        Editor.insertPicture(area.textDocument, 1, "image://compose/a", 100)
        equal("its place", Editor.pictureAt(area.textDocument, 1), 1)
        equal("right after it", Editor.pictureAt(area.textDocument, 2), 1)
        equal("none", Editor.pictureAt(area.textDocument, 0), -1)
        equal("its name", Editor.pictureName(area.textDocument, 1), "image://compose/a")
        equal("never larger than it is", Array.from(Editor.pictureSize(area.textDocument, 1)), [4, 2, 4, 2])
        Editor.setPictureWidth(area.textDocument, 1, 2)
        equal("smaller", Array.from(Editor.pictureSize(area.textDocument, 1)), [2, 1, 4, 2])
        Editor.setPictureDescription(area.textDocument, 1, "A \"dot\"")
        equal("in words", Editor.pictureDescription(area.textDocument, 1), "A \"dot\"")
        check("written", area.html().includes("alt=") && area.html().includes("image://compose/a"))
        area.choosePicture(1)
        equal("chosen", area.picture, 1)
        area.deselect()
        area.refresh()
        equal("not chosen", area.picture, -1)
    }

    function clipboard() {
        load("<p>one <b>two</b> <a href=\"https://example.com/\">link</a></p>")
        Editor.copy(area.textDocument, 4, 12)
        load("<p>[]</p>")
        area.cursorPosition = 1
        area.pasteFrom(false, false)
        equal("pasted", words(), "[two link]")
        equal("with its format", states(1, 4), "bold")
        equal("and its link", Editor.linkAt(area.textDocument, 6), "https://example.com/")
        area.undo()
        equal("one step", words(), "[]")
        area.pasteFrom(false, true)
        equal("as plain text", states(1, 4), "")
        // Another program's text.
        plain.text = "just words"
        plain.selectAll()
        plain.copy()
        load("<p>x</p>")
        area.selectAll()
        area.pasteFrom(false, false)
        equal("in place of what was selected", words(), "just words")
        Editor.copyLink("https://example.com/plan")
        equal("a web address is offered", Editor.offeredLink(), "https://example.com/plan")
        equal("shown short", Editor.shownLink("https://example.com/plan"), "example.com/plan")
    }

    // Qt lays such a word out in the square of its length, at every key: 400 KB took seconds each time.
    function endless() {
        const word = "x".repeat(400000)
        const times = []
        let started = Date.now()
        const lap = (what) => {
            const now = Date.now()
            times.push(what + " " + (now - started))
            check("a word without an end keeps nobody waiting: " + times.join(", "), now - started < 1500)
            started = Date.now()
        }
        load("<p>" + word + "</p>")
        lap("loaded")
        area.cursorPosition = 200000
        lap("moved")
        type("Y")
        lap("typed")
        area.selectAll()
        area.copySelection()
        lap("copied")
        area.pasteFrom(false, false)
        lap("pasted")
        const html = area.html()
        lap("read")
        area.selectAll()
        area.pasteFrom(false, true)
        lap("pasted as text")
        const text = area.html()
        console.log("milliseconds: " + times.join(", "))
        // What another program gets. (A text of Qt's own takes its time with it.)
        plain.clear()
        plain.visible = false
        plain.paste()
        for (const [name, given] of [["copied", plain.text], ["pasted", html], ["pasted as text", text]]) {
            check(name + " whole", given.includes("Y") && given.replace(/<[^>]*>/g, "").split("x").length > 400000)
            check(name + " without a sign of ours", !given.includes("\u2060") && !given.includes("\u200b"))
        }
        check("the text has them", words().includes("\u2060\u200b"))
        // The signs of a text's own stay.
        load("<p>a\u2060\u200bb</p>")
        check("its own stay", area.html().includes("a\u2060\u200bb"))
        plain.visible = true
        plain.clear()
        load("")
    }

    function nothing() {
        // No text, no crash.
        equal("no text", Array.from(Editor.states(null, 0, 1)), [])
        equal("no link", Editor.linkAt(null, 0), "")
        check("no picture", !Editor.addPicture(null, "image://compose/a", new ArrayBuffer(0)))
        Editor.toggle(null, 0, 1, "bold")
        load("<p>ab</p>")
        // Places outside the text are cut to it.
        Editor.toggle(area.textDocument, -5, 500, "bold")
        equal("all of it", states(0, 2), "bold")
        equal("beyond the end", Editor.pictureAt(area.textDocument, 900), -1)
        load("")
        equal("an empty text", states(0, 0), "")
        area.toggle("bulleted")
        equal("can start with a list", states(0, 0), "bulleted")
    }

    RichTextArea {
        id: area

        name: "Text"
        width: 500
        onEdited: root.edits += 1
    }

    TestEvent {
        id: keys
    }

    TestCase {
        id: test

        when: false
    }

    TextEdit {
        id: plain

        y: 400
        textFormat: TextEdit.PlainText
    }

    // A mail that nobody has typed in yet, as a window of its own shows it.
    property list<string> untouched: []

    component Fresh: T.ApplicationWindow {
        id: fresh

        required property string html

        width: 320
        height: 240
        visible: true
        font.pixelSize: 17

        RichTextArea {
            name: "Fresh"
            width: parent.width
            focus: true
            onEdited: root.untouched.push(fresh.html)
            Component.onCompleted: load(fresh.html)
        }
    }

    // They take the keyboard, so they come last.
    Loader {
        id: fresh

        active: false
        sourceComponent: Item {
            Fresh {
                html: ""
            }

            Fresh {
                html: "<p>-- <br><a href=\"https://example.com/\">Sam</a></p>"
            }
        }
    }

    // Keys arrive once the window is there and has the focus. What is put off to the next turn
    // (`refresh`) may still come: all of it runs at once here.
    property bool ran: false
    onActiveChanged: {
        if (!active || ran)
            return
        ran = true
        area.forceActiveFocus()
        formats()
        shades()
        repaints()
        typing()
        paragraphs()
        lines()
        links()
        pictures()
        clipboard()
        endless()
        nothing()
        const before = edits
        load("<p>new</p>")
        equal("what the core puts in is no edit", edits, before)
        type("x")
        check("typing is", edits > before)
        const typed = edits
        area.undo()
        check("taking it back is one too", edits > typed)
        const undone = edits
        area.redo()
        check("and putting it back", edits > undone)
        const redone = edits
        area.select(0, 2)
        area.toggle("bold")
        check("a format is", edits > redone)
        fresh.active = true
        settled.start()
    }
    // What Qt puts off until the text is drawn has come by then.
    Timer {
        id: settled

        interval: 1000
        onTriggered: {
            root.equal("a text that is only shown is not edited", root.untouched, [])
            Qt.exit(root.failed > 0 ? 2 : 0)
        }
    }
    Timer {
        interval: 20000
        running: true
        onTriggered: {
            console.warn("FAILED the window got no focus")
            Qt.exit(3)
        }
    }
}
