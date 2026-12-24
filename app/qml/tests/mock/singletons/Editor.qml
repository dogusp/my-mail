pragma Singleton

import QtQuick

// The stand-in for the bridge's `Editor` (ARCHITECTURE §9.7): what changes the document is C++, which
// the QML tests do not have. It remembers what it was asked for and answers what a test put in `on`,
// `ink`, `target` and `held`; the real one is checked by `tests/editor.rs`.
QtObject {
    id: editor

    property var calls: []
    // What each document was given; the document itself stays as it is.
    property var texts: []
    property list<string> on: []
    property string ink
    // The link everywhere in the text.
    property string target
    property list<int> targetRange: []
    // Where the text has its one picture, and what it is called.
    property int pictureOn: -1
    property string pictureCalled
    property string pictureWords
    property list<int> pictureSizes: [240, 135, 480, 270]
    // What pasting finds: `text`, `picture`, `files` or nothing.
    property string held: "text"
    property string address
    property bool emptyLine: false

    function record(call: string) {
        calls = calls.concat([call])
    }

    function look(document: TextDocument, linkColour: color, markColour: color, inks: list<color>, shown: list<color>) {}

    function mark(document: TextDocument, words: string) {
        record("mark " + words)
    }

    function load(document: TextDocument, html: string, lineHeight: real, quoteIndent: real) {
        record("load " + html)
        texts = texts.filter(entry => entry.document !== document).concat([{ document: document, html: html }])
    }

    // Every change of the text counts as an edit here.
    property int changes: 0

    function revision(document: TextDocument): int {
        changes += 1
        return changes
    }

    function html(document: TextDocument): string {
        return texts.find(entry => entry.document === document)?.html ?? ""
    }

    function states(document: TextDocument, start: int, end: int): list<string> {
        return on
    }

    function colour(document: TextDocument, start: int, end: int): string {
        return ink
    }

    function toggle(document: TextDocument, start: int, end: int, state: string) {
        record("toggle " + state)
        on = on.includes(state) ? on.filter(name => name !== state) : on.concat([state])
    }

    function setColour(document: TextDocument, start: int, end: int, colour: color) {
        record("setColour " + colour)
        ink = colour.a === 0 ? "" : colour.toString()
    }

    function clearFormat(document: TextDocument, start: int, end: int) {
        record("clearFormat")
        on = []
        ink = ""
    }

    function cursorMoved(document: TextDocument, position: int) {}

    function endEmptyLine(document: TextDocument, position: int): bool {
        return emptyLine
    }

    function typeText(document: TextDocument, position: int, text: string): bool {
        return false
    }

    function paste(document: TextDocument, start: int, end: int, primary: bool, plain: bool): string {
        record("paste " + primary + " " + plain)
        return held
    }

    function canPaste(plain: bool): bool {
        return plain ? held === "text" : held.length > 0
    }

    function copy(document: TextDocument, start: int, end: int) {
        record("copy " + start + " " + end)
    }

    function linkAt(document: TextDocument, position: int): string {
        return target
    }

    function linkRange(document: TextDocument, position: int): list<int> {
        return targetRange
    }

    function setLink(document: TextDocument, start: int, end: int, text: string, address: string): bool {
        record("setLink " + start + " " + end + " " + text + " " + address)
        return address.includes(".")
    }

    function removeLink(document: TextDocument, position: int) {
        record("removeLink")
        target = ""
        targetRange = []
    }

    function addPicture(document: TextDocument, name: string, bytes: var): bool {
        record("addPicture " + name)
        return true
    }

    function insertPicture(document: TextDocument, position: int, name: string, width: int) {
        record("insertPicture " + position + " " + name)
    }

    function pictureAt(document: TextDocument, position: int): int {
        return pictureOn >= 0 && (position === pictureOn || position === pictureOn + 1) ? pictureOn : -1
    }

    function pictureName(document: TextDocument, at: int): string {
        return pictureCalled
    }

    function pictureSize(document: TextDocument, at: int): list<int> {
        return pictureSizes
    }

    function setPictureWidth(document: TextDocument, at: int, width: int) {
        record("setPictureWidth " + width)
        pictureSizes = [width, Math.round(width * pictureSizes[3] / pictureSizes[2]), pictureSizes[2], pictureSizes[3]]
    }

    function pictureDescription(document: TextDocument, at: int): string {
        return pictureWords
    }

    function setPictureDescription(document: TextDocument, at: int, description: string) {
        record("setPictureDescription " + description)
        pictureWords = description
    }

    function quoteBars(document: TextDocument): list<int> {
        return []
    }

    function offeredLink(): string {
        return address
    }

    function shownLink(target: string): string {
        return target.replace(/^(https?:\/\/|mailto:)/, "").replace(/\/$/, "")
    }

    function copyLink(target: string) {
        record("copyLink " + target)
    }
}
