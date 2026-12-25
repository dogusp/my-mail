import QtQml

// A stand-in for the core's `AccountPage` object (ARCHITECTURE §9.2) in the QML tests: a mail server's page.
QtObject {
    property bool shown: false
    property string title
    property string line
    property var works: []
    property var rows: []
    property var notice: ({ title: "", text: "", action: "", button: "" })
    property string problem
    property string details

    signal wanted(string accountId)

    property var calls: []

    function row(action: string, title: string, line: string, more: var): var {
        return Object.assign({ action: action, title: title, line: line, button: "Change…", warning: false,
                               control: "button", value: "", checked: false }, more ?? {})
    }

    function record(call: string) {
        calls = calls.concat([call])
    }

    function open(accountId: string) {
        record("open " + accountId)
        title = "Club"
        line = "club@example.org · Mail server · mail.example.org"
        works = [["Mail, folders and flags", true], ["Search on the server", true], ["New mail at once", true],
                 ["Focused and Other", false], ["Automatic replies", false], ["Calendar and contacts", false]]
                .map(([text, can]) => ({ text: text, works: can }))
        rows = [row("name", "Your name", "What others see as the sender.", { control: "text", button: "", value: "Club" }),
                row("servers", "Servers and password", "imap and smtp at mail.example.org, encrypted"),
                row("folders", "Folders", "Sent mail in Gesendet, deleted mail in Papierkorb"),
                row("sent-copy", "A copy of what you send", "my-mail found out that this server keeps none.",
                    { control: "check", button: "", value: "Put one into Sent", checked: true }),
                row("calendar", "Calendar", "At dav.example.net, with a password of its own"),
                row("contacts", "Contacts", "example.org names a server for them. Is it yours?",
                    { button: "Look at it…", warning: true })]
        shown = true
    }
    // Nobody has looked at the guesses.
    function guess() {
        notice = { title: "Which folder is which?", action: "folders", button: "Look at them…",
                   text: "The server doesn't say. my-mail guessed for sent mail, drafts, deleted mail and junk, and nobody has looked at it yet." }
    }
    function press(action: string) {
        record("press " + action)
    }
    function rename(name: string) {
        record("rename " + name)
    }
    function check(action: string, checked: bool) {
        record("check " + action + " " + checked)
    }
    function close() {
        record("close")
        shown = false
    }
}
