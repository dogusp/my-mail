import QtQml

// A stand-in for the core's `ContactForm` in the QML tests: a new contact, and one that two accounts have.
QtObject {
    id: form

    property string state: "ready"
    property string windowTitle: "New contact"
    property bool isNew: true
    property string startsAt
    property string keepIn
    property var places: []
    property string placeProblem
    property string sharedText
    property string given
    property string family
    property string company
    property string job
    property string nameProblem
    property var emails: []
    property bool canAddEmail: true
    property string emailNote
    property var phones: []
    property bool canAddPhone: true
    property string phoneNote
    property var chips: []
    property var shown: []
    property var postals: []
    property string birthday
    property string birthdayProblem
    property string nickname
    property var websites: []
    property string notes
    property string groupsText
    property var groups: []
    property string lockedNote
    property string problemField
    property string problemId
    property var notice: ({})
    property bool canSave: true
    property bool changed: false

    property var calls: []
    property int lastId: 0

    signal finished()
    signal problemRaised()

    function record(call: string) { calls = calls.concat([call]) }

    function kinds(names: var, chosen: string): var { return names.map(name => ({ id: name.toLowerCase(), text: name, chosen: name === chosen })) }
    function entry(value: string, kinds: var, changes: var): var {
        return Object.assign({ id: String(++lastId), value: value, kinds: kinds, problem: "", locked: false }, changes)
    }
    function mailKinds(chosen: string): var { return kinds(["Work", "Home", "Other"], chosen) }
    function phoneKinds(chosen: string): var { return kinds(["Mobile", "Work", "Home", "Other"], chosen) }

    function fillNew() {
        state = "ready"
        windowTitle = "New contact"
        isNew = true
        places = [{ text: "Work · Contacts", chosen: false }, { text: "Personal · Contacts", chosen: true }]
        keepIn = "Personal · Contacts"
        given = "Mateo"
        family = "Ortiz"
        company = "Ortiz Workshops"
        emails = [entry("mateo.ortiz@example.net", mailKinds("Work")), entry("", mailKinds("Home"))]
        phones = [entry("", phoneKinds("Mobile"))]
        chips = [["postal", "Postal address"], ["birthday", "Birthday"], ["nickname", "Nickname"], ["website", "Website"], ["notes", "Notes"],
                 ["group", "Group"]].map(([id, text]) => ({ id: id, text: text }))
        groups = [{ text: "Family", chosen: false }, { text: "Rowing club", chosen: false }]
        calls = []
    }
    function fillEdit() {
        fillNew()
        windowTitle = "Edit Lena Fischer"
        isNew = false
        places = []
        sharedText = "This person is in Work and in Personal. Changes go to both; an address or number stays where it is."
        given = "Lena"
        family = "Fischer"
        company = "Example Ltd"
        job = "Platform lead"
        emails = [entry("lena.fischer@example", [], { problem: "The end is missing: it looks like name@example.com." })]
        phones = [entry("+49 30 5550 0142", phoneKinds("Mobile"))]
        shown = ["birthday"]
        birthday = "2 February"
        chips = chips.filter(one => one.id !== "birthday")
        notice = {
            icon: "info", title: "", text: "Changed somewhere else meanwhile: the mobile number is now +49 30 5550 0177.",
            actions: [{ id: "take", text: "Take that over", icon: "", kind: "link" }, { id: "keep", text: "Keep mine", icon: "", kind: "link" }]
        }
        calls = []
    }

    function listOf(list: string): string { return ({ email: "emails", phone: "phones", website: "websites", postal: "postals" })[list] }
    function setPlace(index: int) {
        record("setPlace " + index)
        keepIn = places[index].text
        places = places.map((one, at) => ({ text: one.text, chosen: at === index }))
        // Microsoft keeps no kinds.
        const microsoft = index === 0
        emails = emails.map(one => Object.assign({}, one, { kinds: microsoft ? [] : mailKinds("Work") }))
        emailNote = microsoft && emails.length >= 3 ? "Microsoft keeps three addresses for a person." : ""
        canAddEmail = emailNote.length === 0
    }
    function setText(field: string, text: string) {
        record("setText " + field + " " + text)
        form[field] = text
        changed = true
    }
    function setEntry(list: string, id: string, text: string) {
        record("setEntry " + list + " " + text)
        const name = listOf(list)
        form[name] = form[name].map(one => one.id === id ? Object.assign({}, one, { value: text }) : one)
    }
    function setKind(list: string, id: string, kind: string) {
        record("setKind " + list + " " + kind)
        const name = listOf(list)
        form[name] = form[name].map(one => one.id !== id ? one : Object.assign({}, one, {
            kinds: one.kinds.map(each => ({ id: each.id, text: each.text, chosen: each.id === kind }))
        }))
    }
    function addEntry(list: string) {
        record("addEntry " + list)
        const name = listOf(list)
        form[name] = form[name].concat([entry("", list === "email" ? mailKinds("Home") : list === "phone" ? phoneKinds("Mobile") : [])])
    }
    function removeEntry(list: string, id: string) {
        record("removeEntry " + list)
        const name = listOf(list)
        form[name] = form[name].filter(one => one.id !== id)
        // The way to a first one is there again.
        if ((list === "website" || list === "postal") && form[name].length === 0)
            chips = chips.concat([{ id: list, text: list === "postal" ? "Postal address" : "Website" }])
    }
    function setPostal(id: string, part: string, text: string) {
        record("setPostal " + part + " " + text)
        postals = postals.map(one => one.id !== id ? one : Object.assign({}, one, {
            parts: one.parts.map(each => each.id === part ? Object.assign({}, each, { value: text }) : each)
        }))
    }
    function addField(chip: string) {
        record("addField " + chip)
        if (chip === "website")
            addEntry("website")
        else if (chip === "postal")
            postals = [{
                id: String(++lastId), kinds: kinds(["Work", "Home"], "Home"),
                parts: [["street", "Street"], ["code", "Postcode"], ["city", "City"], ["region", "Region"], ["country", "Country"]].map(
                    ([id, label]) => ({ id: id, label: label, value: "" }))
            }]
        else
            shown = shown.concat([chip])
        chips = chips.filter(one => one.id !== chip)
    }
    function setGroup(index: int, on: bool) {
        record("setGroup " + index + " " + on)
        groups = groups.map((one, at) => at === index ? { text: one.text, chosen: on } : one)
        groupsText = groups.filter(one => one.chosen).map(one => one.text).join(", ")
    }
    function save() {
        record("save")
        const wrong = emails.find(one => one.problem.length > 0)
        if (wrong || nameProblem.length > 0) {
            problemField = wrong ? "email" : "name"
            problemId = wrong?.id ?? ""
            problemRaised()
        } else {
            finished()
        }
    }
    function close() { record("close") }
    function noticeActed(id: string) {
        record("noticeActed " + id)
        notice = ({})
    }
}
