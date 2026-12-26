import QtQml

// A stand-in for the core's `Replies` (ARCHITECTURE §9.13) in the QML tests: Settings → Automatic replies. It
// answers as Microsoft would, at once; `show` plays the states of the board.
QtObject {
    id: replies

    property list<string> accountTitles: ["Work", "Personal"]
    property list<bool> accountsOn: [false, false]
    property int account: 0
    property string state: "form"
    property string pageTitle
    property string pageNote
    property string pageAction
    property string notice
    property string noticeKind: "info"
    property string noticeAction
    property int mode: 0
    property string modeNote: notes[mode]
    property string fromDay: "Fri 18 December 2026"
    property string fromTime: "17:00"
    property string untilDay: "Mon 4 January 2027"
    property string untilTime: "08:00"
    property string dateProblem
    property string zoneText: "Berlin time (UTC+1)"
    property var day: null
    property var times: null
    property var zones: null
    property list<string> textNames: ["Your organisation", "Everyone else"]
    property int text: 0
    property string html: texts[0]
    property int audience: 0
    property string unheardText
    property string narrowedText
    property bool canCopyOther: true
    property string textMissing
    property string saveText
    property bool canSave: false
    property bool canDiscard: false
    property bool saving: false
    property string footText: "Every app that uses this account shows the same."
    property string footKind

    signal contentReplaced()
    signal leaving()
    signal datesRefused()
    signal announcement(string text)

    readonly property list<string> notes: ["Nobody gets an automatic reply. Your last text is kept for the next time.",
        "On until you turn it off. my-mail reminds you in the main window.", ""]
    property var texts: ["Hello,<br>I am away until Monday 4 January. Mara Lindqvist (mara.lindqvist@example.com) looks after the deploys meanwhile.<br>Alex",
        "Hello,<br>Thank you for your message. I am away and answer from Monday 4 January.<br>Alex Morgan"]
    property var calls: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function pastedInPart() {
        record("pastedInPart")
    }

    function show(what: string) {
        if (what === "on") {
            mode = 1
            accountsOn = [true, false]
            saveText = "Save changes"
            footKind = "on"
            footText = "On since Monday 08:00"
        } else if (what === "changed") {
            show("on")
            canSave = true
            canDiscard = true
            footKind = "note"
            footText = "People still get the text from before."
        } else if (what === "loading") {
            state = "loading"
            pageTitle = "Getting the automatic replies of Work"
        } else if (what === "failed") {
            state = "failed"
            pageTitle = "Couldn't get the automatic replies of Work"
            pageNote = "Microsoft didn't answer as expected. Trying again usually helps."
            pageAction = "Try again"
        } else if (what === "not-allowed") {
            state = "not-allowed"
            pageTitle = "Work doesn't let my-mail change this"
            pageNote = "Your organisation decides that. You can set automatic replies\nin Outlook on the web."
            pageAction = "Open Outlook on the web"
        } else if (what === "offline") {
            show("on")
            state = "fixed"
            modeNote = ""
            saveText = ""
            footText = ""
            footKind = ""
            notice = "You're offline. This is how it was at 08:30; it can be changed when you're back online."
            noticeKind = "offline"
        } else if (what === "refused") {
            setMode(2)
            notice = "Couldn't turn on the automatic replies. Microsoft didn't answer as expected; nobody gets a reply yet."
            noticeKind = "error"
            noticeAction = "Try again"
            footText = "Your text is kept."
        } else if (what === "inside-only") {
            show("on")
            notice = "Your organisation doesn't allow automatic replies to people outside it. Colleagues get yours."
            noticeKind = "warning"
        } else if (what === "google") {
            show("personal")
            narrowedText = "At Google it is set that only your contacts get this."
        } else if (what === "personal") {
            account = 1
            textNames = []
            setMode(2)
            html = texts[1]
            contentReplaced()
        }
    }

    function open() {
        record("open")
    }
    function close() {
        record("close")
    }
    function selectAccount(index: int) {
        record("selectAccount " + index)
        account = index
    }
    function act() {
        record("act")
    }
    function setMode(index: int) {
        record("setMode " + index)
        mode = index
        saveText = index === 0 ? "" : "Turn on"
        canSave = index > 0
        footText = index === 0 ? "Every app that uses this account shows the same." : "Each person gets it once, however often they write."
    }
    function selectText(index: int) {
        record("selectText " + index)
        text = index
        hear()
        html = texts[index]
        contentReplaced()
    }
    function setAudience(index: int) {
        record("setAudience " + index)
        audience = index
        hear()
    }
    function hear() {
        unheardText = text === 1 && audience === 2 ? "People outside your organisation get no automatic reply." : ""
    }
    function copyOther() {
        record("copyOther")
        html = texts[1 - text]
        contentReplaced()
    }
    function setHtml(text: string) {
        record("setHtml " + text)
        canDiscard = true
    }
    function save() {
        record("save")
        if (dateProblem.length > 0)
            datesRefused()
    }
    function discard() {
        record("discard")
        canDiscard = false
        contentReplaced()
    }
}
