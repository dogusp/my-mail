import QtQml

// A stand-in for the core's `ContactDetails` in the QML tests: the person, the group and the directory's entry of the boards.
QtObject {
    id: details

    property string what: "none"
    property string initials
    property string name
    property string subtitle
    property bool favourite: false
    property string starText
    property string starTip
    property var toolbar: []
    property var actions: []
    property var fields: []
    property var lately: []
    property bool latelyKnown: false
    property string foot
    property string footAction
    property var notices: []
    property bool locked: false
    property string lockText
    property string spokenName
    property var menu: []

    property var calls: []

    signal finished()
    signal announcement(string text)
    signal editRequested()
    signal groupsRequested()
    signal peopleRequested()
    signal twinsRequested()

    function record(call: string) { calls = calls.concat([call]) }

    function field(id: string, label: string, value: string, changes: var): var {
        return Object.assign({
            id: id, label: label, value: value, note: "", action: "", actionText: "", copies: false, multiline: false, spoken: label + ", " + value
        }, changes)
    }
    function tool(id: string, text: string, icon: string, kind: string): var { return { id: id, text: text, icon: icon, kind: kind } }
    function empty() {
        toolbar = []
        actions = []
        fields = []
        lately = []
        latelyKnown = false
        foot = ""
        footAction = ""
        notices = []
        locked = false
        lockText = ""
        starText = ""
        starTip = ""
        favourite = false
        calls = []
    }
    function showPerson() {
        empty()
        initials = "LF"
        name = "Lena Fischer"
        subtitle = "Platform lead · Example Ltd"
        favourite = true
        starText = "In Favourites"
        starTip = "Take out of Favourites"
        toolbar = [tool("edit", "Edit", "pencil", "words"), tool("groups", "Groups…", "people", "words"), tool("delete", "Delete", "delete", "icon"),
                   tool("more", "More", "more", "icon")]
        actions = [tool("write", "Write mail", "mail", "primary"), tool("new-meeting", "New meeting", "calendar", "secondary"),
                   tool("mail-with", "Mail with Lena", "search", "secondary")]
        fields = [
            field("e1", "Email", "lena.fischer@example.com", { note: "Work", action: "write", copies: true }),
            field("e2", "", "lena@example.net", { note: "Home", action: "write", copies: true, spoken: "Email, lena@example.net, Home" }),
            field("p1", "Phone", "+49 30 5550 0142", { note: "Mobile", copies: true }),
            field("a1", "Address", "Example Ltd, Hafenplatz 4, 10963 Berlin", { multiline: true }),
            field("b1", "Birthday", "2 February", { action: "show-in-calendar", actionText: "Show in calendar" }),
            field("n1", "Notes", "Prefers mornings. Away on Fridays.", { multiline: true })
        ]
        lately = [
            { kind: "message", icon: "mail", title: "Re: Deploy window moved to Thursday", time: "Today 09:12",
              spoken: "Message, Re: Deploy window moved to Thursday, Today 09:12" },
            { kind: "meeting", icon: "calendar", title: "Design review, with 5 people", time: "Today 13:00",
              spoken: "Meeting, Design review, with 5 people, Today 13:00" },
            { kind: "file", icon: "attachment", title: "filters-v3.pdf", time: "Mon", spoken: "File, filters-v3.pdf, Mon" }
        ]
        latelyKnown = true
        foot = "Work · Contacts, and Personal · Contacts. Shown as one."
        footAction = "Separate"
        spokenName = "Lena Fischer, Platform lead, Example Ltd, favourite"
        what = "person"
    }
    function showGroup() {
        empty()
        initials = ""
        name = "Platform team"
        subtitle = "11 people · Work"
        toolbar = [tool("rename", "Rename", "pencil", "words"), tool("delete-group", "Delete the group", "delete", "icon"), tool("more", "More", "more", "icon")]
        actions = [tool("write", "Write to all 11", "mail", "primary"), tool("new-meeting", "New meeting", "calendar", "secondary"),
                   tool("add-people", "Add people…", "plus", "secondary")]
        notices = [
            { id: "group-mail", icon: "info", title: "", actions: [],
              text: "A message to the group goes to each person in it. They see each other's addresses, unless you use Bcc." },
            { id: "no-address", icon: "warning", title: "", text: "Rosa Duarte has no email address, so mail to the group doesn't reach them.",
              actions: [tool("add-address", "Add an address", "", "secondary")] }
        ]
        spokenName = "Group, Platform team, 11 people"
        what = "group"
    }
    function showReadOnly() {
        empty()
        initials = "PN"
        name = "Paul Novak"
        subtitle = "Finance · Example Ltd"
        toolbar = [tool("copy-here", "Copy to my contacts", "plus", "words"), tool("more", "More", "more", "icon")]
        fields = [field("e1", "Email", "paul.novak@example.com", { action: "write", copies: true }), field("p1", "Phone", "+44 20 7946 0166", { copies: true })]
        locked = true
        lockText = "From Example Ltd's directory: only your company can change it."
        spokenName = "Paul Novak, Finance, Example Ltd"
        what = "person"
    }

    function act(id: string) {
        record("act " + id)
        if (id === "edit")
            editRequested()
        else if (id === "groups")
            groupsRequested()
        else if (id === "add-people")
            peopleRequested()
        else if (id === "delete" || id === "delete-group")
            finished()
    }
    function actField(index: int) { record("actField " + index) }
    function copyField(index: int) { record("copyField " + index) }
    function openLately(index: int) { record("openLately " + index) }
    function openMenu(id: string) {
        record("openMenu " + id)
        const line = (command, text, changes) => Object.assign({
            command: command, text: text, keys: "", icon: "", destructive: false, group: "1", available: true
        }, changes)
        menu = [line("find-duplicates", "Find duplicates…"),
                line("contact-lists", "Outlook's contact lists can't be read by other apps.", { group: "2", available: false })]
    }
    function runMenu(command: string) {
        record("runMenu " + command)
        if (command === "find-duplicates")
            twinsRequested()
    }
    function noticeActed(notice: string, id: string) { record("noticeActed " + notice + " " + id) }
    function toggleFavourite() {
        record("toggleFavourite")
        favourite = !favourite
        starText = favourite ? "In Favourites" : "Add to Favourites"
        starTip = favourite ? "Take out of Favourites" : ""
    }
    function separate() { record("separate") }
}
