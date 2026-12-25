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

    // The core's table of what keys do in a place (`PLACE_KEYS`): the place, what is done, the keys, those of a Mac, and whether only
    // a form hears them. crates/core/tests/shortcuts.rs fails when it is another one, and says what has to stand here.
    readonly property var placeTable: [
        // place keys: start
        ["calendar", "new-event", ["Ctrl+N"], ["Ctrl+N"], false],
        ["calendar", "new-meeting", ["Ctrl+Shift+Q"], ["Ctrl+Alt+N"], false],
        ["calendar", "day", ["Ctrl+Alt+1"], ["Ctrl+Alt+1"], false],
        ["calendar", "work-week", ["Ctrl+Alt+2"], ["Ctrl+Alt+2"], false],
        ["calendar", "week", ["Ctrl+Alt+3"], ["Ctrl+Alt+3"], false],
        ["calendar", "month", ["Ctrl+Alt+4"], ["Ctrl+Alt+4"], false],
        ["calendar", "agenda", ["Ctrl+Alt+5"], ["Ctrl+Alt+5"], false],
        ["calendar", "today", ["Ctrl+T", "Alt+Shift+Home"], ["Ctrl+T"], false],
        ["calendar", "go-to-date", ["Ctrl+G"], ["Ctrl+Shift+T"], false],
        ["calendar", "earlier", ["Ctrl+Left"], ["Ctrl+Alt+Left"], false],
        ["calendar", "later", ["Ctrl+Right"], ["Ctrl+Alt+Right"], false],
        ["calendar", "week-back", ["Alt+Up"], ["Ctrl+Alt+Up"], false],
        ["calendar", "week-on", ["Alt+Down"], ["Ctrl+Alt+Down"], false],
        ["calendar", "month-back", ["Alt+PgUp"], ["Ctrl+Alt+PgUp"], false],
        ["calendar", "month-on", ["Alt+PgDown"], ["Ctrl+Alt+PgDown"], false],
        ["calendar", "next-event", ["Ctrl+.", "Ctrl+>", "Ctrl+:"], ["Meta+]"], false],
        ["calendar", "previous-event", ["Ctrl+Shift+.", "Ctrl+Shift+>", "Ctrl+Shift+:"], ["Meta+["], false],
        ["calendar", "open-window", ["Ctrl+O"], ["Ctrl+O"], false],
        ["calendar", "rename", ["F2"], ["F2"], false],
        ["calendar", "delete", ["Delete"], ["Backspace", "Delete"], false],
        ["calendar", "shorter", ["Shift+Up"], ["Shift+Up"], false],
        ["calendar", "longer", ["Shift+Down"], ["Shift+Down"], false],
        ["calendar", "move-earlier", ["Ctrl+Shift+Up"], ["Meta+Alt+Up"], false],
        ["calendar", "move-later", ["Ctrl+Shift+Down"], ["Meta+Alt+Down"], false],
        ["calendar", "move-day-back", ["Ctrl+Shift+Left"], ["Meta+Alt+Left"], false],
        ["calendar", "move-day-on", ["Ctrl+Shift+Right"], ["Meta+Alt+Right"], false],
        ["calendar", "move-to-calendar", ["Ctrl+Shift+V"], ["Ctrl+Shift+M"], false],
        ["calendar", "taller", ["Ctrl++", "Ctrl+=", "Ctrl+Shift++", "Ctrl+Shift+="], ["Ctrl++", "Ctrl+=", "Ctrl+Shift++", "Ctrl+Shift+="], false],
        ["calendar", "lower", ["Ctrl+-"], ["Ctrl+-"], false],
        ["calendar", "send", ["Ctrl+Enter", "Alt+S"], ["Ctrl+Enter", "Alt+S"], true],
        ["calendar", "close", ["Ctrl+W"], ["Ctrl+W"], true],
        ["contacts", "new-contact", ["Ctrl+N"], ["Ctrl+N"], false],
        ["contacts", "write", ["Ctrl+R"], ["Ctrl+R"], false],
        ["contacts", "edit", ["F2"], ["F2"], false],
        ["contacts", "delete", ["Delete"], ["Backspace", "Delete"], false],
        ["contacts", "save", ["Ctrl+S"], ["Ctrl+S"], true],
        ["rules", "up", ["Alt+Up"], ["Alt+Up"], false],
        ["rules", "down", ["Alt+Down"], ["Alt+Down"], false],
        ["rules", "switch", ["Space"], ["Space"], false],
        ["rules", "edit", ["Enter"], ["Enter"], false],
        ["rules", "delete", ["Delete"], ["Backspace", "Delete"], false],
        ["rules", "save", ["Ctrl+S"], ["Ctrl+S"], true],
        // place keys: end
    ]
    readonly property var keyNumbers: ({
        "Backspace": Qt.Key_Backspace, "Delete": Qt.Key_Delete, "Enter": Qt.Key_Return, "Space": Qt.Key_Space, "Home": Qt.Key_Home,
        "Left": Qt.Key_Left, "Up": Qt.Key_Up, "Right": Qt.Key_Right, "Down": Qt.Key_Down, "PgUp": Qt.Key_PageUp,
        "PgDown": Qt.Key_PageDown, "F2": Qt.Key_F2
    })
    readonly property var heldNumbers: ({
        "Shift": Qt.ShiftModifier, "Ctrl": Qt.ControlModifier, "Alt": Qt.AltModifier, "Meta": Qt.MetaModifier
    })
    function keysAt(row: var): var {
        return system === "macos" ? row[3] : row[2]
    }
    function placeAction(place: string, key: int, modifiers: int): string {
        const pressed = key === Qt.Key_Enter ? Qt.Key_Return : key
        const isIt = keys => {
            // The key itself can be a plus.
            const at = keys.lastIndexOf("+", keys.length - 2)
            const name = keys.slice(at + 1)
            const held = at < 0 ? [] : keys.slice(0, at).split("+")
            return (keyNumbers[name] ?? name.charCodeAt(0)) === pressed
                && held.reduce((all, one) => all | heldNumbers[one], 0) === (modifiers & ~Qt.KeypadModifier)
        }
        return placeTable.find(row => row[0] === place && !row[4] && keysAt(row).some(isIt))?.[1] ?? ""
    }
    function placeKey(place: string, action: string): string {
        const row = placeTable.find(row => row[0] === place && row[1] === action)
        return row ? keysAt(row)[0] : ""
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
