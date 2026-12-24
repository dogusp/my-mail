import QtQml

// A stand-in for the core's `FolderRoles` object (ARCHITECTURE §9.2) in the QML tests: the folders of a server that
// names none of them.
QtObject {
    property bool shown: false
    property bool busy: false
    property bool canConfirm: true
    property string problem
    property var rows: [
        { label: "Sent mail", choices: ["Entwürfe", "Gesendet", "Papierkorb", "Make a new one: Sent"], choice: 1, problem: "" },
        { label: "Drafts", choices: ["Entwürfe", "Gesendet", "Papierkorb", "Make a new one: Drafts"], choice: 0, problem: "" },
        { label: "Deleted mail", choices: ["Entwürfe", "Gesendet", "Papierkorb", "Make a new one: Deleted"], choice: 2, problem: "" },
        { label: "Junk", choices: ["Entwürfe", "Gesendet", "Papierkorb", "Make a new one: Junk"], choice: 3, problem: "" },
        { label: "Archive", choices: ["Entwürfe", "Gesendet", "Papierkorb", "Make a new one: Archive"], choice: 3, problem: "" }
    ]

    property var calls: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function open(accountId: string) {
        record("open " + accountId)
        shown = true
    }
    function choose(row: int, choice: int) {
        record("choose " + row + " " + choice)
        rows = rows.map((one, index) => index === row ? Object.assign({}, one, { choice: choice }) : one)
    }
    function confirm() {
        record("confirm")
        shown = false
    }
    function close() {
        record("close")
        shown = false
    }
}
