import QtQml

// A stand-in for the core's `EventDraft` (ARCHITECTURE §9.14) in the QML tests: the meeting of the board, on Wednesday 16 December 2026.
QtObject {
    id: form

    property string formId
    property string windowTitle: title.length > 0 ? title : "New event"
    property string title
    property bool sends: false
    property string actText: sends ? "Send" : "Save"
    property bool held: false
    property bool canSend: !held
    property bool canDiscard: !held
    property bool isPrivate: false
    property bool canBePrivate: true
    property string keptText: sends ? "Kept on this computer until you send it" : ""
    property bool waits: false
    property bool attaches: !ownPart
    property bool ownPart: false
    property string startsAt: "title"
    property var calendars: [{ text: "Work · Calendar", shape: "square", colour: "blue", chosen: true },
                             { text: "Personal · Calendar", shape: "ring", colour: "orange", chosen: false }]
    property string calendarText: "Work · Calendar"
    property string calendarNote
    // Its event is saved already: another calendar moves it at once, which the core does.
    property bool saved: false
    property string shape: "square"
    property string colour: "blue"
    property bool optionalShown: false
    property bool peopleFixed: false
    property string peopleNote
    property string dateText: "Wed 16 December"
    property string untilDateText
    property bool allDay: false
    property string fromText: "11:00"
    property string untilText: "12:00"
    property string lengthText: "1 h"
    readonly property list<string> times: Array.from({ length: 48 }, (_, at) => String(Math.floor(at / 2)).padStart(2, "0") + (at % 2 ? ":30" : ":00"))
    property list<string> untilTimes: ["11:30", "12:00", "12:30", "13:00"]
    property list<string> untilNotes: ["30 min", "1 h", "1 h 30 min", "2 h"]
    property string repeatText: "Doesn't repeat"
    property var repeats: [["none", "Doesn't repeat", "1"], ["day", "Every day", "2"], ["weekday", "Every weekday", "2"],
        ["week", "Every week on Wednesday", "2"], ["month", "Every month on the 16th", "2"], ["year", "Every year on 16 December", "2"],
        ["else", "Something else…", "3"]].map(([id, text, group]) => ({ id: id, text: text, group: group, chosen: id === "none" }))
    property string zoneText: "Berlin time (UTC+1)"
    property string place
    property list<string> places: []
    property string placeNote
    property bool placeGood: true
    property string onlineText: "Teams meeting"
    property bool online: false
    property string showsAsText: "Busy"
    property var showsAs: ["Free", "Busy", "Maybe", "Away"].map(text => ({ text: text, chosen: text === "Busy" }))
    property string reminderText: "15 minutes before"
    property var reminders: ["No reminder", "At the start", "15 minutes before"].map(text => ({ text: text, chosen: text === "15 minutes before" }))
    property string categoryText: "Category"
    property string categoryColour
    property var categories: ["None", "Project", "Travel"].map(text => ({ text: text, chosen: text === "None" }))
    property var warnings: []
    property string problemField
    property string problemText
    property var notice: ({})
    property var calls: []

    signal problemRaised()
    signal filesAttached(bool sends)
    signal announcement(string text)

    function record(call: string) { calls = calls.concat([call]) }
    function setTitle(text: string) { title = text }
    function setPrivate(on: bool) {
        record("setPrivate " + on)
        isPrivate = on
    }
    function chooseCalendar(index: int) {
        record("chooseCalendar " + index)
        if (saved)
            return
        calendars = calendars.map((one, at) => Object.assign({}, one, { chosen: at === index }))
        calendarText = calendars[index].text
        shape = calendars[index].shape
        colour = calendars[index].colour
    }
    function showOptional() {
        record("showOptional")
        optionalShown = true
    }
    function setAllDay(on: bool) {
        record("setAllDay " + on)
        allDay = on
        untilDateText = on ? "Wed 16 December" : ""
    }
    function setFrom(text: string) {
        record("setFrom " + text)
        fromText = text
    }
    function setUntil(text: string) {
        record("setUntil " + text)
        untilText = text
        if (text < fromText)
            problem("until", "The end is before the start.")
        else
            problemField = problemText = ""
    }
    function problem(field: string, text: string) {
        problemField = field
        problemText = text
        warnings = [{ icon: "error", text: text, tone: "negative" }]
    }
    function chooseRepeat(id: string) { record("chooseRepeat " + id) }
    function setPlace(text: string) {
        record("setPlace " + text)
        place = text
        places = ["Room 2", "Room 4", "Canteen"].filter(one => text.length > 0 && one !== text && one.toLowerCase().startsWith(text.toLowerCase()))
        placeNote = text === "Room 4" ? "Free then" : ""
    }
    function choosePlace(index: int) {
        const chosen = places[index]
        record("choosePlace " + index)
        place = chosen
        places = []
        placeNote = chosen === "Room 4" ? "Free then" : ""
    }
    function setOnline(on: bool) {
        record("setOnline " + on)
        online = on
    }
    function chooseShowsAs(index: int) { record("chooseShowsAs " + index) }
    function chooseReminder(index: int) { record("chooseReminder " + index) }
    function chooseCategory(index: int) { record("chooseCategory " + index) }
    function act(id: string) { record("act " + id) }
    function attachFiles() { record("attachFiles") }
    function send() {
        record("send")
        if (problemField.length > 0)
            problemRaised()
    }
    function discard() { record("discard") }
    function close() { record("close") }

    function meeting() {
        title = "Release retrospective"
        sends = true
        place = "Room 4"
        placeNote = "Free then"
        online = true
    }
    function warn() {
        warnings = [{ icon: "warning", text: "Overlaps with Supplier call, 13:30–14:00", tone: "warning" },
                    { icon: "warning", text: "Jonas Weber is busy until 14:30", tone: "warning" },
                    { icon: "clock", text: "Outside your working hours", tone: "muted" }]
        notice = { icon: "info", text: "This meeting was also changed in Outlook, at 09:41: it is in Room 2 now.",
                   actions: [{ id: "take-over", text: "Take that over", kind: "link" }, { id: "keep-mine", text: "Keep mine", kind: "link" }] }
    }
}
