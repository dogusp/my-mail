import QtQml.Models

// A stand-in for the core's `Outbox` (ARCHITECTURE §9.7): the messages that wait to go out, and the
// one shown. The people and words are the approved board's.
ListModel {
    id: model

    property string countText
    property int currentRow: -1
    property string kind
    property string subject
    property string sender: "Alex Morgan"
    property string address: "alex.morgan@example.com"
    property string initials: "AM"
    property string recipients
    property string problemTitle
    property string problemText
    // A mail about a meeting is no draft.
    property bool canEdit: true
    property bool hasPrimary: false
    property real progress: -1
    property list<string> actions: []
    property list<string> actionTexts: []
    property bool asksPassphrase: false
    property bool unlocking: false
    property string passphrasePiece
    property string passphraseProblem
    property string bodyText

    property bool shown: false

    property var calls: []

    signal announcement(string text)

    function record(call: string) {
        calls = calls.concat([call])
    }

    function open() {
        record("open")
        shown = true
    }

    function openRow(row: int) {
        record("openRow " + row)
        selectRow(row)
    }

    function selectRow(row: int) {
        record("selectRow " + row)
        currentRow = row
        if (row < 0 || row >= count)
            return
        const item = get(row)
        kind = item.kind
        subject = item.subject
        recipients = "to " + item.person + " · Today " + item.time
        bodyText = "Hi,\n\nhere is what we talked about on Tuesday. Tell me if something is missing.\n\nAlex"
        progress = kind === "files" ? 0.62 : -1
        const states = {
            unsure: ["my-mail isn't sure this was sent",
                     "The connection broke while Microsoft was taking it, and it isn't in Sent Items. If it did go out, sending it again delivers it twice.",
                     { look: "Look in Sent Items again", again: "Send again", sent: "It was sent, remove it" }],
            failed: ["Couldn't send this message",
                     "It is 41 MB and Work allows 35 MB. Nobody has received it yet. Remove a file, or send it in two parts.",
                     { edit: "Edit and send", again: "Try again" }],
            "sign-in": ["Work needs you to sign in again", "This message goes by itself after that.",
                        { "sign-in": "Sign in again" }],
            offline: ["Waiting for the connection", "It goes by itself when you're back online, also after a restart.", {}],
            files: ["Waiting for photos.zip", "11.4 of 18.4 MB are up. The message goes when it is done.",
                    { "without-file": "Send without the file" }]
        }
        const [title, text, offered] = states[kind]
        problemTitle = title
        problemText = text
        hasPrimary = kind !== "files" && Object.keys(offered).length > 0
        actions = Object.keys(offered)
        actionTexts = Object.values(offered)
    }

    function unlock(passphrase: string, kept: bool) {
        record("unlock " + passphrase.length + " " + kept)
    }
    function act(action: string) {
        record("act " + action)
    }

    function item(changes: var): var {
        const row = Object.assign({ section: "Needs you", person: "Tom Becker", initials: "TB",
                                    subject: "Offer for the workshop", time: "09:41", kind: "unsure",
                                    stateText: "Not sure whether it was sent" }, changes)
        row.spokenName = row.person + ". " + row.subject + ". " + row.stateText + ". " + row.time + "."
        return row
    }

    function fill() {
        clear()
        append(item({}))
        append(item({ person: "Site team", initials: "ST", subject: "Site plan", time: "09:20", kind: "failed",
                      stateText: "Couldn't send: too large for Work" }))
        append(item({ section: "Goes by itself", person: "Priya Nair", initials: "PN", subject: "Re: Deploy window",
                      time: "09:51", kind: "offline", stateText: "Waiting for the connection" }))
        append(item({ section: "Goes by itself", person: "Aiko Kimura", initials: "AK", subject: "Photos from Tuesday",
                      time: "09:49", kind: "files", stateText: "Waiting for photos.zip, 62%" }))
        countText = "4 messages"
    }
}
