import QtQml

// A stand-in for the core's `CalendarQuestion` in the QML tests: the questions of the boards, one at a time.
QtObject {
    id: question

    property int serial: 0
    property string kind
    property string owner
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
    property string message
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
    function actLine(line: int) { answer("actLine " + line) }
    function act(message: string) { answer("act " + message) }
    function other() { answer("other") }
    function back() { answer("back") }

    function clean() {
        dragged = false
        size = "middle"
        notice = card = remark = remember = messageLabel = message = actNote = otherText = ""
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
    // Somebody was invited after "Cancel the meeting" was pressed.
    function cancelAgain() {
        cancel()
        words = [{ text: "6 people are told, and it leaves their calendars." }]
        message = "Later"
        focused = "back"
    }
    // A mail about a meeting would go to somebody the user always encrypts to.
    function readable() {
        size = "small"
        title = "Send this without encryption?"
        words = [{ text: "You always encrypt to Mateo Silva, but mails about meetings can't be encrypted." }]
        actText = "Send anyway"
        actTone = "negative"
        backText = "Don't send"
        focused = "back"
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
    // After a series was cut.
    function since() {
        size = "large"
        title = "Changed while the series was split"
        words = [{ text: "The new series starts on Tuesday 15 December. It doesn't have this:" }]
        lines = [{ icon: "pencil", title: "The old series has a new title and another place", words: "“Design review, long” · Room 7" },
                 { icon: "warning", warning: true, title: "4 meetings were called off, but are in the new series", more: "Show all 4", opens: true,
                   act: "Cancel them there…", days: ["Tue 12 January", "Tue 26 January", "Tue 9 February", "Tue 23 February"].map(day => ({ day: day, words: "" })) },
                 { icon: "warning", warning: true, title: "1 meeting is gone, perhaps called off", opens: true,
                   days: [{ day: "Tue 9 March", words: "It is in the new series." }] },
                 { icon: "pencil", title: "1 meeting was changed or answered on its own", opens: true,
                   days: [{ day: "Tue 23 March", words: "In the new series it is like the others." }] },
                 { icon: "people", title: "Lena Fischer and Sam Lee answered meanwhile", words: "They are asked again." },
                 { icon: "warning", warning: true, title: "1 meeting that was called off is back", opens: true, above: "Microsoft changed earlier meetings too:",
                   days: [{ day: "Tue 17 November", words: "It is in your calendar again, and perhaps in the others'. Microsoft didn't let my-mail call it off. Try it in Outlook." }] },
                 { icon: "pencil", title: "1 meeting is like the others again", opens: true,
                   days: [{ day: "Tue 1 December", words: "Its own title and time are gone. Open it to change it again." }] }]
        remark = "There may be more: look over the later meetings. my-mail changes none of this by itself, because people would be told."
        actText = "Show the new series"
        backText = "Got it"
    }
    // Others go with a change that is let go.
    function goesWith() {
        size = "small"
        title = "Discard “Site visit”?"
        words = [{ text: "2 later changes to it go too, as they need this one." }]
        actText = "Discard them all"
        actTone = "negative"
        focused = "back"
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
