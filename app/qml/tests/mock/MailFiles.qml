import QtQml

// A stand-in for the core's `MailFiles` (ARCHITECTURE §9.16) in the QML tests: the page Import and export, and the steps of bringing mail in,
// with the words of DESIGN §3.43. `show` puts a step on screen; what is pressed is only written down.
QtObject {
    id: files

    property string step
    property string title
    property string text
    property string sign
    property string busy
    property real progress: -1
    property string problem
    property bool isStarting: false
    property var notes: []
    property var lines: []
    property var steps: []
    property string message
    property string details
    property var buttons: []
    property bool canGoBack: false
    property var places: []
    property list<string> accounts
    property int account: -1
    property list<string> folders
    property int folder: -1
    property string question

    signal announcement(string text)
    signal signInRequested(string accountId)
    signal permissionRequested(string accountId, string what)
    signal folderOpened()

    property var calls: []
    property var lists: ({})

    readonly property var meanings: ["Ordinary folder", "Deleted mail", "Junk", "Sent mail", "Drafts", "Starred", "Not read", "Only a sign"]
    readonly property string note: "Mail that was deleted or junk is left out, whatever other labels it has, unless you tick it in the next step. A wrong answer here can leave out mail you want."

    function button(id: string, text: string, primary = false, enabled = true, link = false): var {
        return { id: id, text: text, primary: primary, enabled: enabled, link: link }
    }

    function record(call: string) {
        calls = calls.concat([call])
    }

    function put(list: string, rows: var) {
        lists = Object.assign({}, lists, { [list]: rows })
    }

    function folderRows(): var {
        return [["Inbox", "21,870", 0, 1], ["Projects", "9,120", 1, 2], ["Travel", "312", 1, 0], ["Sent", "14,022", 0, 2],
                ["Deleted", "326", 0, 0], ["Offers", "1", 0, 2]].map(
            ([name, note, indent, value]) => ({ name: name, note: note, indent: indent, value: value, sign: "folder",
                                                spoken: name + ", " + note + (note === "1" ? " message" : " messages") }))
            .concat([{ name: "Calendar", note: "1,204 events", indent: 0, value: 2, sign: "calendar", spoken: "Calendar, 1,204 events" },
                     { name: "Contacts", note: "312", indent: 0, value: 2, sign: "people", spoken: "Contacts, 312 contacts" }])
    }

    function labelRows(): var {
        return [["Bin", 1, true], ["Oddments", 0, false], ["Post", 3, true], ["Brewery", 0, true]].map(
            ([name, value, known]) => ({ name: name, value: value, current: meanings[value], choices: meanings.map(
                                             (one, at) => known && at === value ? one + " (my-mail's guess)" : one),
                                         note: known ? "326 messages" : "12 messages · my-mail doesn't know this one",
                                         spoken: name + ", 326 messages. " + meanings[value] + "." }))
    }

    readonly property var faces: ({
        "": {},
        "looking": { title: "old-mail.pst", busy: "Looking through the file…", progress: 0.4, buttons: [button("close", "Cancel")] },
        "password": { title: "old-mail.pst has a password",
                      text: "Your company, or the program that made the file, gave you the password.",
                      notes: [{ sign: "info", title: "", text: "my-mail doesn't keep it. After a restart it asks for it again.", act: "", actText: "" }],
                      buttons: [button("continue", "Continue", true), button("close", "Cancel")] },
        "labels": { title: "What do these labels mean?",
                    text: "This file is from Gmail, in a language my-mail doesn't know for certain. Its guesses are filled in. Please check them.",
                    notes: [{ sign: "warning", title: "", text: note, act: "", actText: "" }],
                    buttons: [button("continue", "Continue", true), button("close", "Cancel")] },
        "what": { title: "What is in old-mail.pst", text: "48,536 messages from 2011 to 2024, 6.2 GB",
                  message: "Tasks, notes and the journal in this file are not brought in.\nCompare the numbers with your old program.",
                  buttons: [button("continue", "Continue", true), button("close", "Cancel")] },
        "things": { title: "Where to?", text: "A new folder. The folders of the file come below it.", canGoBack: true,
                    accounts: ["Work", "Personal"], account: 0, folders: ["Imported from old-mail", "Inbox", "Travel"], folder: 0,
                    places: [{ sign: "folder", text: "Mail into the folder “Imported from old-mail”" },
                             { sign: "calendar", text: "Events into a new calendar of that name" },
                             { sign: "people", text: "Contacts into a new group of that name" }],
                    message: "Everything comes in as read, with its old date. Rules and notifications leave it alone. Messages that are in other folders of this account already come in again.",
                    notes: [{ sign: "info", title: "", act: "", actText: "",
                              text: "6.2 GB go to Microsoft. That takes hours, and room in your account: 31 GB are free." },
                            { sign: "info", title: "", act: "", actText: "",
                              text: "Nobody gets an invitation. Microsoft would write to the guests, so meetings come in without them; their names stand in the description." }],
                    buttons: [button("start", "Bring in", true), button("close", "Cancel")] },
        "events": { title: "Where to?", canGoBack: true, accounts: ["Work", "Personal"], account: 1,
                    places: [{ sign: "calendar", text: "Events into the calendar “Imported from rowing”" }],
                    notes: [{ sign: "info", title: "", act: "", actText: "", text: "Nobody gets an invitation." }],
                    buttons: [button("start", "Bring in", true), button("close", "Cancel")] },
        "where": { title: "Where to?", canGoBack: true, text: "A new folder. The folders of the file come below it.",
                   accounts: ["Work", "Personal"], account: 0,
                   folders: ["Imported from old-mail", "Inbox", "Travel"], folder: 0,
                   message: "Everything comes in as read, with its old date. Rules and notifications leave it alone. Messages that are in other folders of this account already come in again.",
                   notes: [{ sign: "clock", title: "This takes about 100 days",
                             text: "46 GB go to Google, and my-mail can bring in about 450 MB a day there. Mail works as usual meanwhile. my-mail goes on by itself whenever it runs.",
                             act: "back", actText: "Choose fewer folders" }],
                   buttons: [button("start", "Bring in 48,210", true), button("close", "Cancel")] },
        "asking": { title: "Where to?" },
        "not-allowed": { title: "Microsoft doesn't let my-mail bring in old mail yet", sign: "warning",
                         text: "This is usually because IMAP is switched off.", busy: "Nothing has been brought in yet.",
                         details: "NO AUTHENTICATE failed.",
                         steps: [{ text: "Open Outlook.com's page “Forwarding and IMAP”", opens: true,
                                   words: [{ text: "Open Outlook.com's page", strong: false }, { text: "“Forwarding and IMAP”", strong: true }],
                                   more: "Sign in as alex@example.org if it asks." },
                                 { text: "Press Save", opens: false, words: [{ text: "Press", strong: false }, { text: "Save", strong: true }], more: "" }],
                         buttons: [button("start", "Try again", true), button("close", "Cancel")] },
        "company": { title: "Microsoft doesn't let my-mail bring in old mail yet", sign: "warning",
                     text: "This is usually because IMAP is switched off.", busy: "Nothing has been brought in yet.",
                     message: "Hello, I would like to bring old mail into my mailbox alex.morgan@example.com with my-mail.",
                     buttons: [button("copy", "Copy message", true), button("start", "Try again"), button("close", "Cancel"),
                               button("back", "Choose another account")] },
        "result": { title: "old-mail.pst is in",
                    lines: [{ sign: "check", text: "48,210 messages are in Work, under “Imported from old-mail”.", more: "" },
                            { sign: "warning", text: "my-mail isn't sure whether 5 messages arrived.", more: "Keep your file until you have looked." }],
                    notes: [{ sign: "info", title: "", text: "Until 23 January you can take out what came in.", act: "remove", actText: "Remove them…" }],
                    buttons: [button("open-folder", "Open the folder", true), button("save-list", "Save the list…"),
                               button("close", "Close", false, true, true)] },
        "refused": { title: "takeout.zip", sign: "info", text: "This file is packed. Unpack it, then choose the folder.",
                     buttons: [button("folder", "Choose a folder…", true), button("close", "Close")] }
    })

    // "company" is the step "not-allowed" of an account of an organisation; "things" and "events" are "where" with more than mail, and without any.
    function show(name: string) {
        const blank = { title: "", text: "", sign: "", busy: "", progress: -1, problem: "", isStarting: false, notes: [], lines: [], steps: [],
                        message: "", details: "", buttons: [], canGoBack: false, places: [], accounts: [], account: -1, folders: [], folder: -1, question: "" }
        const face = Object.assign(blank, faces[name])
        for (const part in face)
            files[part] = face[part]
        put("folders", name === "what" ? folderRows() : [])
        put("labels", name === "labels" ? labelRows() : [])
        put("losses", name === "result" ? [{ name: "Inbox · 3 March 2014 · text missing" }, { name: "Not missing, only noticed", heading: true },
                                           { name: "Sent · a second label" }] : [])
        step = name === "company" ? "not-allowed" : name === "things" || name === "events" ? "where" : name
    }

    function act(id: string) {
        record("act " + id)
        if (id === "remove")
            question = "48,210 messages from old-mail.pst are deleted in Work for good. Your file isn't changed. What you moved, flagged, answered, forwarded or put into a category stays."
        else if (id === "close" && step.length > 0)
            show("")
    }
    function actOn(key: string, id: string) {
        record("actOn " + key + " " + id)
    }
    function close() {
        record("close")
        show("")
    }
    function unlock(password: string) {
        record("unlock " + password)
    }
    function want(row: int) {
        record("want " + row)
        put("folders", lists.folders.map((one, at) => at === row ? Object.assign({}, one, { value: one.value === 2 ? 0 : 2 }) : one))
    }
    function mean(row: int, choice: int) {
        record("mean " + row + " " + choice)
        put("labels", lists.labels.map((one, at) => at === row ? Object.assign({}, one, { value: choice, current: meanings[choice] }) : one))
    }
    function selectAccount(index: int) {
        record("selectAccount " + index)
        account = index
    }
    function selectFolder(index: int) {
        record("selectFolder " + index)
        folder = index
    }
    function answer(remove: bool) {
        record("answer " + remove)
        question = ""
        if (remove)
            show("")
    }
    function moreLosses() {
        record("moreLosses")
    }
    function canDrop(urls: list<string>, row: int): bool {
        return row > 0 && urls.length > 0 && urls.every(url => url.endsWith(".eml"))
    }
    function dropText(urls: list<string>, row: int): string {
        return "Bring " + urls.length + " messages into Travel"
    }
    function dropOn(urls: list<string>, row: int) {
        record("dropOn " + urls.length + " " + row)
    }
    function refresh() {
        record("refresh")
    }
}
