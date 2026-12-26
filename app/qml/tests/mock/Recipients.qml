import QtQml.Models

// A stand-in for the core's `Recipients` (ARCHITECTURE §9.7): the people in one field of a draft. Like
// the core it takes what is typed apart into entries and says which are no address.
ListModel {
    id: model

    property string draftId: "1"
    property string field: "to"

    property var calls: []
    property var menu: []

    signal peopleRequested()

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

    function putGroup(name: string, people: int) {
        append({ name: name + " · " + people, address: "", invalid: false, readable: "", isGroup: true,
                 spokenName: name + ", group of " + people + ", chip " + (count + 1) + " of " + (count + 1) })
    }

    function openMenu(row: int) {
        record("openMenu " + row)
        const line = (command, text, group, keys) => ({ command: command, text: text, keys: keys, icon: "", destructive: false, group: group, available: true })
        menu = [line("show-people", "Show the 11 people", "1", ""), line("leave-out", "Leave somebody out…", "1", ""),
                line("open-group", "Open the group", "1", ""), line("remove", "Remove", "2", "Delete")]
    }

    function runMenu(command: string) {
        record("runMenu " + command)
        if (command === "show-people" || command === "leave-out")
            peopleRequested()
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
