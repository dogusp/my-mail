import QtQml

// The stand-in for what can be done with a reminder (DESIGN §3.28). `next` is the stand-in of the card's meeting, which is no
// reminder any more once something was done; the application's object has no need of it.
QtObject {
    property var next: null

    property var snoozes: [{ id: "5", text: "5 minutes", note: "09:50" }, { id: "10", text: "10 minutes", note: "09:55" },
                           { id: "start", text: "When it starts", note: "10:00" }]
    property var calls: []

    function snooze(id: string) {
        calls = calls.concat("snooze " + id)
        next?.show("soon")
    }
    function done() {
        calls = calls.concat("done")
        next?.show("soon")
    }
}
