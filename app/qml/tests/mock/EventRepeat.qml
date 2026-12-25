import QtQml

// A stand-in for the core's `EventRepeat` in the QML tests: every second Wednesday, as on the board.
QtObject {
    id: repeat

    property var dates: RepliesDay {
        chosen: ({ "until": "2027-03-31" })
        end: "until"
        Component.onCompleted: open("until")
    }
    property int every: 2
    property string everyText: String(every)
    property var everies: Array.from({ length: 12 }, (_, at) => ({ text: String(at + 1), chosen: at + 1 === every }))
    property int unit: 1
    property string unitText: units[unit].text
    property var units: ["days", "weeks", "months", "years"].map((text, at) => ({ text: text, chosen: at === unit }))
    property bool daysShown: unit === 1
    property var days: ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
                       .map((name, at) => ({ letter: name[0], name: name, on: at === 2 }))
    property string ends: "on"
    property int times: 10
    property int mostTimes: 999
    property string untilText: ends === "never" ? "Never ends" : ends === "after" ? "After " + times + " times" : "Wed 31 March 2027"
    property var untils: [["never", "Never ends"], ["on", "On a day…"], ["after", "After some times"]]
                         .map(([id, text]) => ({ id: id, text: text, chosen: id === ends }))
    property string summary: "Every second Wednesday, 8 times, until 31 March 2027"
    property string problem
    property var calls: []

    signal finished()

    function record(call: string) { calls = calls.concat([call]) }
    function setEvery(index: int) { every = index + 1 }
    function setUnit(index: int) { unit = index }
    function toggleDay(index: int) {
        record("toggleDay " + index)
        days = days.map((day, at) => at === index ? Object.assign({}, day, { on: !day.on }) : day)
        problem = days.some(day => day.on) ? "" : "Choose a day."
    }
    function setEnds(id: string) { ends = id }
    function setTimes(count: int) { times = count }
    function confirm() {
        record("confirm")
        finished()
    }
    function clear() {
        record("clear")
        finished()
    }
}
