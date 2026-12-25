import QtQml

// A stand-in for the core's `NextMeeting` (ARCHITECTURE §9.10): the card under the folders, in the
// states of the board.
QtObject {
    id: next

    property string state: "hidden"
    property string headline
    property string title
    property string detail
    property bool joinable: false
    property string overlap
    property string ageText
    property string spokenName
    // Another number for each reminder that rings.
    property int ring: 0
    property int rung: 0

    property var calls: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function open() {
        record("open")
    }
    function openToday() {
        record("openToday")
    }
    function join() {
        record("join")
    }

    readonly property var examples: ({
        soon: { headline: "Next · in 12 min", title: "Weekly stand-up", detail: "10:00–10:15 · Online", joinable: true },
        now: { headline: "Now · ends in 9 min", title: "Weekly stand-up", detail: "10:00–10:15 · Online", joinable: true },
        reminder: { state: "reminder", headline: "Starts in 15 min", title: "Weekly stand-up", detail: "10:00–10:15 · Online",
                    joinable: true },
        "reminder-room": { state: "reminder", headline: "Starts in 15 min", title: "One to one with Nadia", detail: "15:00–15:30 · Room 1" },
        room: { headline: "Next · 15:00", title: "One to one with Nadia", detail: "15:00–15:30 · Room 1" },
        overlap: { headline: "Next · 11:30", title: "Offer for the workshop", detail: "11:30–12:30 · Room 2",
                   overlap: "Supplier call overlaps" },
        "all-day": { state: "line", headline: "All day · Release week 2.4" },
        rest: { state: "line", headline: "Nothing else today" },
        tomorrow: { headline: "Nothing today", title: "Budget check", detail: "Tomorrow 09:30 · Online" },
        offline: { headline: "Next · 11:30", title: "Offer for the workshop", detail: "11:30–12:30 · Room 2",
                   ageText: "As of 08:30, you're offline" },
        hidden: { state: "hidden" }
    })

    function show(name: string) {
        const values = Object.assign({ state: "meeting", headline: "", title: "", detail: "", joinable: false,
                                       overlap: "", ageText: "" }, examples[name])
        for (const key in values)
            next[key] = values[key]
        if (state === "reminder")
            rung += 1
        ring = state === "reminder" ? rung : 0
        spokenName = [headline, title, detail, overlap, ageText].filter(part => part.length > 0).join(", ")
    }
}
