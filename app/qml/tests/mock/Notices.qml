import QtQml

// A stand-in for the core's `Notices` (ARCHITECTURE §9.13) in the QML tests: what the main window reminds of.
QtObject {
    property bool mainWindow: true
    property string keyringText
    property string keyringAction: "Unlock…"
    property bool warnsOfQuestion: false
    property string repliesText
    property string repliesAction: "Turn off"
    property string keyText
    property string keyAction: "Save the backup…"
    property bool keyCanWait: true
    property bool askMailLinks: false
    property string waitingText
    property string linkCommand: "xdg-settings set default-url-scheme-handler mailto io.github.dogusp.my-mail.desktop"
    property bool teachKeys: false
    property var taughtKeys: [{ name: "Next and previous message", keys: ["Up", "Down"] },
                              { name: "Archive", keys: ["Backspace"] }, { name: "Reply", keys: ["Ctrl+R"] },
                              { name: "Search", keys: ["Ctrl+E"] }, { name: "Do anything, by name", keys: ["Ctrl+K"] }]

    signal repliesPageRequested()

    property var calls: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function leaveKeyring() {
        if (!warnsOfQuestion)
            return
        record("leaveKeyring")
        warnsOfQuestion = false
        keyringText = "Your system's keyring is locked, so my-mail can't sign in. What is on this computer can be read; changes are kept."
    }
    // The system's window was closed again.
    function actOnKeyring() {
        record("actOnKeyring")
        if (warnsOfQuestion) {
            warnsOfQuestion = false
            return
        }
        keyringText = "Still locked. Unlock the keyring when it suits you; until then no new mail comes."
    }
    function showReplies() {
        record("showReplies")
        repliesPageRequested()
    }
    function actOnReplies() {
        record("actOnReplies")
        if (repliesAction === "Show")
            repliesPageRequested()
        else
            repliesText = ""
    }
    function actOnKey() {
        record("actOnKey")
    }
    function keyLater() {
        record("keyLater")
        keyText = ""
    }
    function answerMailLinks() {
        record("answerMailLinks")
        askMailLinks = false
    }
    function copyLinkCommand() {
        record("copyLinkCommand")
    }
    function tryMailLink() {
        record("tryMailLink")
    }
    function keyUsed(commandId: string) {
        record("keyUsed " + commandId)
    }
    function gotIt() {
        record("gotIt")
        teachKeys = false
    }
}
