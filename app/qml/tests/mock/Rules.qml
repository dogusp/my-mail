import QtQml.Models

// A stand-in for the core's `Rules` (ARCHITECTURE §9.13) in the QML tests: `fill(place)` shows the rules of an
// account at "microsoft", "google" or "" (this computer).
ListModel {
    id: model

    property list<string> accountTitles: ["Work", "Personal"]
    property int account: 0
    property string state: "reading"
    property string pageTitle: "Getting the rules of Work"
    property string pageNote
    property string server
    property bool canAdd: false
    property string noticeKind
    property string notice
    property string foot
    property string offNote

    signal warningAsked()
    signal announcement(string text)

    property var calls: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function rule(title: string, line: string, more: var): var {
        return Object.assign({ title: title, line: line, problem: "", spokenText: title + ", " + line + ", on",
                               isOn: true, isLocked: false, canSwitch: true, canMove: true, canMoveUp: true,
                               canMoveDown: true, canEdit: true, canRun: true, canDelete: true }, more)
    }

    function fill(place: string) {
        clear()
        server = place
        state = "rules"
        pageTitle = ""
        pageNote = ""
        canAdd = true
        const order = place === "google" ? { canMove: false, canMoveUp: false, canMoveDown: false } : ({})
        append([
            rule("Travel", "From Green Line Travel · move to Travel", Object.assign({}, order, { canMoveUp: false })),
            rule("Old newsletter", "Subject has “newsletter” · move to Newsletters", Object.assign({
                problem: "The folder Newsletters is gone. Mail stays in the Inbox." }, order)),
            rule("Rowing", "From Rowing club · category Club, mark as read", Object.assign({ isOn: false }, order)),
            rule("Boss", "Made in Outlook · forwards mail. It can be changed only there.",
                 { isLocked: true, canSwitch: false, canMove: false, canMoveUp: false, canMoveDown: false,
                   canEdit: false, canRun: false }),
            rule("Invoices", "With files · move to Invoices" + (place.length > 0 ? " · on this computer" : ""),
                 Object.assign({}, order, { canMoveDown: false }))
        ])
        foot = place === "microsoft"
            ? "From top to bottom, for each new message. Rules marked “on this computer” run only while my-mail is running, the others always, at Microsoft."
            : place === "google"
            ? "For each new message. Rules marked “on this computer” run only while my-mail is running, the others always, at Google."
            : "From top to bottom, for each new message, while my-mail is running on this computer."
        offNote = place === "google"
            ? "Rules that are off are only on this computer. Switched on, they are made at Google again." : ""
    }

    function showNone() {
        clear()
        state = "none"
        canAdd = true
        pageTitle = "No rules for Personal"
        pageNote = "A rule sorts new mail for you. The quickest way: right-click a message and choose “Always do this with such mail…”."
        foot = ""
        offNote = ""
    }

    function open() {
        record("open")
    }
    function close() {
        record("close")
    }
    function selectAccount(index: int) {
        record("selectAccount " + index)
        account = index
    }
    function newRule() {
        record("newRule")
    }
    function edit(row: int) {
        record("edit " + row)
    }
    function setOn(row: int, on: bool) {
        record("setOn " + row + " " + on)
        setProperty(row, "isOn", on)
    }
    function moveRule(from: int, to: int) {
        record("moveRule " + from + " " + to)
        move(from, to, 1)
    }
    function runNow(row: int) {
        record("runNow " + row)
    }
    function remove(row: int) {
        record("remove " + row)
    }
    function tryAgain() {
        record("tryAgain")
    }
    function editRefused() {
        record("editRefused")
    }
    function answer(change: bool) {
        record("answer " + change)
    }
}
