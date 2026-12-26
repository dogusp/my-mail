import QtQml

// A stand-in for the core's `Preferences` (ARCHITECTURE §9.13) in the QML tests: Settings → Appearance
// and Settings → Mail.
QtObject {
    property int theme: 0
    readonly property string themeNote: ["Your desktop is dark now, and my-mail follows it.",
        "my-mail stays light, whatever your desktop does.", "my-mail stays dark, whatever your desktop does."][theme]
    property list<string> accentNames: ["System", "Blue", "Purple", "Pink", "Red", "Orange", "Yellow", "Green",
        "Graphite"]
    // The light theme's.
    property list<string> accentColours: ["", "#0088ff", "#cb30e0", "#ff2d55", "#ff383c", "#ff8d28", "#ffcc00",
        "#34c759", "#8e8e93"]
    property int accent: 1
    readonly property string accentNote: accent === 0 ? "From your desktop" : accentNames[accent]
    property int density: 0
    property int textSize: 100
    readonly property int textSmallest: 90
    readonly property int textLargest: 150
    readonly property int textStep: 10
    property string textSizeText: "100%"
    property bool canTextShrink: true
    property bool canTextGrow: true
    property int motion: 0
    property bool darkMessages: true
    property bool desktopTitleBar: false
    property bool canUseDesktopTitleBar: true

    property bool conversations: true
    property bool previews: true
    property int markRead: 0
    property int afterMove: 0
    property list<string> focusedAccounts: ["Work", "Personal"]
    property list<string> focusedAddresses: ["alex.morgan@example.com", "alex.morgan@example.org"]
    property list<bool> focusedOn: [true, false]
    property string sendersText: "3 people or addresses"
    property int keepFor: 1
    property string keepText: "Newer mail opens without a connection."
    property string spaceText: "Work 1.2 GB · Personal 320 MB · 48 GB free on this disk"
    property string spaceWarning
    property bool canFreeSpace: true

    property var calls: []
    // The Mail page is seen.
    property bool seen: false

    function open() {
        seen = true
    }
    function close() {
        seen = false
    }

    function record(call: string) {
        calls = calls.concat([call])
    }

    function setTheme(index: int) {
        record("setTheme " + index)
        theme = index
    }
    function setAccent(index: int) {
        record("setAccent " + index)
        accent = index
    }
    function setDensity(index: int) {
        record("setDensity " + index)
        density = index
    }
    function stepTextSize(step: int) {
        record("stepTextSize " + step)
        textSize += textStep * step
        textSizeText = textSize + "%"
    }
    function setMotion(index: int) {
        record("setMotion " + index)
        motion = index
    }
    function setDarkMessages(on: bool) {
        record("setDarkMessages " + on)
        darkMessages = on
    }
    function setDesktopTitleBar(on: bool) {
        record("setDesktopTitleBar " + on)
        desktopTitleBar = on
    }
    function setConversations(on: bool) {
        record("setConversations " + on)
        conversations = on
    }
    function setPreviews(on: bool) {
        record("setPreviews " + on)
        previews = on
    }
    function setMarkRead(index: int) {
        record("setMarkRead " + index)
        markRead = index
    }
    function setAfterMove(index: int) {
        record("setAfterMove " + index)
        afterMove = index
    }
    function setFocused(account: int, on: bool) {
        record("setFocused " + account + " " + on)
        focusedOn = focusedOn.map((was, at) => at === account ? on : was)
    }
    function setKeepFor(index: int) {
        record("setKeepFor " + index)
        keepFor = index
    }
    function freeSpace() {
        record("freeSpace")
    }
}
