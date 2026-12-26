import QtQml

// A stand-in for the core's `AccountPage` object (ARCHITECTURE §9.2) in the QML tests: a mail server's page.
QtObject {
    property bool shown: false
    property string title
    property string line
    property var works: []
    property var rows: []
    property var notice: ({ title: "", text: "", action: "", button: "" })
    property var question: ({ title: "", text: "", act: "" })
    property string problem
    property string details
    property var labels: []
    property string labelsEmpty
    property bool contactsOffered: false
    property bool contactsShown: false

    signal wanted(string accountId)

    property var calls: []

    function row(action: string, title: string, line: string, more: var): var {
        return Object.assign({ action: action, title: title, line: line, button: "Change…", warning: false,
                               control: "button", value: "", checked: false, choices: [] }, more ?? {})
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
    // An app password at Gmail; `asks`: with a calendar and contacts of one's own beside it.
    function appPassword(asks: bool) {
        notice = { title: "Your own Google client adds the calendar, contacts and automatic replies.", action: "own-client",
                   button: "Set it up…", text: "Your mail here stays as it is." }
        question = asks ? { title: "Your other calendars leave my-mail", act: "Set it up anyway…",
                            text: "This account's calendars and contacts come from dav.example.org. With your own Google client they come from Google. Nothing is deleted at dav.example.org, but my-mail doesn't show it in this account any more. 2 stars that are only on this computer go with them." }
                        : { title: "", text: "", act: "" }
    }
    // Its calendar server doesn't say who sends the invitations.
    function undecided() {
        rows = rows.concat([row("invitations", "Invitations", "This server doesn't say who sends them.",
                                { control: "choice", button: "", value: "Ask each time",
                                  choices: ["Ask each time", "By mail from my-mail", "Tell nobody"] })])
    }
    function choose(action: string, index: int) {
        record("choose " + action + " " + index)
        rows = rows.map(one => one.action === action ? Object.assign({}, one, { value: one.choices[index] }) : one)
    }
    function press(action: string) {
        record("press " + action)
    }
    function setContactsShown(shown: bool) {
        record("setContactsShown " + shown)
        contactsShown = shown
    }
    function rename(name: string) {
        record("rename " + name)
    }
    function check(action: string, checked: bool) {
        record("check " + action + " " + checked)
    }
    // Gmail, by one's own client.
    function gmail() {
        title = "Personal"
        line = "alex@example.net · Gmail"
        rows = [row("name", "Your name", "What others see as the sender.", { control: "text", button: "", value: "Alex Morgan" }),
                row("sign-in", "Sign-in", "With your own Google client"),
                row("labels", "Labels in the folder list", "4 labels, 3 shown", { button: "Choose…" })]
        findLabels("")
    }
    property var allLabels: [["Family", 0, "green", true], ["Receipts", 0, "orange", true], ["Travel", 0, "blue", true],
                             ["Travel/Norway", 1, "", false]]
    property string labelQuery
    function findLabels(text: string) {
        record("findLabels " + text)
        labelQuery = text
        labels = allLabels.filter(([name]) => name.toLowerCase().includes(text.toLowerCase()))
                          .map(([name, depth, colour, isShown]) => ({
                              name: text.length > 0 ? name : name.split("/").pop(), depth: text.length > 0 ? 0 : depth,
                              label: true, colour: colour, shown: isShown, marks: "", spokenName: name }))
        labelsEmpty = labels.length === 0 ? "No label matches “" + text + "”." : ""
    }
    function toggleLabel(row: int) {
        record("toggleLabel " + row)
        const name = labels[row].spokenName
        allLabels = allLabels.map(one => one[0] === name ? [one[0], one[1], one[2], !one[3]] : one)
        const query = labelQuery
        const before = calls
        findLabels(query)
        calls = before
    }
    function showLabels(shown: bool) {
        record("showLabels " + shown)
        const listed = labels.map(one => one.spokenName)
        allLabels = allLabels.map(one => listed.includes(one[0]) ? [one[0], one[1], one[2], shown] : one)
        const before = calls
        findLabels(labelQuery)
        calls = before
    }
    function close() {
        record("close")
        shown = false
    }
}
