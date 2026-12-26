import QtQml

// A stand-in for the core's `MailStatus` (ARCHITECTURE §9.3) in the QML tests: the status bar's
// words, as the core writes them for each state.
QtObject {
    property string state: "synced"
    property string text: "Synced just now"
    property string folderText: "Inbox · 214 messages, 7 unread"
    property string waitingText
    property string waitingTip
    property string outboxText
    property string hint
    property string signInAccount
    property string ageText
    property string importText

    signal announcement(string text)

    function ageSeen() {
        ageText = ""
    }

    function show(name: string) {
        const words = {
            "synced": "Synced just now",
            "syncing": "Syncing…",
            "offline": "Offline · changes are kept and sync when you're back",
            "problem": "my-mail couldn't save mail on this computer",
            "slow": "Microsoft is slow to answer · trying again in 1 min",
            "needs-sign-in": "Work needs you to sign in again",
            "first-load": "Getting your mail…"
        }
        state = name
        text = words[name]
        signInAccount = name === "needs-sign-in" ? "a1" : ""
        folderText = name === "first-load" ? "" : "Inbox · 214 messages, 7 unread"
    }
}
