// A stand-in for the core's `CalendarSearch` in the QML tests: what "planning" found among the events. It has what the search box
// and the filters need of `Search`, and the rows of `Agenda` with what matched.
Agenda {
    id: search

    property string text
    property bool active: false
    property string title
    property string countText
    property string footText
    property list<string> recents: []
    property list<string> filterIds: ["calendar", "date"]
    property list<string> filterTexts: ["Calendar", "Date"]
    property list<string> filtersSet: []
    property list<string> choiceTexts: []
    property list<string> choiceNotes: []

    readonly property var names: ["Calendar", "Date"]
    readonly property var choices: ({
        calendar: [["Calendar", "Team events"], ["Work", "Work"]],
        date: [["Today", "Next 7 days", "Next 30 days", "This year"], []]
    })

    function setText(text: string) {
        record("setText " + text)
        search.text = text
        if (text.length === 0)
            active = false
        else
            find()
    }
    function close() {
        record("close")
        text = ""
        active = false
        clear()
        currentRow = -1
    }
    function useRecent(index: int) {
        record("useRecent " + index)
        search.text = recents[index]
        find()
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
        filterTexts = filterTexts.map((old, at) => filterIds[at] === id ? choiceTexts[index] : old)
        filtersSet = filtersSet.concat([id])
    }
    function clearFilter(id: string) {
        record("clearFilter " + id)
        filterTexts = filterTexts.map((text, at) => filterIds[at] === id ? names[at] : text)
        filtersSet = filtersSet.filter(other => other !== id)
    }

    function find() {
        clear()
        append([
            item({ kind: "part", title: "Coming up" }),
            item({ kind: "day", title: "Tomorrow" }),
            item({ title: "Planning for the first quarter", start: "10:00", end: "11:00", place: "Room 4", marks: "0+8",
                   shape: "square", colour: "blue" }),
            item({ kind: "day", title: "Friday 18 December" }),
            item({ kind: "all-day", title: "Site planning week", start: "All day", marks: "5+8", shape: "hexagon", colour: "orange",
                   groupEnd: true }),
            item({ title: "Supplier call", start: "12:00", end: "12:30", place: "Planning room", placeMarks: "0+8",
                   shape: "square", colour: "blue" }),
            item({ kind: "part", title: "Earlier" }),
            item({ kind: "day", title: "Monday 7 December" }),
            item({ title: "Release planning", start: "14:00", end: "15:00", place: "Online", online: true, past: true, marks: "8+8",
                   shape: "square", colour: "blue" })
        ])
        if (text.length === 0)
            text = "planning"
        title = "Results for “" + text + "”"
        countText = "4"
        footText = "Searched one year back and ahead, in every calendar that is on."
        currentRow = -1
        state = "rows"
        active = true
    }
    function findNothing() {
        clear()
        text = "plannign"
        title = "Results for “plannign”"
        countText = ""
        footText = ""
        pageTitle = "No results for “plannign”"
        pageNote = "Check the spelling, try fewer words, or look further back."
        pageAction = ""
        currentRow = -1
        state = "empty"
        active = true
    }
}
