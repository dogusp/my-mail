import QtQml

// A stand-in for the core's `AddAccount` object (ARCHITECTURE §9.2) in the QML tests: the same properties,
// invokables and signals. `show()` puts a card up the way the core does, its state last; every call is recorded
// in `calls`, without the passwords' words. Its fixtures use only example addresses.
QtObject {
    property string state: "address"
    property string sign
    property string title: "Add an account"
    property string text
    property var words: []
    property string note
    property string busyText
    property string copyText
    property string details
    property var account: undefined
    property var steps: []
    property var lines: []
    property var choices: []
    property int choice: 0
    property var buttons: []
    property var links: []
    property bool hasPrimary: false
    property bool canGoBack: false
    property string fieldLabel
    property string fieldHint
    property string fieldProblem
    property var form: emptyForm
    property string wrongField
    property string address
    property string addressLabel: "Your email address"
    property string addressProblem
    readonly property var kinds: [
        { kind: "microsoft", name: "Microsoft", line: "365, Outlook.com" },
        { kind: "google", name: "Google", line: "Gmail, Workspace" },
        { kind: "yahoo", name: "Yahoo", line: "and AOL" },
        { kind: "icloud", name: "iCloud", line: "Apple" },
        { kind: "fastmail", name: "Fastmail", line: "" },
        { kind: "other", name: "Another server", line: "IMAP" }
    ]

    signal finished(string accountId)
    signal announcement(string text)
    signal opened()

    property var calls: []
    readonly property var emptyFields: ({ host: "", port: "", startTls: false, user: "", hostProblem: "",
                                          portProblem: "", userProblem: "", passwordProblem: "" })
    readonly property var emptyForm: ({ incoming: emptyFields, outgoing: emptyFields, same: true, passwordHint: "" })
    readonly property var parts: ["sign", "title", "text", "words", "note", "busyText", "copyText", "details", "account", "steps",
                                  "lines", "choices", "choice", "buttons", "links", "hasPrimary", "canGoBack",
                                  "fieldLabel", "fieldHint", "fieldProblem", "form", "wrongField", "addressProblem"]
    readonly property var blank: ({ sign: "", title: "", text: "", words: [], note: "", busyText: "", copyText: "", details: "",
                                    account: undefined, steps: [], lines: [], choices: [], choice: 0, buttons: [],
                                    links: [], hasPrimary: false, canGoBack: true, fieldLabel: "", fieldHint: "",
                                    fieldProblem: "", form: emptyForm, wrongField: "", addressProblem: "" })
    // Whose accounts have a password here.
    property list<string> withPassword: []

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

    // A card: what `card` leaves out is empty.
    function show(card: var) {
        for (const part of parts)
            this[part] = card[part] ?? blank[part]
        state = card.state
    }

    // The cards as the core builds them (adding_card.rs), by name.
    function put(name: string) {
        show(cards[name])
    }

    readonly property var cards: ({
        "address": { state: "address", title: "Add an account", canGoBack: false },
        "bad address": { state: "address", title: "Add an account", canGoBack: false, wrongField: "address",
                         addressProblem: "The end is missing: it looks like name@example.com." },
        "looking": { state: "looking", title: "Add an account",
                     busyText: "Looking for the mail settings of example.org…",
                     note: "my-mail asks only example.org itself, and never sends your address or a password for this.",
                     links: [{ action: "enter-servers", text: "Enter the servers myself" }],
                     buttons: [{ action: "cancel", text: "Cancel" }] },
        "how gmail": { state: "how-gmail", title: "How do you want to connect Gmail?", hasPrimary: true,
                       note: "Google lets an app sign in with one click only after it has checked it. That check takes weeks and is renewed every year.\nmy-mail hasn't been checked yet. Both ways here are Google's own and safe; they only take a few more steps.",
                       choices: [{ title: "With an app password", text: "The simple way: one page at Google, one password to copy." },
                                 { title: "With your own Google client", text: "A few more steps, done once. Needed for the calendar and contacts." }],
                       lines: [{ label: "Mail, labels and search", before: "", strong: "", state: "both", word: "App password: yes. Own client: yes." },
                               { label: "Calendar and contacts", before: "", strong: "", state: "own-client", word: "App password: no. Own client: yes." },
                               { label: "Automatic replies", before: "", strong: "", state: "own-client", word: "App password: no. Own client: yes." }],
                       buttons: [{ action: "continue", text: "Continue" }, { action: "cancel", text: "Cancel" }] },
        "app password": { state: "password", title: "Gmail needs an app password", hasPrimary: true,
                          text: "It is a password for my-mail alone. Your own Google password stays between you and Google.",
                          note: "No such page? Turn on 2-Step Verification first. With a work account or Advanced Protection there may be none: use your own Google client.",
                          steps: [step("Open Google’s app password page", "Sign in with the same Gmail address if it asks.", true, []),
                                  step("Type the name my-mail and press Create", "", false, ["my-mail"]),
                                  step("Copy the 16 letters and paste them here", "", false, [])],
                          fieldLabel: "App password", fieldHint: "•••• •••• •••• ••••",
                          links: [{ action: "open-page", text: "Turn on 2-Step Verification" },
                                  { action: "own-client", text: "Use your own Google client" }],
                          buttons: [{ action: "sign-in", text: "Add account" }, { action: "cancel", text: "Cancel" }] },
        "own client": { state: "own-client", title: "Make your own Google client", hasPrimary: true,
                        text: "Google wants every app registered. You register my-mail for yourself: free, for this one account, with no waiting.",
                        steps: [step("Open Google's page for personal use", "Sign in with the same address: only it can use the client.", true, []),
                                step("Choose Desktop app, accept the terms, press Continue", "", false, ["Desktop", "app,", "Continue"]),
                                step("Press Download JSON", "Google shows it only this once.", false, ["Download", "JSON"]),
                                step("Turn on the Gmail API", "On its page, press Enable. The same for Calendar and People, if you want them.", true, []),
                                step("Give my-mail the file", "", false, ["my-mail"])],
                        links: [{ action: "paste", text: "Paste the id and the secret instead" },
                                { action: "app-password", text: "Use an app password instead" }],
                        buttons: [{ action: "choose-file", text: "Choose the file…" }, { action: "cancel", text: "Cancel" }] },
        "others leave": { state: "others-leave", sign: "warning", title: "Your other calendars leave my-mail",
                          text: "This account's calendars and contacts come from dav.example.org. With your own Google client they come from Google. Nothing is deleted at dav.example.org, but my-mail doesn't show it in this account any more. 2 stars that are only on this computer go with them.",
                          buttons: [{ action: "cancel", text: "Cancel" }, { action: "set-up-anyway", text: "Set it up anyway…" }] },
        "not yet": { state: "not-yet", sign: "info", title: "Not just yet", hasPrimary: true,
                     text: "A mail is still on its way, or a change hasn't reached Gmail yet. my-mail changes nothing until that is done.",
                     note: "Nothing was changed. Your app password is still used.",
                     buttons: [{ action: "try-again", text: "Try again" }, { action: "cancel", text: "Cancel" }] },
        "not yet at the server": { state: "not-yet", sign: "info", title: "Not just yet", hasPrimary: true,
                                   text: "A change to your calendar or contacts hasn't reached dav.example.org yet. my-mail changes nothing until that is done.",
                                   note: "Nothing was changed. Your app password is still used.",
                                   buttons: [{ action: "try-again", text: "Try again" }, { action: "cancel", text: "Cancel" }] },
        "paste": { state: "paste-client", title: "Paste your Google client", hasPrimary: true,
                   text: "Both stand in the window Google shows after Continue, each with a copy button.",
                   buttons: [{ action: "use-pasted", text: "Continue" }, { action: "cancel", text: "Cancel" }] },
        "client ready": { state: "client-ready", sign: "ok", title: "Your Google client is ready", hasPrimary: true,
                          copyText: "1234567890-example.apps.googleusercontent.com",
                          text: "In your browser, Google now asks whether my-mail may:",
                          lines: ["read, sort and send your mail, so that you can do it here", "change your automatic reply",
                                  "read and change your calendar and contacts"].map(label => ({ label: label, before: "", strong: "", state: "", word: "" })),
                          note: "Leave every box ticked; what is unticked won't work here. Everything stays between Google and this computer: there is no server of ours, and nobody else reads it.",
                          links: [{ action: "own-client", text: "Change" }],
                          buttons: [{ action: "google", text: "Sign in with Google" }, { action: "cancel", text: "Cancel" }] },
        "at google": { state: "browser", title: "Finish signing in in your browser", busyText: "Waiting for Google…",
                       text: "Google's sign-in page is open in your browser. When it says you can close it, come back here; my-mail waits as long as you need.",
                       copyText: "https://accounts.google.com/o/oauth2/v2/auth?client_id=example",
                       links: [{ action: "google-page", text: "Didn't see a page? Open it again" },
                               { action: "copy", text: "Copy the link to use another browser" }],
                       buttons: [{ action: "cancel", text: "Cancel" }] },
        "browser failed": { state: "browser-failed", sign: "warning", title: "Couldn't open your browser",
                            text: "Open this link in any browser on this computer and sign in there:",
                            busyText: "Waiting for Google…", hasPrimary: true,
                            copyText: "https://accounts.google.com/o/oauth2/v2/auth?client_id=example",
                            buttons: [{ action: "google-page", text: "Try the browser again" }, { action: "cancel", text: "Cancel" }] },
        "needs admin": { state: "needs-admin", sign: "warning", title: "Your organisation needs to allow my-mail first",
                         text: "Only an administrator can do this. Nothing is wrong with your account. Send this to your IT team:",
                         copyText: "Hello, I would like to use my-mail, a free and open-source mail client, with my work account. Please mark this client as trusted under Security, API controls, App access control:\n1234567890-example.apps.googleusercontent.com\nThank you.",
                         hasPrimary: true,
                         buttons: [{ action: "copy", text: "Copy message" }, { action: "google", text: "Try again" }] },
        "known provider": { state: "password", title: "Your password for example.org", hasPrimary: true,
                            text: "my-mail knows this provider's servers. Nothing else is needed.",
                            fieldLabel: "Password for alex@example.org",
                            fieldHint: "With two-factor sign-in, most providers want an app password here: look for that word in your account's security settings.",
                            note: "The password stays in your system's keyring and goes only to example.org, always encrypted.",
                            links: [{ action: "enter-servers", text: "Change the servers" }],
                            buttons: [{ action: "sign-in", text: "Add account" }, { action: "cancel", text: "Cancel" }] },
        "confirm": { state: "confirm", title: "Is this your mail server?", hasPrimary: true,
                     text: "example.org says that its mail is at example.net. Go on only if you know that name: your password goes there.",
                     words: sentence("example.org says that its mail is at", ["example.net", "."], "Go on only if you know that name: your password goes there."),
                     lines: [{ label: "Incoming", before: "imap.", strong: "example.net", state: "encrypted", word: "Encrypted" },
                             { label: "Outgoing", before: "smtp.", strong: "example.net", state: "encrypted", word: "Encrypted" }],
                     fieldLabel: "Password for alex@example.org",
                     buttons: [{ action: "sign-in", text: "Add account" }, { action: "cancel", text: "Cancel" }] },
        "confirm two": { state: "confirm", title: "Is this your mail server?", hasPrimary: true,
                         text: "example.org says that its mail is at example.net and example.com. Go on only if you know both names: your password goes to both.",
                         words: sentence("example.org says that its mail is at", ["example.net", ""], "and", ["example.com", "."], "Go on only if you know both names: your password goes to both."),
                         lines: [{ label: "Incoming", before: "imap.", strong: "example.net", state: "encrypted", word: "Encrypted" },
                                 { label: "Outgoing", before: "smtp.", strong: "example.com", state: "encrypted", word: "Encrypted" }],
                         fieldLabel: "Password for alex@example.org",
                         buttons: [{ action: "sign-in", text: "Add account" }, { action: "cancel", text: "Cancel" }] },
        "not found": { state: "not-found", sign: "info", title: "No settings found for example.org", hasPrimary: true,
                       text: "example.org doesn't publish them. Two ways go on:",
                       choices: [{ title: "Ask Thunderbird's public list", text: "Its server learns the name example.org and your internet address. Your mail address isn't sent." },
                                 { title: "Enter the servers yourself", text: "They stand in your provider's help, under IMAP and SMTP." }],
                       buttons: [{ action: "ask-thunderbird", text: "Ask" }, { action: "enter-servers", text: "Enter…" },
                                 { action: "try-again", text: "Try again" }] },
        "inside network": { state: "inside-network", sign: "info", title: "This mail server is inside your network", hasPrimary: true,
                            text: "example.org says that its mail is at these names. Here they lead to a computer in the network you are in now, not on the internet.\nIn an office, over a VPN or with a server of your own, that can be right. In a café or a hotel it can be a trap, and my-mail can't tell the two apart. So it asks you to enter the server yourself.",
                            lines: [{ label: "Incoming", before: "imap.", strong: "example.org", state: "network", word: "your network" },
                                    { label: "Outgoing", before: "smtp.", strong: "example.org", state: "network", word: "your network" }],
                            note: "Nothing was sent to it, neither your password nor your address.",
                            buttons: [{ action: "enter-servers", text: "Enter the servers" }, { action: "try-again", text: "Try again" },
                                      { action: "cancel", text: "Cancel" }] },
        "by hand": { state: "by-hand", title: "Your mail servers", hasPrimary: true, form: servers(""),
                     note: "There is no choice without encryption: a password never travels in the open.",
                     buttons: [{ action: "use-servers", text: "Add account" }, { action: "cancel", text: "Cancel" }] },
        "other port": { state: "by-hand", title: "Your mail servers", hasPrimary: true,
                        form: servers("Nothing answers there. Port 587 does."), wrongField: "outgoing.port",
                        note: "There is no choice without encryption: a password never travels in the open.",
                        buttons: [{ action: "use-servers", text: "Add account" }, { action: "cancel", text: "Cancel" }] },
        "checking": { state: "checking", title: "Checking example.net…",
                      text: "The account is added only when both servers have let you in.",
                      lines: [{ label: "Encrypted connection", before: "", strong: "", state: "done", word: "encrypted" },
                              { label: "Incoming mail", before: "", strong: "", state: "done", word: "signed in" },
                              { label: "Outgoing mail", before: "", strong: "", state: "running", word: "signing in…" },
                              { label: "Your folders", before: "", strong: "", state: "waiting", word: "" }],
                      buttons: [{ action: "cancel", text: "Cancel" }] },
        "wrong password": { state: "wrong-password", title: "example.net didn't accept the password", hasPrimary: true,
                            text: "Check it and try once more. If you use two-factor sign-in, it may want an app password instead of your usual one.",
                            details: "imap.example.net:993\nNO [AUTHENTICATIONFAILED] Invalid credentials",
                            fieldLabel: "Password for alex@example.org", fieldProblem: "Not accepted for this user name",
                            wrongField: "password",
                            buttons: [{ action: "sign-in-again", text: "Try again" }, { action: "cancel", text: "Cancel" }] },
        "trust program": { state: "trust-program", sign: "lock", title: "Trust the mail program on this computer?", hasPrimary: true,
                           text: "127.0.0.1 is this computer: Proton Mail Bridge or something like it. It made its own certificate, so compare this with the one in its window:",
                           copyText: "SHA-256 7A:3F:91:0C:55:E2:18:B4:6D:A0:27:FC:83:1E:49:D6:72:0B:C8:35:9E:64:F1:2A:B7:08:5D:93:EC:41:76:AF",
                           note: "my-mail then accepts only this one. If it changes, you are asked again. For servers elsewhere this isn't offered.",
                           buttons: [{ action: "trust", text: "Trust it" }, { action: "cancel", text: "Cancel" }] },
        "already here": { state: "already-here", sign: "info", title: "This account is already in my-mail", hasPrimary: true,
                          account: { name: "Club", line: "club@example.org · Mail server", initials: "C" },
                          buttons: [{ action: "go-to-account", text: "Go to it" }, { action: "another", text: "Add another account" }] },
        "new password": { state: "new-password", title: "Your iCloud account needs a new password", hasPrimary: true,
                          text: "Apple no longer accepts the one my-mail has. This happens when you change your Apple password: it ends all app-specific passwords.",
                          steps: [step("Open your Apple Account", "account.apple.com", true, []),
                                  step("Go to Sign-In and Security, then App-Specific Passwords", "Generate one and name it my-mail.", false, []),
                                  step("Copy it and paste it here", "", false, [])],
                          fieldLabel: "App-specific password", fieldHint: "xxxx-xxxx-xxxx-xxxx",
                          note: "Your mail is still here. What you changed meanwhile waits and goes to the server afterwards.",
                          buttons: [{ action: "sign-in", text: "Continue" }, { action: "cancel", text: "Cancel" }] },
        "opening": { state: "opening", busyText: "Opening…", buttons: [{ action: "cancel", text: "Cancel" }] },
        "added": { state: "added", sign: "ok", title: "Getting your mail…", canGoBack: false,
                   text: "Signed in as Club <club@example.org>. The main window opens in a moment and fills as mail arrives.",
                   busyText: "Getting your folders…" }
    })

    function step(text: string, more: string, opens: bool, strong: var): var {
        return { text: text, more: more, opens: opens,
                 words: text.split(" ").map(word => ({ text: word, strong: strong.indexOf(word) >= 0 })) }
    }

    function servers(portProblem: string): var {
        const block = (host, port, problem) => ({ host: host, port: port, startTls: false, user: "alex@example.org",
            hostProblem: "", portProblem: problem, userProblem: "", passwordProblem: "" })
        return { incoming: block("imap.example.org", "993", ""), outgoing: block("smtp.example.org", "465", portProblem),
                 same: true, passwordHint: "" }
    }

    function open() {
        record("open")
        address = ""
        addressLabel = "Your email address"
        put("address")
    }
    function start(typed: string) {
        record("start " + typed)
        address = typed
        wrongField = ""
        addressProblem = ""
    }
    function chooseKind(kind: string, typed: string) {
        record("chooseKind " + kind + " " + typed)
        if (kind !== "microsoft" && kind !== "other")
            addressLabel = "Your " + kinds.find(one => one.kind === kind).name + " address"
    }
    function choose(index: int) {
        record("choose " + index)
        choice = index
    }
    function press(action: string, password: string) {
        record("press " + action + (password.length > 0 ? " with a password" : ""))
    }
    function useServers(incoming: var, outgoing: var, same: bool) {
        record("useServers " + [incoming, outgoing].map(one => one.host + ":" + one.port + (one.startTls ? " starttls " : " ")
            + one.user + (one.password.length > 0 ? " with a password" : "")).join(", ") + ", same " + same)
    }
    function useClient(id: string, secret: string) {
        record("useClient " + id + (secret.length > 0 ? " with a secret" : ""))
    }
    function useFile(url: string) {
        record("useFile " + url)
    }
    function openStep(step: int) {
        record("openStep " + step)
    }
    function back() {
        record("back")
        put("address")
    }
    function cancel() {
        record("cancel")
        put("address")
        finished("")
    }
    function changeServersOf(accountId: string) {
        record("changeServersOf " + accountId)
        put("by hand")
        opened()
    }
    function signInWord(accountId: string): string {
        return withPassword.indexOf(accountId) >= 0 ? "Enter password" : "Sign in again"
    }
    function copy() {
        record("copy")
    }
    function copyDetails() {
        record("copyDetails")
    }
}
