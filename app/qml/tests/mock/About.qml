import QtQml

// A stand-in for the core's `About` (ARCHITECTURE §9.13) in the QML tests: Settings → About.
QtObject {
    property string versionText: "Version 1.0.0 · Flatpak"
    property string sourceText: "github.com/dogusp/my-mail"
    property string madeWithText: "Qt, SQLite, Ubuntu Sans and 214 Rust libraries"

    property string newsSign
    property string newsTitle: "Released on 20 January 2027"
    property string newsText: "my-mail never looks for a newer version by itself."
    property string askText: "Check for a new version"
    property bool urgent: false
    property string pageText

    signal announcement(string text)

    property var calls: []

    // The core's words for a state of the row (DESIGN §3.47).
    function show(sign: string, title: string, text: string, ask: string, page: string) {
        newsSign = sign
        newsTitle = title
        newsText = text
        askText = ask
        pageText = page
        announcement(title + ". " + text)
    }

    function ask() {
        calls = calls.concat(["ask"])
        show("", "Asking GitHub…", "It learns your internet address and nothing about you or your mail.", "", "")
    }
    function cancel() {
        calls = calls.concat(["cancel"])
        show("", "Released on 20 January 2027", "my-mail never looks for a newer version by itself.",
             "Check for a new version", "")
    }
    function openNewest() {
        calls = calls.concat(["openNewest"])
    }
    function enter() {
        calls = calls.concat(["enter"])
    }
    function leave() {
        calls = calls.concat(["leave"])
    }

    function copyDetails() {
        calls = calls.concat(["copyDetails"])
    }
    function openSource() {
        calls = calls.concat(["openSource"])
    }
    function openReport() {
        calls = calls.concat(["openReport"])
    }
}
