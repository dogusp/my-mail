pragma Singleton

import QtQml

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
    property bool dark: false
    property bool highContrast: false
    property bool reduceMotion: false
    property bool compositing: true
    property bool compactDensity: false
    property real textScale: 1.0

    signal quitRequested()

    // Back to the values above; every test's cleanup() calls it.
    function reset() {
        appName = "my-mail"
        version = "0.0.0-test"
        statusText = "Ready"
        ready = true
        accountCount = 0
        hasAccounts = false
        dark = false
        highContrast = false
        reduceMotion = false
        compositing = true
        compactDensity = false
        textScale = 1.0
    }
}
