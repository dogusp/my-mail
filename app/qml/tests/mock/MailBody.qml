import QtQml

// A stand-in for the core's `MailBody` (ARCHITECTURE §7.2) in the QML tests of the views around it:
// it never has a page to show, so no engine starts. The real one is tested with the real engine
// (tests/mail_view.rs).
QtObject {
    readonly property string state: "empty"
    readonly property string address: ""
    readonly property string reason: ""
    readonly property bool canRetry: false
    readonly property bool starved: false

    function show(page: string, background: color, text: color, link: color, quote: color, dark: bool) {
    }
    function retry() {
    }
    function feed(asked: bool) {
    }
    function startEngine(): var {
        return null
    }
    function lock(view: var): bool {
        return false
    }
    function look(view: var) {
    }
    function mayOpen(url: string): bool {
        return false
    }
    function arrived() {
    }
    function drawn() {
    }
    function loaded(url: string, succeeded: bool) {
    }
    function crashed() {
    }
    function link(link: url): string {
        return ""
    }
    function readTextScript(): string {
        return ""
    }
    function showMarksScript(marks: string, band: color, text: color): string {
        return ""
    }
    function scroll(view: var, x: real, y: real) {
    }
}
