import QtQml.Models

// A stand-in for the core's `Agenda` (ARCHITECTURE §9.10) in the QML tests: the agenda of Tuesday
// 15 December 2026 at 09:48, as on the board.
ListModel {
    id: model

    property string state: "loading"
    property string dateText: "Tuesday 15 December"
    property string pageTitle
    property string pageNote
    property string pageAction
    property string widestTime: "00:00"
    property int currentRow: -1

    property var calls: []

    signal revealRequested(int row)
    signal announcement(string text)

    function record(call: string) {
        calls = calls.concat([call])
    }

    function setShown(shown: bool) {
        record("setShown " + shown)
    }
    function tryAgain() {
        record("tryAgain")
    }
    function isMore(row: int): bool {
        return row >= 0 && row < count && get(row).kind === "more"
    }
    function nextRow(row: int, step: int): int {
        // Not `count`: a binding does not hear of what a function in Rust looks at.
        for (let at = row + step; at >= 0 && at < rowCount(); at += step) {
            if (["event", "all-day", "more"].includes(get(at).kind))
                return at
        }
        return -1
    }
    function selectRow(row: int) {
        record("selectRow " + row)
        for (let at = 0; at < count; ++at)
            setProperty(at, "current", at === row)
        currentRow = row
    }
    function showMore(row: int) {
        record("showMore " + row)
        remove(row)
        insert(row, item({ kind: "all-day", title: "Office party" }))
        insert(row + 1, item({ kind: "all-day", title: "Lin on holiday", groupEnd: true }))
    }
    function join(row: int) {
        record("join " + row)
    }

    function item(changes: var): var {
        const row = Object.assign({ kind: "event", title: "", start: "", end: "", place: "", online: false,
                                    overlap: "", past: false, joinable: false, current: false, groupEnd: false,
                                    shape: "", colour: "", marks: "", placeMarks: "" },
                                  changes)
        row.spokenName = row.spokenName
            ?? [row.title, row.start && row.end ? row.start + " to " + row.end : row.start, row.place, row.overlap]
                .filter(part => part.length > 0).join(", ")
        return row
    }

    function fill() {
        clear()
        append([
            item({ kind: "day", title: "Today" }),
            item({ kind: "all-day", title: "Release week 2.4", start: "All day", groupEnd: true }),
            item({ title: "Design review", start: "09:00", end: "09:30", place: "Room 4", past: true }),
            item({ kind: "now", start: "09:48", spokenName: "Now, 09:48" }),
            item({ title: "Weekly stand-up", start: "10:00", end: "10:15", place: "Online", online: true,
                   joinable: true }),
            item({ title: "Offer for the workshop", start: "11:30", end: "12:30", place: "Room 2 and online",
                   online: true, overlap: "Overlaps with Supplier call" }),
            item({ title: "Supplier call", start: "12:00", end: "12:30", place: "Online · not answered yet",
                   online: true, overlap: "Overlaps with Offer for the workshop" }),
            item({ title: "One to one with Nadia", start: "15:00", end: "15:30", place: "Room 1" }),
            item({ kind: "day", title: "Tomorrow" }),
            item({ kind: "all-day", title: "Release week 2.4", start: "All day" }),
            item({ kind: "all-day", title: "Mara on holiday" }),
            item({ kind: "more", title: "2 more", groupEnd: true }),
            item({ title: "Budget check", start: "09:30", end: "10:00", place: "Online", online: true }),
            item({ kind: "day", title: "Thursday 17 December" }),
            item({ title: "Year-end numbers", start: "14:00", end: "15:00", place: "Room 4" })
        ])
        currentRow = -1
        state = "rows"
    }

    function fillNothing() {
        fill()
        remove(1, 7)
        insert(1, item({ kind: "nothing", title: "Nothing today",
                         place: "The next meeting is tomorrow at 09:30.",
                         spokenName: "Nothing today. The next meeting is tomorrow at 09:30." }))
    }

    function page(kind: string) {
        clear()
        currentRow = -1
        state = kind
        const [title, note, action] = {
            loading: ["", "Loading your agenda…", ""],
            offline: ["Your agenda isn't on this computer yet", "It loads when you're back online.", "Try again"],
            failed: ["Couldn't load your agenda", "Microsoft didn't answer. my-mail keeps trying.", "Try again"],
            none: ["No calendar", "None of your accounts has one that my-mail can read.", ""]
        }[kind]
        pageTitle = title
        pageNote = note
        pageAction = action
    }
}
