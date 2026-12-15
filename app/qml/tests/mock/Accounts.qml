import QtQml
import QtQml.Models

// A stand-in for the core's `Accounts` list model (ARCHITECTURE §9.2) in the QML tests: the
// same roles, invokables and signal. Like the core, `removeAccount` hides the row and raises the
// removal toast on `toasts`, and the toast's Undo puts the account back where it was.
ListModel {
    id: model

    // The stand-in `Toasts` the removal toast goes to.
    property QtObject toasts: null
    property var calls: []
    // The hidden account and where it was, while its toast shows.
    property var removed: null

    signal announcement(string text)

    function record(call: string) {
        calls = calls.concat([call])
    }

    function moveAccount(from: int, to: int) {
        record("move " + from + " " + to)
        if (from < 0 || from >= count || to < 0 || to >= count || from === to)
            return
        move(from, to, 1)
        announcement("Moved " + get(to).displayName + " to position " + (to + 1) + " of " + count)
    }

    function removeAccount(row: int) {
        record("removeAccount " + row)
        if (row < 0 || row >= count)
            return
        const account = get(row)
        removed = { row: row, data: {
            accountId: account.accountId, displayName: account.displayName,
            address: account.address, initials: account.initials, kindLine: account.kindLine,
            needsSignIn: account.needsSignIn, spokenName: account.spokenName } }
        const address = account.address
        model.remove(row, 1)
        if (toasts)
            toasts.show("Removed " + address + " from my-mail. Its mail stays on the server.", "Undo", false, true,
                        () => model.undoRemove())
    }

    // Not an invokable: the core undoes a removal through the toast's `act()`.
    function undoRemove() {
        record("undoRemove")
        if (removed === null)
            return
        insert(removed.row, removed.data)
        removed = null
    }

    function fill() {
        clear()
        append({ accountId: "a1", displayName: "Alex Morgan", address: "alex.morgan@example.com",
                 initials: "AM", kindLine: "Work · Microsoft 365", needsSignIn: false,
                 spokenName: "Alex Morgan, alex.morgan@example.com, Work, Microsoft 365" })
        append({ accountId: "a2", displayName: "Sam Lee", address: "sam.lee@example.org",
                 initials: "SL", kindLine: "Personal · Outlook.com", needsSignIn: false,
                 spokenName: "Sam Lee, sam.lee@example.org, Personal, Outlook.com" })
        append({ accountId: "a3", displayName: "Jordan Ellis", address: "jordan.ellis@example.net",
                 initials: "JE",
                 kindLine: "Work · Microsoft 365 · your organisation's own app registration",
                 needsSignIn: true,
                 spokenName: "Jordan Ellis, jordan.ellis@example.net, Work, Microsoft 365, your organisation's own app registration, needs you to sign in again" })
        calls = []
        removed = null
    }

    Component.onCompleted: fill()
}
