import QtQml.Models

// A stand-in for the core's `EventSuggestions` (ARCHITECTURE §9.14): whom to invite, for what is typed.
ListModel {
    id: model

    property string formId: "5"

    property var calls: []
    // The field that asked last; a test gives its model in `into`.
    property var into: null
    readonly property var people: [["Priya Nair", "priya.nair@work.example.com", "PN"],
        ["Priyanka Desai", "priyanka.desai@example.org", "PD"], ["Tom Becker", "tom.becker@example.com", "TB"]]

    // What is found whatever is typed, where a test gives it: groups, somebody of a directory, and the line that asks one.
    property var answer: null

    function line(one: var): var {
        const asks = ["ask-directory", "searching", "nobody"].includes(one.kind)
        const company = one.company ?? (asks ? "Example Ltd" : one.kind === "directory-person" ? one.trailing : "")
        const key = asks ? "directory " + company : one.kind === "group" ? "group " + one.name : one.address
        return Object.assign({ name: "", nameMarks: "", address: "", addressMarks: "", initials: "", kind: "person", trailing: "", key: key,
                               company: company }, one)
    }
    function show(one: var) {
        append(line(one))
    }

    function record(call: string) {
        calls = calls.concat([call])
    }

    function marks(words: string, text: string): string {
        const at = words.toLowerCase().indexOf(text.toLowerCase())
        return at < 0 ? "" : at + "+" + text.length
    }

    function search(field: string, text: string) {
        record("search " + field + " " + text)
        clear()
        if (text.trim().length === 0)
            return
        if (answer) {
            answer.forEach(show)
            return
        }
        for (const [name, address, initials] of people) {
            const inName = marks(name, text)
            const inAddress = marks(address, text)
            if (inName.length + inAddress.length > 0)
                show({ name: name, nameMarks: inName, address: address, addressMarks: inAddress, initials: initials })
        }
    }

    function accept(row: int) {
        record("accept " + row)
        const person = get(row)
        if (person.kind === "ask-directory") {
            set(row, line({ name: "Searching " + person.company + "…", kind: "searching", company: person.company }))
            return
        }
        if (person.kind === "group" && into)
            into.putGroup(person.name, 11)
        else if (into)
            into.put(person.name + " <" + person.address + ">")
        clear()
    }
}
