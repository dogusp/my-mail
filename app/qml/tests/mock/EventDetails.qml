import QtQml

// A stand-in for the core's `EventDetails` in the QML tests: the events of the boards, for the quick look, the agenda's right side and
// an event's own window.
QtObject {
    id: details

    // Which window it belongs to; empty for the quick look.
    property string windowId
    property string state: "none"
    property string title
    property bool struck: false
    property string shape
    property string colour
    property var categories: []
    property var facts: []
    property string preview
    property string description
    property var notice: ({})
    property var proposal: ({})
    property var actions: []
    property var foot: []
    property var files: []
    property string peopleText
    property var people: []
    property string remindText
    property var rows: []
    property string spokenName
    property var menu: []

    property var calls: []

    signal finished()
    signal replaced()
    signal announcement(string text)
    signal targetRequested()

    function record(call: string) { calls = calls.concat([call]) }
    function act(id: string) { record("act " + id) }
    function openFile(index: int) { record("openFile " + index) }
    function saveFile(index: int) { record("saveFile " + index) }
    function retryFile(index: int) { record("retryFile " + index) }
    function openMenu(id: string) {
        record("openMenu " + id)
        const line = (command, text, group, changes) => Object.assign({
            command: command, text: text, keys: "", icon: "", destructive: false, group: group, available: true
        }, changes)
        menu = id === "more" ? [line("move", "Move to a calendar…", "1", { keys: "Ctrl+Shift+V" }), line("web", "Open in Outlook on the web", "2")]
                             : [line("category-Project", "Project", "1"), line("category-Travel", "Travel", "1")]
    }
    function runMenu(id: string) {
        record("runMenu " + id)
        if (id === "move")
            targetRequested()
    }
    function moveToCalendar() {
        record("moveToCalendar")
        targetRequested()
    }
    function close() { record("close") }

    function clean() {
        struck = false
        shape = "square"
        colour = "blue"
        categories = []
        facts = []
        preview = description = remindText = peopleText = ""
        notice = {}
        proposal = {}
        actions = []
        foot = []
        files = []
        people = []
        rows = []
    }
    // `whole`: for the window and the agenda, where the people stand in rows of their own.
    function show(name: string, whole: bool) {
        clean()
        this[name]()
        if (whole)
            facts = facts.filter(one => one.icon !== "people")
        spokenName = title + ". " + facts.map(one => one.text).join(". ")
        state = "event"
        replaced()
    }
    function file(name: string, note: string, status: string, progress: var): var {
        return { name: name, note: note, status: status, progress: progress ?? 0 }
    }
    function person(name: string, answer: string, changes: var): var {
        const words = { organiser: "Organiser", accepted: "Accepted", tentative: "Maybe", declined: "Declined", none: "No answer yet" }
        return Object.assign({
            name: name, initials: name.split(" ").map(part => part[0]).join("").slice(0, 2).toUpperCase(), answer: answer,
            answerText: words[answer], optional: false, words: "", spokenName: name + ", " + words[answer]
        }, changes)
    }
    readonly property var windowIcon: ({ id: "window", text: "Open in its own window", icon: "open-window", kind: "icon", keys: "Ctrl+O" })
    readonly property var moreIcon: ({ id: "more", text: "More", icon: "more", kind: "icon" })
    readonly property var mailAll: ({ id: "mail-everyone", text: "Mail everyone", icon: "mail", kind: "words" })

    // Fifteen minutes before a meeting online.
    function standUp() {
        title = "Platform stand-up"
        facts = [{ icon: "clock", text: "Today, 10:00–10:15 · in 12 min" }, { icon: "video", text: "Online, Microsoft Teams" },
                 { icon: "retry", text: "Every weekday" }, { icon: "people", text: "Mara Lindqvist and 4 people · you accepted" }]
        preview = "What moved yesterday, what moves today, what is stuck. Fifteen minutes."
        description = preview
        actions = [{ id: "join", text: "Join", icon: "video", kind: "primary" }, { id: "copy-link", text: "Copy the link", kind: "secondary" }]
        foot = [mailAll, windowIcon, moreIcon]
        peopleText = "Mara Lindqvist invited 4 people"
        people = [person("Mara Lindqvist", "organiser"), person("You", "accepted"), person("Jonas Weber", "accepted"),
                  person("Lena Fischer", "tentative"), person("Sam Lee", "none")]
        rows = [{ label: "Calendar", value: "Work · Calendar", shape: "square", colour: "blue" }, { label: "Shows as", value: "Busy" }]
    }
    function invitation() {
        title = "Q1 planning"
        facts = [{ icon: "clock", text: "Thursday 17 December, 14:00–15:00" }, { icon: "place", text: "Room 4 and online" },
                 { icon: "people", text: "Priya Raman and 5 people · 3 accepted" },
                 { icon: "check", text: "You are free then", tone: "positive" }]
        preview = "We settle what the first quarter holds and what it doesn't. Please bring the numbers of your team."
        actions = [{ id: "accept", text: "Accept", kind: "primary" }, { id: "maybe", text: "Maybe", kind: "secondary" },
                   { id: "decline", text: "Decline", kind: "secondary" }, { id: "propose", text: "Propose a time", kind: "link" }]
        foot = [{ id: "reply", text: "Reply", icon: "reply", kind: "words" }, windowIcon, moreIcon]
    }
    // The same in its own window or on its page, where proposing stands in the bar.
    function invitationInFull() {
        invitation()
        actions = actions.filter(one => one.id !== "propose")
        foot = [foot[0], { id: "propose", text: "Propose a new time", icon: "calendar", kind: "words" }, moreIcon]
    }
    function own() {
        title = "Focus time"
        categories = [{ name: "Project", colour: "purple" }]
        facts = [{ icon: "clock", text: "Friday 18 December, 09:00–10:00" }, { icon: "warning", text: "Overlaps with Supplier call", tone: "warning" },
                 { icon: "lock", text: "Private: others see only that you are busy" }, { icon: "bell", text: "Reminder 15 minutes before" }]
        rows = [{ label: "Calendar", value: "Work · Calendar", shape: "square", colour: "blue" }, { label: "Shows as", value: "Busy" }]
        foot = [{ id: "edit", text: "Edit", icon: "pencil", kind: "words" }, windowIcon,
                { id: "delete", text: "Delete", icon: "delete", kind: "icon", keys: "Del" }, moreIcon]
    }
    // In a calendar that can only be read.
    function holiday() {
        title = "Christmas Day"
        shape = "circle"
        colour = "green"
        facts = [{ icon: "clock", text: "Friday 25 December" }, { icon: "retry", text: "Every year" }]
        rows = [{ label: "Calendar", value: "Work · Holidays in Germany", shape: "circle", colour: "green" }, { label: "Shows as", value: "Free" }]
        foot = [{ id: "copy", text: "Copy to my calendar", icon: "calendar", kind: "words",
                  note: "Only for you: its people and files don't come along." }, windowIcon]
    }
    function busy() {
        title = "Busy"
        shape = "triangle"
        colour = "purple"
        facts = [{ icon: "clock", text: "Tuesday 15 December, 13:00–14:00" },
                 { icon: "info", text: "Mara Lindqvist shares only when they are busy." }]
    }
    function cancelled() {
        title = "Supplier call"
        struck = true
        facts = [{ icon: "clock", text: "Wednesday 16 December, 11:00–12:00" },
                 { icon: "info", text: "Sam Lee cancelled this meeting at 09:12." }]
        actions = [{ id: "remove", text: "Remove from calendar", kind: "secondary" }]
    }
    // One's own meeting with people, in its window.
    function review() {
        title = "Design review"
        categories = [{ name: "Project", colour: "purple" }]
        facts = [{ icon: "clock", text: "Today, 13:00–14:00" }, { icon: "retry", text: "Every second Tuesday until 30 March 2027" },
                 { icon: "place", text: "Room 4 and online, Microsoft Teams" },
                 { icon: "warning", text: "Overlaps with Supplier call", tone: "warning" }]
        actions = [{ id: "join", text: "Join", icon: "video", kind: "primary" }, { id: "copy-link", text: "Copy the link", kind: "secondary" }]
        description = "We look at the new pages together and decide what goes into the release.\n\nPlease have a look at the drawings before we meet."
        files = [file("drawings.pdf", "2.4 MB", "ready"), file("notes from last time.docx", "38 KB", "ready")]
        peopleText = "You invited 5 people · 2 accepted"
        people = [person("Mara Lindqvist", "accepted"), person("Jonas Weber", "accepted"), person("Lena Fischer", "tentative"),
                  person("Sam Lee", "declined", { words: "“On holiday that week.”", spokenName: "Sam Lee, Declined. On holiday that week." }),
                  person("Priya Raman", "none", { optional: true })]
        remindText = "Remind those who haven't answered"
        rows = [{ label: "Calendar", value: "Work · Calendar", shape: "square", colour: "blue" }, { label: "Shows as", value: "Busy" },
                { label: "Reminder", value: "15 minutes before" }, { label: "Category", value: "Project", dot: "purple" }]
        foot = [{ id: "edit", text: "Edit", icon: "pencil", kind: "words" }, mailAll,
                { id: "cancel-meeting", text: "Cancel the meeting", icon: "delete", kind: "words" },
                { id: "categories", text: "Categories", icon: "tag", kind: "icon" }, moreIcon]
    }
    function proposed() {
        review()
        proposal = {
            initials: "PR", title: "Priya Raman proposes another time",
            facts: [{ icon: "clock", text: "Wednesday 16 December, 10:30–11:30" }, { icon: "info", text: "instead of Today, 13:00–14:00", tone: "muted" },
                    { icon: "check", text: "You and 3 others are free then", tone: "positive" },
                    { icon: "people", text: "Moving it tells all 5 people." }],
            actions: [{ id: "move-it", text: "Move it", kind: "primary" }, { id: "keep-time", text: "Keep the time", kind: "secondary" }]
        }
    }
    function untold() {
        review()
        title = "Offsite"
        notice = {
            icon: "warning", title: "Were the others told?",
            text: "“Offsite” is saved, but the server's answer was lost. It may have told the 4 people already, or not. If one of them has answered, it has.",
            actions: [{ id: "send-by-mail", text: "Send it by mail", kind: "secondary", note: "They may get it twice." },
                      { id: "leave-it", text: "Leave it", kind: "secondary", note: "If the server didn't tell them, they don't know." }]
        }
    }
    function letGo() {
        review()
        notice = {
            icon: "info",
            text: "The 4 people may have got an invitation for the later meetings, and the old ones may have been called off. Nothing has changed in your calendar.",
            actions: [{ id: "mail-everyone", text: "Mail everyone", kind: "secondary" }, { id: "got-it", text: "Got it", kind: "secondary" }]
        }
    }
    // On its way to another calendar; it isn't over after a day; and it didn't get there.
    function beingMoved() {
        review()
        notice = { icon: "info", title: "",
                   text: "Still being moved. Other devices may show it in both calendars. my-mail goes on by itself.", actions: [] }
    }
    function movedLate() {
        review()
        notice = {
            icon: "warning", title: "Not moved completely",
            text: "my-mail keeps trying. To end it yourself, delete the one you don't want in the provider's own app.",
            actions: [{ id: "got-it", text: "Got it", kind: "secondary" }]
        }
    }
    function notMoved() {
        review()
        notice = {
            icon: "warning", title: "This event wasn't moved",
            text: "Google refused it. It is still in Work · Calendar, as it was. Nothing of it is left in Personal. "
                  + "The 4 people may have got an invitation and its cancellation. This meeting still takes place.",
            actions: [{ id: "again", text: "Try again", kind: "secondary" }, { id: "mail-everyone", text: "Mail everyone", kind: "secondary" },
                      { id: "got-it", text: "Got it", kind: "secondary" }]
        }
    }
    function gone() {
        state = "gone"
    }
}
