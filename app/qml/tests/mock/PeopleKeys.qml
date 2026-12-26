import QtQuick

// A stand-in for the core's `PeopleKeys` (ARCHITECTURE §9.18) in the QML tests: the six people of the board, a company, and Mateo
// with a new key.
ListModel {
    id: model

    property string state: "loading"
    property string emptyText
    property bool canSearch: false
    property string failure
    property bool adding: false
    property string fileProblem
    property string wanted
    property string person
    property string personInitials
    property string personAddress
    property string personNote
    property var personKeys: []
    property string personHint
    property bool always: false
    property string alwaysText
    property string step
    property int turn: 0
    property string title
    property string message
    property string notice
    property var groups: []
    property list<string> spoken: []
    property string groupsNote
    property bool busy: false
    property string busyText
    property string problem

    property var calls: []

    function record(call: string) {
        calls = calls.concat([call])
    }

    function fill() {
        clear()
        const all = [["Lena Fischer", "LF", "lena.fischer@example.com", "Vouched for by Example Ltd", "check"],
                     ["Mateo Ortiz", "MO", "mateo.ortiz@example.net", "New key, not compared", "warning"],
                     ["Nadia Torres", "NT", "nadia.torres@example.org", "Compared on 9 November", "check"],
                     ["Priya Raman", "PR", "priya.raman@example.com", "Vouched for by Example Ltd", "check"],
                     ["Sam Lee", "SL", "sam.lee@example.org", "Not compared", "key"],
                     ["Theo Brandt", "TB", "theo.brandt@example.net", "Ended on 1 December", "warning"],
                     ["Example Ltd", "EL", "", "Trusted by you on 24 December", "check"]]
        for (const one of all)
            append({ name: one[0], initials: one[1], address: one[2], said: one[3], sign: one[4], company: one[2] === "" })
        state = "rows"
        canSearch = true
    }

    // A step as the board has it; "trust" with the sixteen groups of a certificate.
    function showStep(next: string) {
        const four = ["7C41 09AE D2F8 55B3", "E610 2B9D 84CA F137", "60DE A952 11C7 3F08", "9B6E 42D5 A0F1 C83A"]
        const long = next === "trust"
        problem = ""
        busy = false
        groups = long ? four.map(line => line.split(" "))
                      : [["7C41", "09AE", "D2F8", "55B3", "E610"], ["2B9D", "84CA", "F137", "60DE", "A952"]]
        spoken = groups.map(line => line.join(", "))
        groupsNote = long ? "Another program may group them differently. The letters and digits are the same." : ""
        title = long ? "Trust Example Ltd's certificate?" : next === "show" ? "Mateo's key" : "Is this Mateo's key?"
        message = long ? "my-mail then trusts every certificate Example Ltd has issued: who signed, and who can read what you encrypt. "
                         + "Do this only if your company gave you this file, and compare the groups with the ones it tells you."
                : next === "show" ? "Compared on 20 October, used until 3 December"
                : "Call Mateo and read the ten groups to each other. They see the same in their program, under “fingerprint”."
        notice = next === "compare" ? "Don't ask by mail: whoever sent a wrong key would answer that too." : ""
        step = next
        turn += 1
    }

    function open() {
        record("open")
        if (state === "loading")
            fill()
    }
    function leave() {
        record("leave")
        person = wanted = ""
    }
    function search(text: string) {
        record("search " + text)
    }
    function openRow(row: int): bool {
        record("openRow " + row)
        if (row < 0 || row >= count || get(row).company)
            return false
        personInitials = get(row).initials
        personAddress = wanted = get(row).address
        personNote = "2 keys"
        personKeys = [{ name: "New key", text: "First seen today at 09:41", icon: "key", action: "Compare…" },
                      { name: "Older key", text: "Compared on 20 October, used until 3 December", icon: "check", action: "Show" }]
        personHint = "Until you compare the new key, my-mail asks before it encrypts to Mateo."
        alwaysText = "Always encrypt to Mateo"
        always = false
        person = get(row).name
        return true
    }
    function showPerson(address: string) {
        record("showPerson " + address)
        for (let row = 0; row < count; ++row) {
            if (get(row).address === address) {
                openRow(row)
                calls.pop()
            }
        }
    }
    function removeRow(row: int) {
        record("removeRow " + row)
        if (row >= 0 && row < count && get(row).company)
            remove(row)
    }
    function chooseFile() {
        record("chooseFile")
    }
    function leavePerson() {
        record("leavePerson")
        person = wanted = ""
    }
    function press(line: int) {
        record("press " + line)
        showStep(line === 0 ? "compare" : "show")
    }
    function compare(address: string, key: string) {
        record("compare " + address + " " + key)
        showStep("compare")
    }
    function setAlways(on: bool) {
        record("setAlways " + on)
        always = on
    }
    function save() {
        record("save")
    }
    function removePerson() {
        record("removePerson")
        for (let row = 0; row < count; ++row) {
            if (get(row).name === person)
                remove(row)
        }
        person = wanted = ""
    }
    function say(theyMatch: bool) {
        record("say " + theyMatch)
        step = ""
    }
    function trust() {
        record("trust")
        step = ""
    }
    function closeStep() {
        record("closeStep")
        step = ""
    }
}
