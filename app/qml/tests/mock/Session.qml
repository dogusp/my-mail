pragma Singleton

import QtQuick

// A stand-in for the Rust `Session` object (app/src/bridge/session.rs) in the QML tests, which
// run in Qt's qmltestrunner without the application's Rust code. It has exactly the real
// object's properties and signals; tests/qml.rs fails when the two drift apart. Unlike the real
// one, its properties are writable so tests can play the core's part: this is how a test puts
// Theme in dark, higher-contrast, reduced-motion, compact or scaled mode.
QtObject {
    property string appName: "my-mail"
    property string version: "0.0.0-test"
    property string statusText: "Ready"
    property bool ready: true
    property int accountCount: 0
    property bool hasAccounts: false
    property string screen: "first-start"
    property bool dark: false
    property bool highContrast: false
    property bool reduceMotion: false
    property bool compositing: true
    property bool compactDensity: false
    property bool ownTitleBar: true
    // "linux", "windows" or "macos".
    property string system: "linux"
    property real textScale: 1.0
    // The default accent, blue.
    property color accent: dark ? "#47b0ff" : "#0062b8"
    property color accentHover: dark ? "#75c4ff" : "#004c90"
    property color accentFill: dark ? "#0161ae" : "#036ac9"
    property color accentFillHover: dark ? "#136cb4" : "#1574cd"
    property color accentFillPress: dark ? "#01569b" : "#035eb3"
    property color controlOn: dark ? "#0091ff" : "#036ac9"
    property color selection: dark ? "#2a4a62" : "#d1e3f2"
    property color accentOn: "#ffffff"
    property color paperSelection: "#d1e3f2"
    // A contrast theme of Windows; these are "Aquatic"'s colours.
    property bool contrastTheme: false
    property color contrastWindow: "#202020"
    property color contrastWindowText: "#ffffff"
    property color contrastHighlight: "#8ee3f0"
    property color contrastHighlightText: "#263b50"
    property color contrastHotlight: "#75e9fc"
    property color contrastGrayText: "#a6a6a6"

    signal quitRequested()

    // As the real one does on Linux and Windows.
    function shownKeys(keys: string): string {
        return keys
    }

    // The focus reports the window sends (the real object logs them).
    property var focusReports: []
    function focusMoved(item: string, kind: string) {
        focusReports = focusReports.concat([item + " " + kind])
    }

    // What a screen has room for (the stand-in `WindowChrome`).
    property size room: Qt.size(1920, 1032)

    // Back to the values above; every test's cleanup() calls it.
    function reset() {
        appName = "my-mail"
        version = "0.0.0-test"
        statusText = "Ready"
        ready = true
        accountCount = 0
        hasAccounts = false
        screen = "first-start"
        dark = false
        highContrast = false
        reduceMotion = false
        compositing = true
        compactDensity = false
        focusReports = []
        room = Qt.size(1920, 1032)
        textScale = 1.0
        ownTitleBar = true
        accent = Qt.binding(() => dark ? "#47b0ff" : "#0062b8")
        accentHover = Qt.binding(() => dark ? "#75c4ff" : "#004c90")
        accentFill = Qt.binding(() => dark ? "#0161ae" : "#036ac9")
        accentFillHover = Qt.binding(() => dark ? "#136cb4" : "#1574cd")
        accentFillPress = Qt.binding(() => dark ? "#01569b" : "#035eb3")
        controlOn = Qt.binding(() => dark ? "#0091ff" : "#036ac9")
        selection = Qt.binding(() => dark ? "#2a4a62" : "#d1e3f2")
        accentOn = "#ffffff"
        paperSelection = "#d1e3f2"
        contrastTheme = false
        system = "linux"
    }
}
