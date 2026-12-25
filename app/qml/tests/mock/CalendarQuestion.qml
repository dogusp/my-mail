import QtQml

// A stand-in for the core's `CalendarQuestion` in the QML tests: the questions of the boards, one at a time.
QtObject {
    id: question

    property int serial: 0
    property string kind
    property int row: -1
    property string size: "middle"
    property bool dragged: false
    property string notice
    property string title
    property var words: []
    property var choices: []
    property var lines: []
    property var cards: []
    property string card
    property string remark
    property string remember
    property bool remembered: false
    property string messageLabel
    property string actText
    property string actTone: "primary"
    property bool canAct: true
    property string actNote
    property string otherText
    property string backText: "Go back"
    property string focused: "act"

    property var calls: []

    function record(call: string) { calls = calls.concat([call]) }
    function answer(call: string) {
        record(call)
        kind = ""
        serial += 1
    }
    function choose(id: string) { answer("choose " + id) }
    function setCard(id: string) {
        record("setCard " + id)
        card = id
        canAct = true
    }
    function setRemembered(on: bool) {
        record("setRemembered " + on)
        remembered = on
    }
    function openDay(line: int, day: int) { answer("openDay " + line + " " + day) }
    function act(message: string) { answer("act " + message) }
    function other() { answer("other") }
    function back() { answer("back") }

    function clean() {
        dragged = false
        size = "middle"
        notice = card = remark = remember = messageLabel = actNote = otherText = ""
        words = []
        choices = []
        lines = []
        cards = []
        remembered = false
        canAct = true
        actTone = "primary"
        backText = "Go back"
        focused = "act"
    }
    function show(name: string) {
        clean()
        this[name]()
        kind = kind || "dialog"
        serial += 1
    }
    function line(id: string, text: string, below: string): var {
        return { command: id, text: text, below: below, keys: "", destructive: false, group: "1" }
    }
    function which() {
        kind = "which"
        title = "Which ones do you want to change?"
        choices = [line("one", "Only this one", "Wednesday 16 December"),
                   line("later", "This one and all later ones", "From 16 December on; the earlier ones stay."),
                   line("all", "The whole series", "Every Wednesday since 2 September")]
    }
    function moved() {
        which()
        dragged = true
        title = "Move which ones to 11:00?"
        choices = choices.concat([Object.assign(line("back", "Leave it where it was", ""), { keys: "Esc", group: "2" })])
    }
    function cancel() {
        size = "small"
        title = "Cancel “Design review”?"
        words = [{ text: "5 people are told, and it leaves their calendars." }]
        messageLabel = "Message (optional)"
        actText = "Cancel the meeting"
        actTone = "negative"
        backText = "Keep it"
        focused = "message"
    }
    // The same thing wished anew after it was let go.
    function again() {
        size = "small"
        title = "The 4 people may get a second invitation."
        actText = "Go on"
    }
    function losses() {
        size = "large"
        title = "Change this one and all later ones?"
        words = [{ text: "The series ends on 9 December, and a new one begins on 16 December." }]
        lines = [{ icon: "pencil", title: "4 later meetings lose what is different in them", more: "Show all 4", days: [
                     { day: "Tue 29 December", words: "other time, other place" },
                     { day: "Tue 12 January", words: "its own description, Paul Novak invited" },
                     { day: "Tue 26 January", words: "another way to join, and something else" },
                     { day: "Tue 9 February", words: "other time" }] },
                 { icon: "people", title: "2 answers are asked for again", people: [
                     { initials: "JW", name: "Jonas Weber", answer: "Accepted" },
                     { initials: "LF", name: "Lena Fischer", answer: "Maybe", words: "“I may be late”" }] },
                 { icon: "link", warning: true, title: "The link to join changes", words: "The old one stops working.", code: "teams.example.com/l/123" }]
        actText = "Change them"
        otherText = "Change only this one"
    }
    function who() {
        size = "large"
        title = "Who should tell the others?"
        words = [{ text: "This server doesn't say who sends the invitations: it or my-mail." }]
        cards = [{ id: "mail", title: "Invite by mail from my-mail", words: "4 people get a mail from alex@example.net." },
                 { id: "nobody", title: "Save without telling anybody", words: "It is only in your calendar. You can still invite them later." }]
        remark = "If the server writes to people by itself, they may hear of this from it as well."
        remember = "Always do this for Club"
        actText = "Continue"
        canAct = false
        actNote = "Choose one first"
        focused = "cards"
    }
}
