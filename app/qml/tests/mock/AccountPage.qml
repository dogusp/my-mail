import QtQml

// A stand-in for the core's `AccountPage` object (ARCHITECTURE §9.2) in the QML tests: a mail server's page.
QtObject {
    property bool shown: false
    property string title
    property string line
    property var works: []
    property var rows: []
    property string problem
    property string details

    property var calls: []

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
        rows = [{ action: "servers", title: "Servers and password", line: "imap and smtp at mail.example.org, encrypted" },
                { action: "folders", title: "Folders", line: "Sent mail in Gesendet, deleted mail in Papierkorb" },
                { action: "", title: "A copy of what you send", line: "Put one into Sent: my-mail found out that this server keeps none." }]
        shown = true
    }
    function press(action: string) {
        record("press " + action)
    }
    function close() {
        record("close")
        shown = false
    }
}
