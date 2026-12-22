import QtQml
import QtQml.Models

// A stand-in for the core's `AgendaDetails` (ARCHITECTURE §9.10): the chosen event, as on the board.
QtObject {
    id: details

    property string state: "none"
    property string title
    property string whenText
    property string placeText
    property bool online: false
    property string repeatsText
    property bool joinable: false
    property string peopleText
    property var people: ListModel {}
    property string preview
    property bool canMailEveryone: false
    property bool canOpenInBrowser: false

    property var calls: []

    signal replaced()
    signal announcement(string text)

    function record(call: string) {
        calls = calls.concat([call])
    }

    function join() {
        record("join")
    }
    function copyLink() {
        record("copyLink")
    }
    function mailEveryone() {
        record("mailEveryone")
    }
    function openInBrowser() {
        record("openInBrowser")
    }

    function person(name: string, initials: string, answer: string, answerText: string): var {
        return { name: name, initials: initials, answer: answer, answerText: answerText,
                 spokenName: name + ", " + answerText }
    }

    function fill() {
        title = "Weekly stand-up"
        whenText = "Today, 10:00–10:15 · in 12 min"
        placeText = "Online, Microsoft Teams"
        online = true
        repeatsText = "Every weekday"
        joinable = true
        peopleText = "Mara Lindqvist invited 4 people"
        people.clear()
        people.append([
            person("Mara Lindqvist", "ML", "organiser", "Organiser"),
            person("You", "AM", "accepted", "Accepted"),
            person("Priya Nair", "PN", "accepted", "Accepted"),
            person("Tom Becker", "TB", "tentative", "Maybe"),
            person("Nadia Torres", "NT", "none", "No answer yet")
        ])
        preview = "Short round: what is done, what is next, what is stuck. Please add blockers to the board before we start."
        canMailEveryone = true
        canOpenInBrowser = true
        state = "event"
        replaced()
    }
}
