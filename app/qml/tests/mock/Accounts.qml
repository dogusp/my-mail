import QtQml
import QtQml.Models

// A stand-in for the core's `Accounts` list model (ARCHITECTURE §9.2) in the QML tests: the
// same roles, invokables and signals. Like the core, a removal hides the row and raises the
// removal toast on `toasts`, and the toast's Undo puts the account back where it was. With `lost` set
// it is asked about first; with `slow` the core's answer waits for `reply()`.
ListModel {
    id: model

    // The stand-in `Toasts` the removal toast goes to.
    property QtObject toasts: null
    property var calls: []
    // The hidden account and where it was, while its toast shows.
    property var removed: null

    // What would be lost with an account, as the question's text; empty for nothing.
    property string lost
    property bool slow: false
    // The account whose removal was asked for, and whether its question is open.
    property string removing
    property bool questioned: false

    signal announcement(string text)
    signal removalAsked(string title, string text)
    signal removalWithdrawn()
    signal accountRemoved(int row)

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

    function askRemoval(row: int) {
        record("askRemoval " + row)
        if (row < 0 || row >= count || removing.length > 0)
            return
        removing = get(row).accountId
        if (!slow)
            reply()
    }

    function answerRemoval(remove: bool) {
        if (removing.length === 0)
            return
        record("answerRemoval " + remove)
        const row = questioned && remove ? rowOf(removing) : -1
        removing = ""
        questioned = false
        if (row >= 0)
            take(row)
    }

    // The core says what would be lost.
    function reply() {
        const row = rowOf(removing)
        if (row < 0)
            return
        if (lost.length > 0) {
            questioned = true
            removalAsked("Remove " + get(row).address + "?", lost)
            return
        }
        removing = ""
        take(row)
    }

    // The account being asked about goes away by itself.
    function vanish() {
        remove(rowOf(removing), 1)
        removing = ""
        if (questioned)
            removalWithdrawn()
        questioned = false
    }

    function rowOf(accountId: string): int {
        for (let row = 0; row < count; ++row) {
            if (get(row).accountId === accountId)
                return row
        }
        return -1
    }

    function take(row: int) {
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
        accountRemoved(row)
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
