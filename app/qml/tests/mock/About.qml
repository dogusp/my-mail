import QtQml

// A stand-in for the core's `About` (ARCHITECTURE §9.13) in the QML tests: Settings → About.
QtObject {
    property string versionText: "Version 1.0.0 · Flatpak from Flathub"
    property string sourceText: "github.com/dogusp/my-mail"
    property string madeWithText: "Qt, SQLite, Ubuntu Sans and 214 Rust libraries"

    property var calls: []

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
