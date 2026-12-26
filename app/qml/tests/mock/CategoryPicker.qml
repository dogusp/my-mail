import QtQml.Models

// A stand-in for the core's `CategoryPicker` (ARCHITECTURE §9.6) in the QML tests: the categories of
// an account, those of the selected messages, and a new one. Two rows after the last are "New
// category…" and "Manage categories…".
ListModel {
    id: model

    property string page: "categories"
    property bool labels: false
    property bool outlook: true
    property string manageTitle: "Categories in Work"
    property int markedRow: -1
    property string markedText
    property string emptyText
    property string createText: "New category…"
    property string createActionText: "Create and add"
    property string newName
    property string newColour: "teal"
    property string colourText: "Colour: teal"
    property string problem
    readonly property var colours: [
        { colour: "red", name: "Red" }, { colour: "orange", name: "Orange" }, { colour: "brown", name: "Brown" },
        { colour: "yellow", name: "Yellow" }, { colour: "green", name: "Green" }, { colour: "teal", name: "Teal" },
        { colour: "olive", name: "Olive" }, { colour: "blue", name: "Blue" }, { colour: "purple", name: "Purple" },
        { colour: "cranberry", name: "Cranberry" }, { colour: "steel", name: "Steel" }, { colour: "grey", name: "Grey" },
        { colour: "black", name: "Black" }, { colour: "dark-red", name: "Dark red" },
        { colour: "dark-orange", name: "Dark orange" }, { colour: "dark-brown", name: "Dark brown" },
        { colour: "dark-yellow", name: "Dark yellow" }, { colour: "dark-green", name: "Dark green" },
        { colour: "dark-teal", name: "Dark teal" }, { colour: "dark-olive", name: "Dark olive" },
        { colour: "dark-blue", name: "Dark blue" }, { colour: "dark-purple", name: "Dark purple" },
        { colour: "dark-cranberry", name: "Dark cranberry" }, { colour: "dark-steel", name: "Dark steel" },
        { colour: "dark-grey", name: "Dark grey" }
    ]

    property string newPlace
    property var places: []
    property string placesEmpty

    signal finished()

    property var calls: []
    property string query
    // Name, colour, how many of the selected have it, messages in all.
    property var all: [["Clients", "blue", 0, 128], ["Finance", "green", 0, 64], ["Travel", "orange", 1, 23],
                       ["Waiting for reply", "purple", 0, 9], ["Urgent", "red", 0, 4]]
    property int selected: 1
    // The labels that the folder list does not show.
    property var hiddenLabels: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function fill() {
        const rows = []
        const wanted = query.toLowerCase()
        for (const [name, colour, has, messages] of all) {
            const found = name.toLowerCase().indexOf(wanted)
            if (found < 0)
                continue
            const box = has === 0 ? "off" : has === selected ? "on" : "some"
            const countText = selected === 1 || has === 0 ? "" : has === selected ? "all " + has : has + " of " + selected
            rows.push({ name: name, colour: colour, box: box, countText: countText,
                        marks: wanted.length > 0 ? found + "+" + wanted.length : "",
                        messagesText: messages + " messages",
                        note: labels && hiddenLabels.includes(name) ? "Hidden in the folder list" : "",
                        spokenName: countText.length > 0 ? name + ", " + countText : name })
        }
        clear()
        append(rows)
        emptyText = rows.length === 0 && wanted.length > 0 ? "No category matches “" + query + "”." : ""
        createText = query.length > 0 ? "Create “" + query + "”…" : "New category…"
    }

    function mark(at: int) {
        markedRow = at
        markedText = at < count ? get(at).spokenName : at === count ? [emptyText, createText].join(" ").trim() : "Manage categories…"
    }

    function several() {
        selected = 12
        all = [["Clients", "blue", 3, 128], ["Finance", "green", 0, 64], ["Travel", "orange", 12, 23],
               ["Waiting for reply", "purple", 0, 9], ["Urgent", "red", 1, 4]]
    }

    function open() {
        record("open")
        page = "categories"
        createActionText = "Create and add"
        query = ""
        fill()
        mark(0)
    }
    function manage() {
        record("manage")
        page = "categories"
        createActionText = "Create"
        query = ""
        fill()
    }
    function close() {
        record("close")
    }
    function search(text: string) {
        record("search " + text)
        query = text
        fill()
        mark(0)
    }
    function moveMark(step: int) {
        mark(Math.max(0, Math.min(count + 1, markedRow + step)))
    }
    function toggle(row: int) {
        record("toggle " + row)
        const name = get(row).name
        all = all.map(one => one[0] === name ? [one[0], one[1], one[2] === selected ? 0 : selected, one[3]] : one)
        const box = get(row).box === "on" ? "off" : "on"
        setProperty(row, "box", box)
        setProperty(row, "countText", selected > 1 && box === "on" ? "all " + selected : "")
        mark(row)
    }
    function startCreate() {
        record("startCreate")
        newName = query
        problem = ""
        page = "create"
    }
    function back() {
        record("back")
        page = "categories"
        query = ""
        fill()
        mark(0)
    }
    function chooseColour(colour: string) {
        record("chooseColour " + colour)
        newColour = colour
        colourText = "Colour: " + colours.find(one => one.colour === colour).name.toLowerCase()
    }
    // Gmail's: the same with the other word.
    function gmail() {
        labels = true
        outlook = false
        manageTitle = "Labels in Personal"
        newPlace = "Personal (top level)"
        findPlace("")
    }
    function findPlace(text: string) {
        record("findPlace " + text)
        const top = text.length > 0 ? [] : [{ name: "Personal (top level)", label: false, colour: "" }]
        const found = all.filter(one => one[0].toLowerCase().includes(text.toLowerCase()))
        places = top.concat(found.map(one => ({ name: one[0], label: true, colour: one[1] })))
                    .map(one => Object.assign({ depth: 0, shown: false, marks: "", spokenName: one.name }, one))
        placesEmpty = places.length === 0 ? "No label matches “" + text + "”." : ""
    }
    function choosePlace(row: int) {
        record("choosePlace " + row)
        newPlace = places[row].name
    }
    function create(name: string) {
        record("create " + name)
        problem = name.length === 0 ? "Give the category a name."
                : all.some(one => one[0] === name) ? "There is already a category called " + name + "." : ""
        if (problem.length === 0)
            finished()
    }
    function recolour(row: int, colour: string) {
        record("recolour " + row + " " + colour)
        setProperty(row, "colour", colour)
    }
    function deleteQuestion(row: int): string {
        return labels ? "Delete the label " + get(row).name + "?\nIts " + get(row).messagesText + " stay in All Mail." : ""
    }
    function deleteCategory(row: int) {
        record("deleteCategory " + row)
        const name = get(row).name
        all = all.filter(one => one[0] !== name)
        fill()
    }
}
