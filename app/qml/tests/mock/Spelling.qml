import QtQuick

// The stand-in for the bridge's `Spelling` (ARCHITECTURE §9.7). The words in `bad` are misspelt, `meant`
// is what is suggested for each of them, and `own` are those the user added. Answers come a turn later, as
// the real ones do; the real one is checked by `tests/spelling.rs`.
QtObject {
    id: spelling

    property var calls: []
    property list<string> bad: []
    property list<string> meant: ["there", "these"]
    property list<string> own: []
    property var asked: ({})
    property int last: 0

    property bool on: true
    property list<string> languages: ["The languages of my desktop", "English", "Turkish"]
    property list<bool> marked: [true, true, true]
    property list<bool> canChoose: [true, true, true]
    property string chosenText: "Turkish, English"
    property string note: "A word is right when one of them knows it."
    property string warning

    signal outdated()
    signal checked(int ticket)
    signal suggested(int ticket, list<string> words)

    function record(call: string) {
        calls = calls.concat([call])
    }

    function find(text: string): list<int> {
        const found = []
        for (const [start, word] of wordsOf(text)) {
            if (bad.includes(word) && !own.includes(word))
                found.push(start, word.length)
        }
        return found
    }

    function wordsOf(text: string): var {
        const words = []
        const pattern = /[^\s.,]+/g
        for (let word = pattern.exec(text); word; word = pattern.exec(text))
            words.push([word.index, word[0]])
        return words
    }

    function setOn(on: bool) {
        record("setOn " + on)
        spelling.on = on
    }

    function choose(index: int) {
        record("choose " + index)
    }

    function lookAgain() {
        record("lookAgain")
    }

    function ask(wrong: var): int {
        last += 1
        const ticket = last
        asked[ticket] = wrong
        Qt.callLater(() => checked(ticket))
        return ticket
    }

    function check(document: TextDocument): int {
        return 0
    }

    function mark(document: TextDocument, ticket: int) {}

    function forget(document: TextDocument) {}

    function lines(document: TextDocument, typing: int, top: real, bottom: real): list<real> {
        return []
    }

    function wrongAt(document: TextDocument, position: int): list<int> {
        return []
    }

    function paragraph(document: TextDocument, position: int): string {
        return ""
    }

    function paragraphStart(document: TextDocument, position: int): int {
        return 0
    }

    function replace(document: TextDocument, start: int, end: int, word: string) {
        record("replace " + start + " " + end + " " + word)
    }

    function checkLine(text: string): int {
        return text.length > 0 ? ask(find(text)) : 0
    }

    function wrongWords(ticket: int): list<int> {
        return asked[ticket] ?? []
    }

    function moved(wrong: list<int>, before: string, now: string): list<int> {
        return find(now)
    }

    function written(wrong: list<int>, typing: int): list<int> {
        const left = []
        for (let at = 0; at < wrong.length; at += 2) {
            if (!(wrong[at] < typing && typing <= wrong[at] + wrong[at + 1]))
                left.push(wrong[at], wrong[at + 1])
        }
        return left
    }

    function misspeltAt(wrong: list<int>, position: int): list<int> {
        for (let at = 0; at < wrong.length; at += 2) {
            if (wrong[at] <= position && position <= wrong[at] + wrong[at + 1])
                return [wrong[at], wrong[at] + wrong[at + 1]]
        }
        return []
    }

    function waves(lines: list<real>, height: real, length: real): string {
        return ""
    }

    function wordAt(text: string, position: int): string {
        for (const [start, word] of wordsOf(text)) {
            if (start <= position && position <= start + word.length)
                return word
        }
        return ""
    }

    function suggest(word: string, paragraph: string): int {
        record("suggest " + word)
        last += 1
        const ticket = last
        Qt.callLater(() => suggested(ticket, meant))
        return ticket
    }

    function isAdded(word: string): bool {
        return own.includes(word)
    }

    function add(word: string) {
        record("add " + word)
        own = own.concat([word])
        Qt.callLater(() => outdated())
    }

    function remove(word: string) {
        record("remove " + word)
        own = own.filter(one => one !== word)
        Qt.callLater(() => outdated())
    }

    function ignore(word: string) {
        record("ignore " + word)
    }
}
