import QtQuick
import MyMail

// Run by body_text.rs in the application's engine: the real `BodyText` styles a real document, and
// every check that fails is printed and sets a bit of the exit code.
Item {
    id: root

    width: 600
    height: 400

    readonly property string words: "Hello,\n\nthe plan is at https://example.com/plan today\nquoted once\nand twice\n"
                                    + "\u0645\u0631\u062d\u0628\u0627 \u0628\u0643\u0645\nlast"
    readonly property int link: words.indexOf("https")
    readonly property int once: words.indexOf("quoted")
    readonly property int twice: words.indexOf("and twice")
    readonly property int arabic: words.indexOf("\u0645")
    property int failed: 0
    property int checks: 0

    function check(name: string, holds: bool) {
        if (!holds) {
            console.log("FAILED " + name)
            failed |= 1 << checks
        }
        checks += 1
    }

    function at(position: int): rect {
        return text.positionToRectangle(position)
    }

    function look(from: int, to: int): var {
        text.select(from, to)
        const found = { colour: text.cursorSelection.color.toString(), underline: text.cursorSelection.font.underline }
        text.deselect()
        return found
    }

    function style(quotes: list<int>, links: list<int>) {
        BodyText.style(text.textDocument, 24, 12, "#112233", "#445566", quotes, links)
    }

    TextEdit {
        id: text

        width: 500
        text: root.words
        textFormat: Text.PlainText
        readOnly: true
        wrapMode: TextEdit.Wrap
        color: "#000000"
        font.pixelSize: 15
    }

    Component.onCompleted: {
        const natural = at(once).y - at(link).y
        check("the text has its own line height before", natural > 0 && natural < 24)
        style([once, 11, 1, twice, 9, 2], [link, 24])

        check("the words are the same", text.text === words && text.textFormat === Text.PlainText)
        check("lines are 24 apart", at(once).y - at(link).y === 24 && at(twice).y - at(once).y === 24)
        check("an empty line is as high", at(link).y - at(0).y === 48)
        check("a quote is one step in", at(once).x === 12 && at(twice).x === 24 && at(link - 15).x === 0)
        check("quotes have their colour", look(once, once + 11).colour === "#112233"
                                          && look(twice, twice + 9).colour === "#112233")
        check("a link is underlined in its colour", look(link, link + 24).colour === "#445566"
                                                    && look(link, link + 24).underline)
        check("what is around it is not", !look(link + 25, link + 30).underline
                                          && look(link + 25, link + 30).colour !== "#445566")
        check("a right-to-left paragraph starts at the right", at(arabic).x > 400)
        check("the one after it at the left", at(words.length - 4).x === 0)

        // Styled again with nothing, all of it goes.
        text.select(0, 5)
        style([], [])
        check("the selection stays", text.selectedText === "Hello")
        check("quotes and links go", at(once).x === 0 && !look(link, link + 24).underline)

        // Ranges that are not in the text, incomplete ones and no document do nothing bad.
        style([-5, 3, 1, 9999, 10, 1, once, 99999, 1, twice], [-3, 2, 99999, 5, 0, -4, 7])
        check("a range past the end is cut", at(words.length - 4).x === 12 && at(0).x === 12)
        BodyText.style(null, 24, 12, "#112233", "#445566", [], [])
        text.text = ""
        style([0, 5, 1], [0, 5])
        check("an empty text stays empty", text.text === "")
        Qt.callLater(() => Qt.exit(failed))
    }
}
