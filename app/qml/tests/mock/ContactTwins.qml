import QtQml

// A stand-in for the core's `ContactTwins` in the QML tests: two contacts that could be one person.
QtObject {
    id: twins

    property string title: "Are these the same person?"
    property string countText: "1 of 3 · the same address, and names that match"
    property var left: ({ initials: "SL", name: "Sam Lee", place: "Work · Contacts", lines: ["sam.lee@example.org", "+44 20 7946 0173"] })
    property var right: ({ initials: "S", name: "Sam", place: "Work · Contacts", lines: ["sam.lee@example.org", "Birthday 9 May"] })
    property string togetherText: "Together: Sam Lee, one address, one number, the birthday. Nothing is dropped."
    property string lossText
    property var calls: []

    signal finished()
    signal nothingFound()

    function record(call: string) { calls = calls.concat([call]) }
    function join() {
        record("join")
        countText = "2 of 3 · the same address, and names that match"
    }
    function keepApart() {
        record("keepApart")
        finished()
    }
    function later() { record("later") }
}
