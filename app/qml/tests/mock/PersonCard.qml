import QtQml

// A stand-in for the core's `PersonCard` in the QML tests: somebody known and somebody new, as on the board.
QtObject {
    id: card

    property string initials
    property string name
    property string subtitle
    property bool favourite: false
    property string starText
    property var rows: []
    property var actions: []
    property var foot: []
    property var menu: []
    property var calls: []

    signal ready()
    signal finished()

    function record(call: string) { calls = calls.concat([call]) }
    function part(id: string, text: string, icon: string, kind: string): var { return { id: id, text: text, icon: icon, kind: kind } }
    function openFor(address: string, name: string, account: string) {
        record("openFor " + address + " " + account)
        const known = address === "priya.raman@example.com"
        card.name = name
        initials = name.split(" ").map(part => part[0]).join("")
        subtitle = known ? "Head of product · Example Ltd" : address
        starText = known ? "Add to Favourites" : ""
        rows = known ? [{ icon: "mail", text: address }, { icon: "phone", text: "+44 20 7946 0150" },
                        { icon: "calendar", text: "Next together: Q1 planning, Thu 14:00" }]
                     : [{ icon: "info", text: "Not in your contacts. First mail from them: 3 December." }]
        actions = [part("write", "Write mail", "mail", "primary"),
                   known ? part("new-meeting", "New meeting", "calendar", "secondary") : part("add", "Add to contacts", "plus", "secondary")]
        foot = [known ? part("open-contact", "Open the contact", "person", "words") : part("mail-from", "Mail from Mateo", "search", "words"),
                part("more", "More", "more", "icon")]
        ready()
    }
    function act(id: string) {
        record("act " + id)
        if (id === "favourite") {
            favourite = !favourite
            starText = favourite ? "In Favourites" : "Add to Favourites"
        } else {
            finished()
        }
    }
    function openMenu(id: string) {
        record("openMenu " + id)
        menu = [{ command: "copy-address", text: "Copy the address", keys: "", icon: "", destructive: false, group: "1", available: true }]
    }
    function runMenu(command: string) { record("runMenu " + command) }
    function close() { record("close") }
}
