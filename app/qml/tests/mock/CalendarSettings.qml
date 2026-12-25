import QtQml

// A stand-in for the core's `CalendarSettings` (ARCHITECTURE §9.14) in the QML tests.
QtObject {
    id: settings

    property list<string> weekStarts: ["As on your desktop: Monday", "Monday", "Saturday", "Sunday"]
    property int weekStart: 0
    property var days: [["M", "Monday"], ["T", "Tuesday"], ["W", "Wednesday"], ["T", "Thursday"], ["F", "Friday"], ["S", "Saturday"],
                        ["S", "Sunday"]].map(([letter, name], at) => ({ letter: letter, name: name, on: at < 5 }))
    property string fromText: "08:00"
    property string untilText: "17:00"
    property string hoursProblem
    property string mailboxText
    property bool weekNumbers: true
    property string zoneText: "None"
    property list<string> calendars: ["Work · Calendar", "Work · Team events", "Personal · Calendar"]
    property int calendar: 0
    property list<string> reminders: ["None", "5 minutes before", "15 minutes before", "1 hour before"]
    property int reminder: 2
    property bool online: true

    property var calls: []

    function record(call: string) { calls = calls.concat([call]) }
    function open() { record("open") }
    function close() { record("close") }
    function setWeekStart(index: int) {
        record("setWeekStart " + index)
        weekStart = index
    }
    function toggleDay(index: int) {
        record("toggleDay " + index)
        days = days.map((day, at) => at === index ? Object.assign({}, day, { on: !day.on }) : day)
    }
    function setFrom(text: string) { record("setFrom " + text) }
    function setUntil(text: string) {
        record("setUntil " + text)
        hoursProblem = text === "7" ? "The end is before the start." : ""
    }
    function setWeekNumbers(on: bool) {
        record("setWeekNumbers " + on)
        weekNumbers = on
    }
    function setCalendar(index: int) {
        record("setCalendar " + index)
        calendar = index
    }
    function setReminder(index: int) {
        record("setReminder " + index)
        reminder = index
    }
    function setOnline(on: bool) {
        record("setOnline " + on)
        online = on
    }
}
