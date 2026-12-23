import QtQuick
import QtQuick.Templates as T
import QtTest
import MyMail

// Run by spelling.rs in the application's engine: real dictionaries, real texts. Every check that fails is
// printed, and any makes the exit code 2.
Window {
    id: root

    width: 640
    height: 480
    visible: true

    property int failed: 0
    property int edits: 0
    property int step: 0
    property int waited: 0
    property string before
    property double asked: 0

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

    function words(): string {
        return area.getText(0, area.length).replace(/\u2029/g, "\n")
    }

    // How many lines are drawn in the text, and in the subject.
    function marks(): int {
        return find(area, "spellingWaves").lines.length / 3
    }

    function subjectMarks(): int {
        return find(subject, "spellingWaves").lines.length / 3
    }

    function find(item: Item, called: string): var {
        for (const child of item.children) {
            const found = child.objectName === called ? child : find(child, called)
            if (found)
                return found
        }
        return null
    }

    function type(text: string) {
        for (const key of text)
            keys.keyClickChar(key, Qt.NoModifier, -1)
    }

    function rows(): list<string> {
        const all = []
        for (let index = 0; index < area.editMenu.count; ++index)
            all.push(area.editMenu.itemAt(index).text ?? "-")
        return all
    }

    // Puts the cursor into a word and asks for its menu.
    function menuAt(word: string) {
        area.forceActiveFocus()
        area.cursorPosition = words().indexOf(word) + 1
        keys.keyClick(Qt.Key_Menu, Qt.NoModifier, -1)
    }

    // What is done, and what has to come of it before the next one.
    readonly property var steps: [
        {
            name: "the misspelt words are marked, not those of a quote or a link",
            run: () => {
                area.load("<p>Yarın <b>toplanti</b> ve teh meeting.</p><blockquote><p>teh teh</p></blockquote>"
                          + "<p><a href=\"https://example.com/\">teh</a> bir saat</p>")
                before = area.html()
            },
            until: () => marks() === 2,
            then: () => {
                equal("nothing is in the text", area.html(), before)
                check("nor in its undo", !area.canUndo)
                equal("nor is it an edit", edits, 0)
                equal("the marked word", Array.from(Spelling.wrongAt(area.textDocument, 8)), [6, 14])
                equal("not in the quote", Array.from(Spelling.wrongAt(area.textDocument, words().indexOf("teh teh") + 1)), [])
            }
        },
        {
            name: "a word is marked once it is written",
            run: () => {
                area.forceActiveFocus()
                area.cursorPosition = words().indexOf(".")
                type(" recieve")
            },
            wait: 3 * Theme.searchDebounce,
            until: () => marks() === 2,
            then: () => equal("it is typed", words().split("\n")[0], "Yarın toplanti ve teh meeting recieve.")
        },
        {
            name: "that is when a space comes",
            run: () => type(" "),
            until: () => marks() === 3,
            then: () => {}
        },
        {
            name: "a mark moves with its word at once",
            run: () => {
                area.cursorPosition = 0
                type("ve ")
            },
            until: () => marks() === 3,
            then: () => equal("three further", Array.from(Spelling.wrongAt(area.textDocument, 10)), [9, 17])
        },
        {
            name: "its menu has what was meant first",
            run: () => menuAt("toplanti"),
            until: () => area.editMenu.opened,
            then: () => {
                equal("the rows", rows()[0], "toplantı")
                equal("and the others", rows().slice(-9), ["Add to dictionary", "Ignore", "-", "Cut", "Copy", "Paste",
                                                           "Paste without formatting", "-", "Select all"])
                before = area.html()
            }
        },
        {
            name: "a suggestion takes the word's place",
            run: () => keys.keyClick(Qt.Key_Return, Qt.NoModifier, -1),
            until: () => !area.editMenu.visible && marks() === 2,
            then: () => {
                equal("the words", words().split("\n")[0], "ve Yarın toplantı ve teh meeting recieve .")
                equal("as bold as it was", Array.from(Editor.states(area.textDocument, 9, 17)), ["bold"])
                area.undo()
                equal("one undo takes it back", area.html(), before)
            }
        },
        {
            name: "after undo the word is marked again, once the cursor has left it",
            run: () => area.cursorPosition = 0,
            until: () => marks() === 3,
            then: () => {}
        },
        {
            name: "an ignored word is right",
            run: () => Spelling.ignore("teh"),
            until: () => marks() === 2,
            then: () => {}
        },
        {
            name: "an added one too, in every text",
            run: () => {
                subject.text = "recieve kitaplar"
                Spelling.add("recieve")
            },
            wait: 2 * Theme.searchDebounce,
            until: () => marks() === 1 && subjectMarks() === 0,
            then: () => check("it is the user's", Spelling.isAdded("Recieve"))
        },
        {
            name: "and can be taken away",
            run: () => menuAt("recieve"),
            until: () => area.editMenu.opened,
            then: () => equal("the row", rows().slice(0, 2), ["Remove from dictionary", "-"])
        },
        {
            name: "which marks it again",
            run: () => keys.keyClick(Qt.Key_Return, Qt.NoModifier, -1),
            until: () => marks() === 2 && subjectMarks() === 1,
            then: () => check("it is not any more", !Spelling.isAdded("recieve"))
        },
        {
            name: "switched off, nothing is marked",
            run: () => Spelling.setOn(false),
            until: () => marks() === 0 && subjectMarks() === 0,
            then: () => check("the languages stay", Spelling.chosenText.startsWith("Turkish, English"))
        },
        {
            name: "and on again",
            run: () => Spelling.setOn(true),
            until: () => marks() === 2 && subjectMarks() === 1,
            then: () => {}
        },
        {
            name: "a long mail",
            run: () => {
                area.load("<p>Yarın toplantıda please send the recieve, the meeting is at the office.</p>".repeat(3000))
                asked = Date.now()
            },
            until: () => Array.from(Spelling.wrongAt(area.textDocument, words().lastIndexOf("recieve") + 2)).length === 2
                         && marks() > 0,
            then: () => {
                console.warn("checked after " + (Date.now() - asked) + " ms, " + marks() + " lines drawn")
                check("only what is seen has lines", marks() < 200)
                area.forceActiveFocus()
                area.cursorPosition = 0
                const start = Date.now()
                type("abcdefghij")
                const checked = Date.now() - start
                area.spelling = false
                const plain = Date.now()
                type("abcdefghij")
                const bare = Date.now() - plain
                console.warn("ten keys in " + checked + " ms, without checking in " + bare + " ms")
                area.spelling = true
                Spelling.forget(area.textDocument)
                const all = Date.now()
                check("all of it is asked about", Spelling.check(area.textDocument) > 0)
                const took = Date.now() - all
                console.warn("asked about 3000 paragraphs in " + took + " ms")
                check("asking does not hold the keyboard up", took < 500)
            }
        }
    ]

    Flickable {
        width: 600
        height: 400
        contentHeight: area.height

        RichTextArea {
            id: area

            width: 600
            name: "Message"
            spelling: true
            focus: true
            onEdited: root.edits += 1
        }
    }

    T.TextField {
        id: subject

        y: 420
        width: 600
        height: 30

        FieldMenu {
            target: subject
            spelling: true
        }
    }

    TestEvent {
        id: keys
    }

    Timer {
        interval: 20
        repeat: true
        running: true

        onTriggered: {
            const now = root.steps[root.step]
            if (root.waited === 0) {
                stop()
                now.run()
                start()
            }
            root.waited += interval
            if (root.waited < (now.wait ?? 0))
                return
            const done = now.until()
            if (!done && root.waited < 15000)
                return
            root.step += 1
            root.waited = 0
            root.check(now.name + " (" + root.marks() + " marks, " + root.subjectMarks() + " in the subject)", done)
            // The keys let other events in, this timer's among them.
            stop()
            now.then()
            start()
            if (root.step === root.steps.length) {
                stop()
                Qt.exit(root.failed > 0 ? 2 : 0)
            }
        }
    }

    // A window that never gets the keyboard ends the test too.
    Timer {
        interval: 90000
        running: true
        onTriggered: {
            console.warn("FAILED it took too long, at step " + root.step)
            Qt.exit(2)
        }
    }
}
