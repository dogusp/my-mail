import QtQml

// A stand-in for the core's `RuleEditor` (ARCHITECTURE §9.13) in the QML tests: `show("editor")` and
// `show("like")` open it with the rule Travel.
QtObject {
    id: editor

    property string page
    property string title
    property string name
    property string sentence
    property bool oneIsEnough: false
    property var tests: []
    property var exceptions: []
    property var actions: []
    property string everyMessage
    property string actionMistake
    property bool stops: false
    property bool canStop: true
    property string notice
    property string noticeAction
    property string runsText
    property bool runsAtServer: true
    property string alsoText
    property bool also: false
    property bool canShowFound: true
    property bool foundShown: false
    property string foundTitle
    property var found: []
    property string foundMore
    property bool canSave: true
    property string fromText
    property bool fromOn: false
    property string wordText
    property bool wordOn: false
    property string folderText

    signal opened()
    signal finished()
    signal refused()
    signal announcement(string text)

    property var calls: []
    property var looks: ["From", "To or Cc", "Subject", "Text", "Subject or text", "With files", "To me", "Importance",
                         "Category", "Kind of mail", "Size"]
    property var deeds: ["Move to", "Copy to", "Category", "Flag", "Mark as read", "Mark as important", "Delete"]

    function record(call: string) {
        calls = calls.concat([call])
    }

    function line(more: var): var {
        return Object.assign({ what: 0, whats: looks, how: 0, hows: ["is", "has"], field: "text", text: "",
                               placeholder: "name@example.com, another@example.com", choice: -1, choices: [],
                               mistake: "", wrong: false }, more)
    }

    function deed(more: var): var {
        return Object.assign({ what: 0, whats: deeds, how: 0, hows: [], field: "folder", text: "",
                               placeholder: "Choose a folder", choice: -1, choices: [], mistake: "", wrong: false },
                             more)
    }

    // One line says something else; the others are the same.
    function put(group: string, at: int, more: var) {
        const property = group + "s"
        const lines = editor[property].slice()
        lines[at] = Object.assign({}, lines[at], more)
        editor[property] = lines
    }

    function show(place: string) {
        page = place
        name = ""
        oneIsEnough = false
        stops = false
        notice = ""
        noticeAction = ""
        exceptions = []
        everyMessage = ""
        actionMistake = ""
        foundShown = false
        canSave = true
        sentence = "From Green Line Travel · move to Travel"
        tests = [line({ text: "Green Line Travel <booking@example.com>" }),
                 line({ what: 2, hows: ["has"], text: "booking", placeholder: "One or more words, with commas between them" })]
        actions = [deed({ text: "Travel" })]
        runsAtServer = true
        runsText = "Runs at Microsoft, also when your computer is off."
        foundTitle = "Fitting now: 18 in the Inbox"
        found = [{ from: "Green Line Travel", subject: "Your booking 4711 to Oslo" },
                 { from: "Green Line Travel", subject: "Your booking 4698 to Bergen" },
                 { from: "Green Line Travel", subject: "Booking changed" },
                 { from: "Green Line Travel", subject: "Your seat" }]
        foundMore = "and 14 more"
        if (place === "like") {
            title = "Mail like this one"
            fromText = "From Green Line Travel"
            fromOn = true
            wordText = "Subject has “booking”"
            wordOn = false
            folderText = "Choose a folder"
            alsoText = "And the 18 already here"
            also = true
        } else {
            title = "New rule for Work"
            alsoText = "Also for the 18 messages already in the Inbox"
            also = false
        }
        opened()
    }

    function writeName(name: string) {
        record("writeName " + name)
        editor.name = name
    }
    function chooseOneIsEnough(isEnough: bool) {
        record("chooseOneIsEnough " + isEnough)
        oneIsEnough = isEnough
    }
    function chooseStops(stops: bool) {
        record("chooseStops " + stops)
        editor.stops = stops
    }
    function addLine(group: string) {
        record("addLine " + group)
        const property = group + "s"
        editor[property] = editor[property].concat([group === "action" ? deed({ what: 4, field: "none" }) : line({})])
    }
    function removeLine(group: string, line: int) {
        record("removeLine " + group + " " + line)
        const property = group + "s"
        editor[property] = editor[property].filter((one, at) => at !== line)
    }
    function chooseWhat(group: string, line: int, what: int) {
        record("chooseWhat " + group + " " + line + " " + what)
        put(group, line, { what: what })
    }
    function chooseHow(group: string, line: int, how: int) {
        record("chooseHow " + group + " " + line + " " + how)
        put(group, line, { how: how })
    }
    function writeText(group: string, line: int, text: string) {
        record("writeText " + group + " " + line + " " + text)
        put(group, line, { text: text })
    }
    function choose(group: string, line: int, choice: int) {
        record("choose " + group + " " + line + " " + choice)
        put(group, line, { choice: choice })
    }
    function chooseFolder(line: int) {
        record("chooseFolder " + line)
    }
    function chooseAlso(also: bool) {
        record("chooseAlso " + also)
        editor.also = also
    }
    function showFound(shown: bool) {
        record("showFound " + shown)
        foundShown = shown
    }
    function tick(what: string, on: bool) {
        record("tick " + what + " " + on)
        if (what === "from")
            fromOn = on
        else
            wordOn = on
    }
    function settle() {
        record("settle")
        notice = ""
        noticeAction = ""
    }
    function more() {
        record("more")
        page = "editor"
        title = "New rule for Work"
        opened()
    }
    function save() {
        record("save")
    }
    function close() {
        record("close")
        page = ""
    }
}
