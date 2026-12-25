import QtQml
import MyMail

// Stands in for the core's object behind the dialog in which mail, calendars and contacts are saved as files (ARCHITECTURE §9.16, "Saving"). The words are those of
// DESIGN §3.43.
QtObject {
    id: saving

    property string step
    property list<string> accounts: ["Personal", "Work"]
    property int account: 0
    property string firstText: "The beginning"
    property bool firstIsDay: false
    property string lastText: "Today"
    property bool lastIsDay: false
    property int kind: 0
    property string place: "Documents / Mail 2026"
    property string message
    property var notes: []
    property var buttons: []
    property var day: RepliesDay {
        chosen: ({ "first": "2026-12-18", "last": "2026-12-20" })
        onFinished: saving[end + "IsDay"] = true
    }

    // Whether a folder is chosen: without one there is no kind of files to choose.
    property bool hasMail: true

    property var calls: []

    function rows(): var {
        return [["All folders", "9,874", 0, 1, "folder"], ["Inbox", "2,310", 1, 2, "folder"], ["Sent", "4,118", 1, 2, "folder"],
                ["Projects", "3,446", 1, 1, "folder"], ["Hall", "1,204", 2, 0, "folder"]].map(
            ([name, note, indent, value, sign]) => ({ name: name, note: note, indent: indent, value: value, sign: sign, spoken: name + ", " + note }))
            .concat([{ name: "Rowing", note: "", indent: 0, value: 2, sign: "calendar", spoken: "Rowing, Calendar" },
                     { name: "Contacts", note: "", indent: 0, value: 2, sign: "people", spoken: "Contacts" }])
    }

    function show(name: string) {
        const button = MailFiles.button
        message = name === "what" ? "About 2.4 GB. Mail that isn't on this computer is fetched first.\nEach calendar becomes one .ics file, the contacts one .vcf file. How mail is saved comes next." : ""
        notes = [name === "as" ? { sign: "lock", title: "", act: "", actText: "",
                                   text: "These files are readable for everybody who gets them." + (hasMail ? " Encrypted messages stay encrypted." : "") }
                               : { sign: "info", title: "", act: "", actText: "", text: "Drafts that are only on this computer aren't saved." }]
        buttons = [button(name === "as" ? "save" : "continue", name === "as" ? "Save" : "Continue", true), button("close", "Cancel")]
        kind = name === "as" && !hasMail ? -1 : 0
        MailFiles.put("saved", name === "what" ? rows() : [])
        step = name
    }

    function noRoom() {
        notes = [{ sign: "error", title: "", text: "Not enough room: 2.4 GB are needed in Documents, 1.1 GB are free.", act: "choose",
                   actText: "Choose another folder…" }]
        buttons = [Object.assign({}, buttons[0], { enabled: false }), buttons[1]]
    }

    function record(call: string) {
        calls = calls.concat([call])
    }
    function act(id: string) {
        record("act " + id)
        if (id === "continue")
            show("as")
        else if (id === "back")
            show("what")
        else if (id === "close")
            show("")
    }
    function want(row: int) {
        record("want " + row)
    }
    function selectAccount(index: int) {
        record("selectAccount " + index)
        account = index
    }
    function selectKind(index: int) {
        record("selectKind " + index)
        kind = index
    }
    function clearDay(end: string) {
        record("clearDay " + end)
        saving[end + "IsDay"] = false
    }
}
