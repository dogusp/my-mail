import QtQml
import QtQml.Models

// A stand-in for the core's `Messages` list model (ARCHITECTURE §9.3) in the QML tests. Like the
// core's it has a row for every message, reads only the rows near those shown (`showRows`), and
// leaves the others placeholders; it keeps the selected row, opens conversations in place and
// answers the filter, the sort and the tabs. The people and subjects are the approved boards'.
ListModel {
    id: model

    property string title: "Inbox"
    property string account: "Work"
    property string state: "rows"
    property string emptyKind
    property string emptyTitle
    property string emptyNote
    property string emptyAction
    property int currentRow: -1
    property string focus
    property string otherLabel: "Other · 3"
    property string filter: "all"
    property string sort: "date"
    property string peopleText: "From"
    property bool reversed: false
    readonly property string orderText: sort === "date" ? "Newest first" : "A to Z"
    readonly property string reversedText: sort === "date" ? "Oldest first" : "Z to A"
    property bool conversations: true
    property bool canGroup: true
    property string signInText
    property string signInAccount
    property string serversAccount

    property var calls: []
    // How far around the shown rows it reads, and whether reading waits for `answer()`.
    property int margin: 50
    property bool held: false
    property var asked: null

    signal revealRequested(int row)
    signal announcement(string text)

    function record(call: string) {
        calls = calls.concat([call])
    }

    function showRows(first: int, last: int) {
        asked = [first, last]
        if (!held)
            answer()
    }

    function selectRow(row: int) {
        record("selectRow " + row)
        if (row < 0 || row >= count)
            return
        if (currentRow >= 0 && currentRow < count)
            setProperty(currentRow, "selected", false)
        setProperty(row, "selected", true)
        currentRow = row
    }

    // A draft that only this computer has opens at once.
    function clickRow(row: int) {
        selectRow(row)
        if (row >= 0 && row < count && get(row).hereText.length > 0)
            openDraft(row)
    }

    // The rows of the Drafts folder are drafts.
    function openDraft(row: int): bool {
        const draft = row >= 0 && row < count && (title === "Drafts" || get(row).hereText.length > 0)
        if (draft)
            record("openDraft " + row)
        return draft
    }

    function setExpanded(row: int, expanded: bool) {
        record("setExpanded " + row + " " + expanded)
        if (row < 0 || row >= count || get(row).conversationCount < 2 || get(row).expanded === expanded)
            return
        const parent = get(row)
        setProperty(row, "expanded", expanded)
        const inside = parent.conversationCount
        if (expanded) {
            const names = ["Maya Lindqvist", "You", "Tom Becker"]
            const words = ["Attached is the reworked opening. The second half", "Looks good. Could we lead with the results",
                           "Agreed on the order. I added the numbers for Q3"]
            const rows = []
            for (let step = 0; step < inside; ++step)
                rows.push(message({ sender: names[step % 3], preview: words[step % 3], time: "0" + (9 - step % 9) + ":12",
                                    section: parent.section, child: true, unread: step === 0 }))
            insert(row + 1, rows)
            if (currentRow > row)
                currentRow += inside
        } else {
            const within = currentRow > row && currentRow <= row + inside
            remove(row + 1, inside)
            if (within) {
                currentRow = row
                setProperty(row, "selected", true)
            } else if (currentRow > row) {
                currentRow -= inside
            }
        }
    }

    // The last message shown of a long conversation gets the others under it.
    function showMore(row: int) {
        record("showMore " + row)
        const rest = parseInt(get(row).moreText.replace(/[^0-9]/g, ""))
        setProperty(row, "moreText", "")
        const rows = []
        for (let step = 0; step < rest; ++step)
            rows.push(message({ sender: "Sender " + step, preview: "Older", section: get(row).section, child: true }))
        insert(row + 1, rows)
    }

    function conversationRow(row: int): int {
        let at = row
        while (at > 0 && get(at).child)
            --at
        return at
    }

    function setFilter(name: string) {
        record("setFilter " + name)
        filter = name
    }
    function setFocus(tab: string) {
        record("setFocus " + tab)
        focus = tab
    }
    function sortBy(name: string) {
        record("sortBy " + name)
        sort = name
        canGroup = name === "date"
    }
    function setReversed(on: bool) {
        record("setReversed " + on)
        reversed = on
    }
    function setConversations(on: bool) {
        record("setConversations " + on)
        conversations = on
    }
    function runEmptyAction() {
        record("runEmptyAction")
        if (emptyKind === "filter")
            filter = "all"
        else if (emptyKind === "focused")
            focus = "other"
    }

    // --- The stand-in's own ------------------------------------------------------------------

    function message(values: var): var {
        const row = { loaded: true, section: "", sectionStart: false, child: false, unread: false,
                      selected: false, sender: "", initials: "", time: "", subject: "", preview: "",
                      draft: false, conversationCount: 1, expanded: false, importance: false,
                      invitation: false, attachments: false, flagged: false, spokenName: "",
                      checked: false, category: "", categoryColour: "", categoryOthers: 0, dueText: "",
                      overdue: false, moreText: "", hereText: "", locked: false, sealed: false }
        Object.assign(row, values)
        if (row.initials.length === 0)
            row.initials = row.sender.split(" ").map(word => word.charAt(0)).join("").slice(0, 2)
        if (row.spokenName.length === 0)
            row.spokenName = (row.unread ? "Unread. " : "") + row.sender + ". " + row.subject + ". " + row.time + "."
        return row
    }

    // The rows of the approved board.
    function fill() {
        clear()
        currentRow = -1
        append([
            message({ section: "Today", sectionStart: true, sender: "Maya Lindqvist", unread: true, time: "09:12",
                      subject: "Draft of the talk", preview: "Attached is the reworked opening. The second half",
                      conversationCount: 3 }),
            message({ section: "Today", sender: "Tom Becker", unread: true, time: "08:47", flagged: true,
                      attachments: true, subject: "Numbers for Q3", preview: "The sheet is attached, with last year's next to it" }),
            message({ section: "Today", sender: "Priya Raman", time: "08:05", invitation: true,
                      subject: "Planning, Thursday", preview: "When: Thursday 14:00 to 15:00" }),
            message({ section: "Yesterday", sectionStart: true, sender: "Shop", initials: "S", time: "Mon 17:20", importance: true,
                      subject: "Your order is on its way", preview: "It arrives on Wednesday between 9 and 12" }),
            message({ section: "Yesterday", sender: "Sam Lee", time: "Mon 11:02", subject: "Lunch on Friday?",
                      preview: "The place by the canal has tables again" }),
            message({ section: "Last week", sectionStart: true, sender: "Nora Eide", time: "11 Dec", draft: true,
                      subject: "Notes from the review", preview: "Three things came up that we should settle" }),
            message({ section: "Last week", sender: "Jordan Ellis", time: "10 Dec", subject: "Keys for the office",
                      preview: "I left them at the desk downstairs" })
        ])
        state = "rows"
        calls = []
    }

    // `total` rows, none read yet, as the core has them when a big folder opens.
    function grow(total: int) {
        clear()
        currentRow = -1
        const rows = []
        for (let at = 0; at < total; ++at)
            rows.push(message({ loaded: false }))
        append(rows)
        state = "rows"
        calls = []
    }

    // Reads the rows last asked for, with some around them.
    function answer() {
        if (asked === null)
            return
        const first = Math.max(0, asked[0] - margin)
        const last = Math.min(count - 1, asked[1] + margin)
        asked = null
        for (let at = first; at <= last; ++at) {
            if (get(at).loaded)
                continue
            const day = Math.floor(at / 20)
            set(at, message({ section: "Day " + day, sectionStart: at % 20 === 0, sender: "Sender " + at,
                              subject: "Subject " + at, preview: "Preview " + at, time: "09:00",
                              unread: at % 3 === 0, selected: at === currentRow }))
        }
    }

    // New mail at the top.
    function arrive(sender: string) {
        const first = get(0).section
        setProperty(0, "sectionStart", false)
        if (currentRow >= 0)
            currentRow += 1
        insert(0, message({ section: first, sectionStart: true, sender: sender, unread: true, time: "09:30",
                            subject: "Just in", preview: "New mail" }))
    }

    function showEmpty(kind: string) {
        clear()
        currentRow = -1
        state = "empty"
        emptyKind = kind
        emptyTitle = { "inbox": "You're all caught up", "folder": "Nothing in Archive",
                       "filter": "No unread messages", "focused": "Nothing in Focused" }[kind]
        emptyNote = kind === "inbox" ? "New mail shows up here." : ""
        emptyAction = kind === "filter" ? "Show all" : kind === "focused" ? "3 new in Other" : ""
    }

    Component.onCompleted: fill()
}
