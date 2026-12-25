import QtQml

// A stand-in for the core's `FreeTimes` in the QML tests: the five people of the board, on Wednesday 16 December 2026.
QtObject {
    id: free

    property string formId: "5"
    property var suggestions: []
    property string note
    property string dayText: "Wednesday 16 December"
    property string widestTime: "00:00"
    readonly property list<string> hours: Array.from({ length: 24 }, (_, at) => String(at).padStart(2, "0") + ":00")
    property int workFrom: 480
    property var columns: []
    property int from: 660
    property int until: 720
    property string timeText
    property string spoken
    property string chosenText
    property string shortText
    property bool shortGood: true
    property string openText: "Find a time…"
    property int anchor: -1
    property var before: null
    property var calls: []

    function record(call: string) { calls = calls.concat([call]) }
    function clock(minute: int): string {
        return String(Math.floor(minute / 60)).padStart(2, "0") + ":" + String(minute % 60).padStart(2, "0")
    }
    function say() {
        timeText = clock(from) + "–" + clock(until)
        spoken = clock(from) + " to " + clock(until) + ": three free, one not known."
        chosenText = "Wed 16 December, " + timeText
    }
    function person(initials: string, name: string, blocks: var): var {
        return { initials: initials, name: name, known: blocks !== null, blocks: (blocks ?? []).map(([from, until, kind]) => ({ from: from, until: until, kind: kind })),
                 spoken: name + ": " + (blocks === null ? "not known" : blocks.map(([from, until, kind]) => kind + " " + clock(from) + " to " + clock(until)).join(", ")) + "." }
    }
    function own() {
        columns = [person("YO", "You", [[570, 600, "busy"], [600, 615, "busy"], [840, 930, "busy"]])]
        openText = "Your day…"
        say()
    }
    function everybody() {
        suggestions = [{ title: "Wed 16 December, 11:00–12:00", note: "All free · Sam Lee isn't known", chosen: true },
                       { title: "Thu 17 December, 11:00–12:00", note: "All free · Sam Lee isn't known", chosen: false },
                       { title: "Wed 16 December, 16:30–17:30", note: "Lena Fischer is away", chosen: false }]
        columns = [person("YO", "You", [[570, 600, "busy"], [600, 615, "busy"], [840, 930, "busy"]]),
                   person("JW", "Jonas Weber", [[480, 540, "busy"], [600, 615, "busy"], [780, 870, "busy"]]),
                   person("ML", "Mara Lindqvist", [[600, 615, "busy"], [720, 780, "busy"], [900, 960, "maybe"]]),
                   person("LF", "Lena Fischer", [[600, 630, "busy"], [810, 840, "maybe"], [960, 1020, "away"]]),
                   person("SL", "Sam Lee", null)]
        shortText = "All free · Sam Lee isn't known"
        openText = "Find a time…"
        say()
    }
    function chooseSuggestion(index: int) {
        record("chooseSuggestion " + index)
        suggestions = suggestions.map((one, at) => Object.assign({}, one, { chosen: at === index }))
        from = [660, 660, 990][index]
        until = from + 60
        say()
    }
    function goDay(step: int) { record("goDay " + step) }
    function press(minute: real) {
        record("press")
        anchor = Math.floor(minute / 15) * 15
        until = anchor + until - from
        from = anchor
        say()
    }
    function pull(minute: real) {
        const at = Math.ceil(minute / 15) * 15
        from = Math.min(anchor, at)
        until = Math.max(anchor + 15, at)
        say()
    }
    function release() { record("release " + timeText) }
    function nudge(step: int) {
        from += 15 * step
        until += 15 * step
        say()
    }
    function stretch(step: int) {
        until = Math.max(from + 15, until + 15 * step)
        say()
    }
    function begin() {
        record("begin")
        before = [from, until]
    }
    function putBack() {
        record("putBack")
        from = before[0]
        until = before[1]
        say()
    }
    function use() { record("use " + timeText) }
}
