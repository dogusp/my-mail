import QtQml
import QtQml.Models

// A stand-in for the core's `PictureSenders` (ARCHITECTURE §9.13) in the QML tests: Settings → Mail →
// Allowed senders.
ListModel {
    id: model

    property string state: "none"
    property bool canSearch: false
    property string emptyText

    property var calls: []
    property var all: [["Mara Lindqvist", "ML", "mara.lindqvist@example.com"], ["Harbour Books", "HB", "news@example.net"],
                       ["bookings@example.org", "B", "No name in the message"]]
    property string query

    function record(call: string) {
        calls = calls.concat([call])
    }

    function fill() {
        clear()
        append(all.filter(row => row.join(" ").toLowerCase().includes(query.toLowerCase())).map(
            ([name, initials, address]) => ({ name: name, initials: initials, address: address,
                                              whenText: "Allowed 12 December" })))
        canSearch = all.length >= 10
        state = all.length === 0 ? "none" : count === 0 ? "not-found" : "rows"
        emptyText = count === 0 ? "No sender matches “" + query + "”." : ""
    }

    function many(senders: int) {
        all = Array.from({ length: senders }, (one, at) => ["Sender " + at, "S", "sender" + at + "@example.com"])
        fill()
    }

    function search(text: string) {
        record("search " + text)
        query = text
        fill()
    }
    function removeRow(row: int) {
        record("removeRow " + row)
        const address = get(row).address
        all = all.filter(one => one[2] !== address)
        fill()
    }

    Component.onCompleted: fill()
}
