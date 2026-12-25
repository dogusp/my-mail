import QtQml.Models

// A stand-in for the core's `Search` (ARCHITECTURE §9.10): what was found for "budget", as on the board.
ListModel {
    id: model

    property string text
    property bool active: false
    property string state: "empty"
    property string title
    property string countText
    property string emptyTitle
    property string emptyNote
    property string footText
    property string serverText
    property bool bestFirst: false
    property int currentRow: -1
    property int marking: 0
    property list<string> recents: []
    property list<string> filterIds: ["from", "date", "folder", "unread", "flagged", "files"]
    property list<string> filterTexts: ["From", "Date", "Folder", "Unread", "Flagged", "Has files"]
    property list<string> filtersSet: []
    property list<string> choiceTexts: []
    property list<string> choiceNotes: []

    property var calls: []
    readonly property var names: ["From", "Date", "Folder", "Unread", "Flagged", "Has files"]
    readonly property var choices: ({
        from: [["Nadia Torres", "Mara Lindqvist", "Tom Becker"],
               ["nadia.torres@example.com", "mara.lindqvist@example.com", "tom.becker@example.com"]],
        date: [["Today", "Last 7 days", "Last 30 days", "This year"], []],
        folder: [["Inbox", "Projects"], ["Work", "Work"]]
    })

    signal revealRequested(int row)
    signal menuReady(int row)
    signal announcement(string text)

    function record(call: string) {
        calls = calls.concat([call])
    }

    function setText(text: string) {
        record("setText " + text)
        model.text = text
        if (text.length === 0)
            active = false
        else
            fill()
        revealRequested(-1)
    }
    function close() {
        record("close")
        text = ""
        active = false
        clear()
        currentRow = -1
    }
    function selectRow(row: int) {
        record("selectRow " + row)
        for (let at = 0; at < count; ++at)
            setProperty(at, "selected", at === row)
        currentRow = row
    }
    function clickRow(row: int) {
        selectRow(row)
        openDraft(row)
    }
    function openDraft(row: int): bool {
        const draft = row >= 0 && row < count && get(row).hereText.length > 0
        if (draft)
            record("openDraft " + row)
        return draft
    }
    // A message that only the server has comes later: `menuReady` is the test's then.
    property bool fetching: false
    function openMenu(row: int) {
        record("openMenu " + row)
        if (row < 0 || row >= count || get(row).kind === "person")
            return
        selectRow(row)
        if (!fetching)
            menuReady(row)
    }
    function showRows(first: int, last: int) {
        record("showRows " + first + " " + last)
    }
    function mailFrom(row: int) {
        record("mailFrom " + row)
    }
    function searchServer() {
        record("searchServer")
        footText = "Searching Microsoft…"
        serverText = ""
    }
    function setBestFirst(best: bool) {
        record("setBestFirst " + best)
        bestFirst = best
    }
    function useRecent(index: int) {
        record("useRecent " + index)
        model.text = recents[index]
        fill()
    }
    function removeRecent(index: int) {
        record("removeRecent " + index)
        recents = recents.filter((text, at) => at !== index)
    }
    function clearRecents() {
        record("clearRecents")
        recents = []
    }
    function openFilter(id: string) {
        record("openFilter " + id)
        choiceTexts = choices[id][0]
        choiceNotes = choices[id][1]
    }
    function chooseFilter(id: string, index: int) {
        record("chooseFilter " + id + " " + index)
        put(id, (id === "from" ? "From " : "") + choiceTexts[index])
    }
    function setFilter(id: string) {
        record("setFilter " + id)
        put(id, names[filterIds.indexOf(id)])
    }
    function clearFilter(id: string) {
        record("clearFilter " + id)
        filterTexts = filterTexts.map((text, at) => filterIds[at] === id ? names[at] : text)
        filtersSet = filtersSet.filter(other => other !== id)
    }
    function marksOf(field: string, text: string): string {
        return text.toLowerCase().split("budget").slice(0, -1).reduce((found, part) => {
            const start = found.end + part.length
            return { end: start + 6, marks: found.marks.concat(start + "+6") }
        }, { end: 0, marks: [] }).marks.join(" ")
    }

    function put(id: string, text: string) {
        filterTexts = filterTexts.map((old, at) => filterIds[at] === id ? text : old)
        filtersSet = filtersSet.concat([id])
    }

    function item(changes: var): var {
        const row = Object.assign({ kind: "message", loaded: true, heading: "", sender: "", initials: "", address: "",
                                    action: "", when: "", subject: "", preview: "", unread: false, selected: false,
                                    draft: false, conversationCount: 1, importance: false, invitation: false,
                                    attachments: false, flagged: false, hereText: "",
                                    locked: false, sealed: false }, changes)
        for (const key of ["sender", "address", "subject", "preview"])
            row[key + "Marks"] = row[key + "Marks"] ?? marksOf(key, row[key])
        row.spokenName = row.kind === "person" ? row.sender + ", " + row.address
                                               : row.sender + ", " + row.subject + ", " + row.when
        return row
    }

    function fill() {
        clear()
        append([
            item({ heading: "", sender: "Nadia Torres", initials: "NT", when: "Mon · Inbox", subject: "Budget check for December",
                   preview: "The budget is nearly used up, can we move the", attachments: true, conversationCount: 3 }),
            item({ sender: "Tom Becker", initials: "TB", when: "Fri · Inbox", subject: "Offer for the workshop",
                   preview: "within the budget we agreed on in November", unread: true }),
            item({ sender: "Mara Lindqvist", initials: "ML", when: "9 Dec · Projects", subject: "Budget 2027, first draft",
                   preview: "Please read it before Thursday", attachments: true, flagged: true }),
            item({ sender: "Priya Nair", initials: "PN", when: "2 Dec · Projects", subject: "Re: Deploy window",
                   preview: "no budget for a second environment this year" }),
            item({ sender: "Site team", initials: "ST", when: "18 Nov · Archive", subject: "Site plan",
                   preview: "the budget line for the entrance is still open" })
        ])
        finish("budget", 5)
    }

    function fillPeople() {
        clear()
        append([
            item({ kind: "person", heading: "People", sender: "Mara Lindqvist", senderMarks: "0+4", initials: "ML",
                   address: "mara.lindqvist@example.com", addressMarks: "0+4", action: "Mail from Mara" }),
            item({ kind: "person", sender: "Tamara Okafor", senderMarks: "2+4", initials: "TO",
                   address: "tamara.okafor@example.com", addressMarks: "2+4", action: "Mail from Tamara" }),
            item({ heading: "Messages", sender: "Mara Lindqvist", senderMarks: "0+4", initials: "ML",
                   when: "09:42 · Inbox", subject: "Release notes for 2.4", preview: "Here is the first draft" }),
            item({ sender: "Tom Becker", initials: "TB", when: "Mon · Inbox", subject: "Holiday plan",
                   preview: "Mara and Priya are away in the last week", previewMarks: "0+4" })
        ])
        finish("mara", 2)
    }

    function fillServer() {
        fill()
        setProperty(3, "heading", "On the server · 2")
        footText = "Searched the mail on this computer and on the server."
        serverText = ""
    }

    function finish(words: string, found: int) {
        if (text.length === 0)
            text = words
        title = "Results for “" + text + "”"
        countText = String(found)
        footText = "Searched the mail on this computer, back to 15 September."
        serverText = "Search on the server"
        state = "rows"
        active = true
        currentRow = -1
        marking += 1
    }

    function fillNothing() {
        clear()
        text = "bugdet"
        title = "Results for “bugdet”"
        countText = ""
        emptyTitle = "No results for “bugdet”"
        emptyNote = "Check the spelling, try fewer words, or look further back."
        serverText = "Search on the server"
        footText = ""
        state = "empty"
        active = true
        currentRow = -1
    }
}
