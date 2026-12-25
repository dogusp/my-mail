import QtQml

// A stand-in for the core's `Reminders` in the QML tests: what came while my-mail was closed, or is left of many.
QtObject {
    id: reminders

    property string title
    property string kind: "missed"
    property var rows: []

    property var calls: []

    function record(call: string) { calls = calls.concat([call]) }
    function fill() {
        title = "3 reminders came while my-mail was closed"
        rows = [{ shape: "square", colour: "blue", title: "Platform stand-up", time: "Now, until 10:15", joinable: true },
                { shape: "square", colour: "blue", title: "Release week 2.4", time: "All day, until Friday", joinable: false },
                { shape: "hexagon", colour: "orange", title: "Dentist", time: "Today, 17:30", joinable: false }]
    }
    function fillMore() {
        title = "2 more reminders"
        kind = "more"
        rows = [{ shape: "square", colour: "blue", title: "Call with Ann", time: "Today, 11:00", joinable: false },
                { shape: "hexagon", colour: "orange", title: "Dentist", time: "Today, 17:30", joinable: false }]
    }
    function join(row: int) { record("join " + row) }
    function showDay() {
        record("showDay")
        rows = []
    }
    function gotIt() {
        record("gotIt")
        rows = []
    }
}
