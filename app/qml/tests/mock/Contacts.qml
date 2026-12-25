import QtQml.Models

// A stand-in for the core's `Contacts` (target of DESIGN §3.37) in the QML tests: the people of the board under their letters.
ListModel {
    id: model

    property string state: "ready"
    property string pageTitle
    property string pageText
    property string pageAction
    property string title: "All contacts"
    property string countText: "214"
    property var sorts: [{ id: "first", text: "Sort by first name", chosen: false }, { id: "last", text: "Sort by last name", chosen: true }]
    property int currentRow: -1
    property bool selecting: false
    property int markedCount: 0
    property string markedText
    property bool everything: false
    property string selectAllText
    property string searchText
    property var banner: ({})
    property var menu: []

    property var calls: []

    signal revealRequested(int row)
    signal announcement(string text)

    function record(call: string) { calls = calls.concat([call]) }

    function row(changes: var): var {
        return Object.assign({
            piece: "person", isHere: true, letter: "", contactKey: "", initials: "", name: "", secondLine: "", favourite: false, starNote: "", sign: "",
            marked: false, nameMarks: "", secondMarks: "", spokenName: "", noticeText: "", noticeIcon: ""
        }, changes)
    }
    function letter(text: string): var { return row({ piece: "letter", letter: text }) }
    function person(name: string, second: string, changes: var): var {
        const parts = name.split(" ")
        return row(Object.assign({
            contactKey: name, name: name, secondLine: second, initials: parts.map(part => part[0]).slice(0, 2).join(""),
            spokenName: name + ", " + second
        }, changes))
    }
    function fill() {
        clear()
        append([
            letter("F"), person("Lena Fischer", "Platform lead · Example Ltd", { favourite: true }), person("Oskar Falk", "oskar.falk@example.net"),
            letter("G"), person("Green Line Travel", "+44 20 7946 0111"),
            letter("L"), person("Sam Lee", "sam.lee@example.org · Rowing club", { favourite: true, starNote: "Kept on this computer" }),
            person("Mara Lindqvist", "Designer · Example Ltd", { favourite: true }),
            letter("O"), person("Mateo Ortiz", "mateo.ortiz@example.net"),
            letter("R"), person("Priya Raman", "Head of product · Example Ltd"),
            letter("T"), person("Nadia Torres", "nadia.torres@example.org · Family", { favourite: true })
        ])
        currentRow = 1
        calls = []
    }
    function page(name: string, title: string, text: string, action: string) {
        clear()
        currentRow = -1
        state = name
        pageTitle = title
        pageText = text
        pageAction = action
    }

    function stops(): var {
        const found = []
        for (let at = 0; at < count; ++at) {
            if (["person", "group"].includes(get(at).piece))
                found.push(at)
        }
        return found
    }
    function setShown(shown: bool) { record("setShown " + shown) }
    function wants(first: int, last: int) { record("wants " + first + " " + last) }
    function choose(at: int) {
        record("choose " + at)
        currentRow = at
    }
    function move(step: int) {
        record("move " + step)
        const all = stops()
        currentRow = all[Math.max(0, Math.min(all.length - 1, all.indexOf(currentRow) + step))] ?? -1
        revealRequested(currentRow)
    }
    function moveTo(what: string) {
        record("moveTo " + what)
        const all = stops()
        currentRow = (what === "first" ? all[0] : all[all.length - 1]) ?? -1
        revealRequested(currentRow)
    }
    function goToLetter(text: string): bool {
        if (text.length !== 1 || text.toLowerCase() === text.toUpperCase())
            return false
        record("goToLetter " + text)
        for (const at of stops()) {
            if (get(at).name.toLowerCase().startsWith(text.toLowerCase())) {
                currentRow = at
                break
            }
        }
        return true
    }
    function setSort(id: string) {
        record("setSort " + id)
        sorts = sorts.map(one => ({ id: one.id, text: one.text, chosen: one.id === id }))
    }
    function search(text: string) {
        record("search " + text)
        searchText = text
    }
    function askDirectory(text: string) { record("askDirectory " + text) }
    function toggleFavourite(at: int) { record("toggleFavourite " + at) }
    function countMarked() {
        markedCount = stops().filter(at => get(at).marked).length
        markedText = markedCount + " selected"
        everything = markedCount === stops().length
    }
    function setSelecting(on: bool) {
        record("setSelecting " + on)
        selecting = on
        selectAllText = ""
        for (let at = 0; at < count; ++at)
            setProperty(at, "marked", false)
        countMarked()
    }
    function toggle(at: int) {
        record("toggle " + at)
        selecting = true
        setProperty(at, "marked", !get(at).marked)
        countMarked()
    }
    function toggleTo(at: int) {
        record("toggleTo " + at)
        selecting = true
        for (const one of stops()) {
            if (one >= Math.min(at, currentRow) && one <= Math.max(at, currentRow))
                setProperty(one, "marked", true)
        }
        countMarked()
    }
    function extend(step: int) {
        record("extend " + step)
        const all = stops()
        toggleTo(all[Math.max(0, Math.min(all.length - 1, all.indexOf(currentRow) + step))])
    }
    function toggleAll() {
        record("toggleAll")
        selecting = true
        const on = !everything
        for (const at of stops())
            setProperty(at, "marked", on)
        countMarked()
    }
    function openMenu(at: int) {
        record("openMenu " + at)
        const line = (command, text, group, changes) => Object.assign({
            command: command, text: text, keys: "", icon: "", destructive: false, group: group, available: true
        }, changes)
        menu = [line("write", "Write mail", "1", { keys: "Ctrl+R" }), line("edit", "Edit", "2", { keys: "F2" }), line("groups", "Groups…", "2"),
                line("delete", "Delete", "3", { keys: "Delete", destructive: true })]
    }
    function runMenu(command: string) { record("runMenu " + command) }
    function deleteChosen() { record("deleteChosen") }
    function pageActed() { record("pageActed") }
    function bannerActed(id: string) {
        record("bannerActed " + id)
        banner = ({})
    }
}
