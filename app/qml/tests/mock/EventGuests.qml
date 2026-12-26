import QtQml.Models

// A stand-in for the core's `EventGuests` (ARCHITECTURE §9.14) in the QML tests: the people of an event, or the optional ones. Like the
// core it takes what is typed apart into entries and says which are no address.
ListModel {
    id: model

    property string formId
    property string field: "people"

    property var calls: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function put(text: string) {
        const words = text.trim()
        if (words.length === 0)
            return
        const named = /^(.*)<(.+)>$/.exec(words)
        const address = named ? named[2] : words
        const name = named ? named[1].trim() : words
        const invalid = !/^[^@\s]+@[^@\s]+\.[^@\s]+$/.test(address)
        append({ name: name, address: address, invalid: invalid, readable: "", isGroup: false,
                 spokenName: name + (name === address ? "" : ", " + address)
                             + (invalid ? ". This isn't a valid address" : "") })
    }

    // A group is its people here, each a chip.
    function putGroup(name: string, people: int) {
        for (let at = 1; at <= people; ++at)
            put(name + " " + at + " <person" + at + "@example.com>")
    }

    function typed(text: string): string {
        const parts = text.split(/[,;\n]/)
        const rest = parts.pop()
        parts.forEach(put)
        return parts.length > 0 ? rest.trim() : text
    }

    function commit(text: string) {
        text.split(/[,;\n]/).forEach(put)
    }

    function removeRow(row: int) {
        record("removeRow " + row)
        if (row >= 0 && row < count)
            remove(row)
    }

    function takeBack(row: int): string {
        record("takeBack " + row)
        const entry = get(row)
        const text = entry.name === entry.address ? entry.address : entry.name + " <" + entry.address + ">"
        remove(row)
        return text
    }

    function fill(names: list<string>) {
        clear()
        names.forEach(put)
    }
}
