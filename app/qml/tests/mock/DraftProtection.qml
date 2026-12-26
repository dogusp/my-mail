import QtQml

// A stand-in for the core's `DraftProtection` (ARCHITECTURE §9.13) in the QML tests: how one mail goes out, and what is said about it.
QtObject {
    id: model

    property string draftId
    property bool can: false
    property string mode: "none"
    property bool signs: false
    property bool always: false
    property bool canAlways: false
    property var bar: say({})
    property var quote: say({})

    property var calls: []

    signal barWanted()
    signal helpWanted(string what, string address, string name, string key)

    function record(call: string) {
        calls = calls.concat([call])
    }

    // Every part is there always.
    function say(changes: var): var {
        return Object.assign({ icon: "", tone: "", title: "", text: "", actions: [], dismiss: "", asks: false, busy: false, piece: "0",
                               problem: "" }, changes)
    }

    function setMode(next: string) {
        record("setMode " + next)
        mode = next
    }
    function setAlways(on: bool) {
        record("setAlways " + on)
        always = on
    }
    function act(action: string) {
        record("act " + action)
        if (["find", "compare", "files", "settings"].includes(action))
            helpWanted(action, action === "find" || action === "compare" ? "paul.novak@example.com" : "", "",
                       action === "compare" ? "a1b2" : "")
    }
    function unlock(passphrase: string, kept: bool) {
        record("unlock " + passphrase.length + " " + kept)
    }
}
