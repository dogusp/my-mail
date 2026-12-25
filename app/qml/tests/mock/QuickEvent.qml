import QtQml

// A stand-in for the core's `QuickEvent` in the QML tests: it reads one day and time, as the board has it.
QtObject {
    id: quick

    property string title
    property string whenText: "Today, 15:00–16:30"
    property string calendarText: "Work · Calendar"
    property string shape: "square"
    property string colour: "blue"
    property string readText
    property var calendars: [{ text: "Work · Calendar", shape: "square", colour: "blue", chosen: true },
                             { text: "Personal · Calendar", shape: "ring", colour: "orange", chosen: false }]
    property bool canSave: true
    property bool hasForm: true
    property var calls: []

    signal finished()

    function record(call: string) { calls = calls.concat([call]) }
    function setTitle(text: string) {
        title = text
        const read = text === "Lunch with Sam fri 12:30-13:15"
        whenText = read ? "Friday 18 December, 12:30–13:15" : "Today, 15:00–16:30"
        readText = read ? "The day and the time were read from what you typed. The title will be “Lunch with Sam”." : ""
    }
    function chooseCalendar(index: int) {
        record("chooseCalendar " + index)
        calendars = calendars.map((one, at) => Object.assign({}, one, { chosen: at === index }))
        calendarText = calendars[index].text
        shape = calendars[index].shape
        colour = calendars[index].colour
    }
    function save() {
        record("save " + title)
        finished()
    }
    function moreOptions() {
        record("moreOptions")
        finished()
    }
    function close() { record("close") }
}
