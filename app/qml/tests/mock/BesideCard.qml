import QtQml

// A stand-in for the core's `BesideCard` object (ARCHITECTURE §9.2) in the QML tests. `show()` puts a card up; every
// call is recorded in `calls`, without the passwords' words.
QtObject {
    property bool shown: false
    property string state
    property string sign
    property string title
    property string text
    property var words: []
    property string note
    property string busyText
    property string details
    property var lines: []
    property var buttons: []
    property var links: []
    property string fieldLabel
    property string fieldProblem
    property string user
    property var form: blank.form
    property bool canGoBack: false

    property var calls: []
    readonly property var blank: ({ state: "", sign: "", title: "", text: "", words: [], note: "", busyText: "", details: "",
                                    lines: [], buttons: [], links: [], fieldLabel: "", fieldProblem: "", user: "",
                                    canGoBack: false,
                                    form: { label: "", hasBoth: false, address: "", user: "", problem: "",
                                            contactsProblem: "" } })

    // Plain text, and names that stand out with what follows them.
    function sentence(...parts) {
        return parts.map(part => typeof part === "string"
                                 ? part.split(" ").map(word => ({ text: word, strong: false, after: "" }))
                                 : [{ text: part[0], strong: true, after: part[1] }])
                    .reduce((all, words) => all.concat(words), [])
    }

    function record(call: string) {
        calls = calls.concat([call])
    }

    // The cards as the core builds them (beside_view.rs), by name.
    function show(name: string) {
        const server = label => ({ label: label, before: "dav.", strong: "example.net", state: "encrypted", word: "Encrypted" })
        const cards = {
            "confirm": { title: "Are your calendar and contacts here?",
                         text: "example.org says that they are at dav.example.net. Go on only if you know that name: the password of your mail goes there.",
                         words: sentence("example.org says that they are at", ["dav.example.net", "."],
                                         "Go on only if you know that name: the password of your mail goes there."),
                         note: "Nothing was sent there yet. Your mail works either way.",
                         lines: [server("Calendar"), server("Contacts")],
                         buttons: [{ action: "use", text: "Use dav.example.net" }, { action: "leave", text: "Don't use it" }],
                         links: [{ action: "enter", text: "Enter another server" }] },
            "password": { title: "dav.example.net wants its own password",
                          text: "It didn't accept the password of your mail. Some providers want an app password for the calendar and contacts: look for that word in your account's security settings.",
                          note: "The password stays in your system's keyring and goes only to dav.example.net, always encrypted.",
                          fieldLabel: "Password for dav.example.net", user: "club@example.org",
                          buttons: [{ action: "connect", text: "Connect" }, { action: "close", text: "Not now" }],
                          links: [{ action: "enter", text: "Change the server" }] },
            "servers": { title: "Your calendar and contacts", canGoBack: true,
                         text: "The names stand in your provider's help, under CalDAV and CardDAV.",
                         note: "There is no choice without encryption: a password never travels in the open.",
                         form: { label: "Calendar server (CalDAV)", hasBoth: true, address: "", user: "", problem: "",
                                 contactsProblem: "" },
                         buttons: [{ action: "connect", text: "Connect" }, { action: "close", text: "Cancel" }] },
            "problem": { title: "my-mail can't be sure this is your server", sign: "negative",
                         text: "Nobody this computer knows vouches for its certificate. If the server is your company's, ask your IT team.",
                         note: "Nothing was sent.", details: "the certificate has expired",
                         buttons: [{ action: "try-again", text: "Try again" }, { action: "close", text: "Cancel" }],
                         links: [{ action: "enter", text: "Enter another server" }] }
        }
        const card = Object.assign({}, blank, cards[name])
        // In the core's order.
        for (const part of ["sign", "title", "text", "words", "note", "busyText", "details", "lines", "buttons", "links", "user",
                            "form", "fieldLabel", "fieldProblem", "canGoBack"])
            this[part] = card[part]
        state = name
        shown = true
    }

    function press(action: string) {
        record("press " + action)
    }
    function signIn(user: string, password: string) {
        record("signIn " + user + (password.length > 0 ? " with a password" : ""))
    }
    function connectTo(address: string, user: string, password: string) {
        record("connectTo " + address + " " + user + (password.length > 0 ? " with a password" : ""))
    }
    function connectApart(address: string, user: string, password: string, contactsAddress: string, contactsUser: string, contactsPassword: string) {
        record("connectApart " + address + " " + user + (password.length > 0 ? " with a password" : "") + ", " + contactsAddress
               + " " + contactsUser + (contactsPassword.length > 0 ? " with a password" : ""))
    }
    function back() {
        record("back")
    }
    function close() {
        record("close")
        shown = false
    }
    function copyDetails() {
        record("copyDetails")
    }
}
