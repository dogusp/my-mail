import QtQml

// A stand-in for the core's `Notices` (ARCHITECTURE §9.13) in the QML tests: what the main window reminds of.
QtObject {
    property bool mainWindow: true
    property string repliesText
    property string repliesAction: "Turn off"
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
