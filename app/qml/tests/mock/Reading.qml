import QtQml
import QtQml.Models

// A stand-in for the core's `Reading` (ARCHITECTURE §9.5) in the QML tests: the message or the
// conversation shown in the reading pane, one row for each message, newest first. `fill` plays the
// approved boards' states; the people, addresses and words are the boards'. What the views ask for
// is recorded in `calls` and, where the core would answer at once, answered.
ListModel {
    id: model

    property string state: "none"
    property string folderText: "214 messages, 7 unread"
    property string countText
    property string orderText
    property string missingText
    property string subject
    property bool unread: false
    property bool flagged: false
    property bool onlyOnServer: false
    property real zoom: 1.0
    property list<string> allowedSenders: []

    property var calls: []

    // Everything shown as one text, for a screen reader.
    property bool readAloud: false
    property string aloudText
    property point aloudPlace: Qt.point(0, 0)

    signal aloudChanged(int at, int removed, string text)
    signal aloudAnew()
    signal revealRequested(int row)
    signal announcement(string text)

    function record(call: string) {
        calls = calls.concat([call])
    }

    function beginAloud(): string {
        record("beginAloud")
        return aloudText
    }

    function readAt(position: int): point {
        record("readAt " + position)
        return aloudPlace
    }

    function setOpen(row: int, open: bool) {
        record("setOpen " + row + " " + open)
        if (row >= 0 && row < count)
            setProperty(row, "open", open)
    }

    function showMore(row: int) {
        record("showMore " + row)
        if (answersMore)
            setProperty(row, "moreText", "")
    }

    function turnRound() {
        record("turnRound")
    }

    function tryAgain(row: int) {
        record("tryAgain " + row)
    }

    function showPictures(row: int) {
        record("showPictures " + row)
        setProperty(row, "picturesBlocked", false)
    }

    function alwaysShowPictures(row: int) {
        record("alwaysShowPictures " + row)
        setProperty(row, "picturesBlocked", false)
        allowedSenders = allowedSenders.concat([get(row).picturesFrom])
    }

    function blockPictures(index: int) {
        record("blockPictures " + index)
        allowedSenders = allowedSenders.filter((name, at) => at !== index)
    }

    function copyAddress(row: int, person: int) {
        record("copyAddress " + row + " " + person)
    }

    function copyErrorDetails(row: int) {
        record("copyErrorDetails " + row)
    }

    function openAttachment(row: int, attachment: int) {
        record("openAttachment " + row + " " + attachment)
    }

    function saveAttachment(row: int, attachment: int) {
        record("saveAttachment " + row + " " + attachment)
    }

    function saveAllAttachments(row: int) {
        record("saveAllAttachments " + row)
    }

    function tryAttachmentAgain(row: int, attachment: int) {
        record("tryAttachmentAgain " + row + " " + attachment)
    }

    function proposeTime(row: int) {
        record("proposeTime " + row)
    }
    function answerInvitation(row: int, answer: string) {
        record("answerInvitation " + row + " " + answer)
        const words = { "accepted": "You accepted", "tentative": "You said maybe", "declined": "You declined" }
        const invitation = get(row).invitation
        invitation.setProperty(0, "answer", answer)
        invitation.setProperty(0, "answerText", words[answer])
    }

    function removeFromCalendar(row: int) {
        record("removeFromCalendar " + row)
    }

    function openLink(row: int, url: string) {
        record("openLink " + row + " " + url)
    }

    function pointAtLink(url: string) {
        record("pointAtLink " + url)
    }

    // --- The tests' own ------------------------------------------------------------------------------

    property bool answersMore: true

    readonly property string notes: "Hi,\n\nAttached are the notes from Tuesday, with the two open questions: "
        + "whether the list keeps its width when the window shrinks, and where the agenda lives.\n\nAiko"

    // One message; `changes` replaces roles.
    function message(changes: var): var {
        return Object.assign({
            moreText: "", heading: "", open: true, unread: false, sender: "Aiko Kimura", address: "aiko.kimura@example.com", initials: "AK",
            summary: "to you · Today 08:05", time: "08:05", preview: "Hi, attached are the notes from Tuesday",
            spokenName: "Aiko Kimura. Hi, attached are the notes from Tuesday. 08:05.", nameMismatch: false,
            people: [
                { label: "From", who: "Aiko Kimura <aiko.kimura@example.com>", address: "aiko.kimura@example.com" },
                { label: "To", who: "You <you@example.com>", address: "you@example.com" },
                { label: "Cc", who: "Sam Lee <sam.lee@example.org>", address: "sam.lee@example.org" },
                { label: "Date", who: "Tuesday 15 December 2026, 08:05", address: "" }],
            invitation: [], picturesBlocked: false, picturesMissing: "", picturesFrom: "Aiko", attachments: [],
            bodyState: "text", bodyText: notes, quotes: [], links: [], page: "", paper: false,
            errorReason: "", errorDetails: ""
        }, changes)
    }

    function show(title: string, messages: var) {
        clear()
        subject = title
        countText = messages.length > 1 ? messages.length + " messages" : ""
        state = messages.length > 1 ? "conversation" : "message"
        for (const one of messages)
            append(message(one))
        revealRequested(-1)
    }

    function meeting(changes: var): var {
        return Object.assign({
            title: "Q1 planning", when: "Thursday 17 December, 14:00–15:00 · Room 4 and online",
            month: "DEC", day: "17", weekday: "Thu", availability: "free", availabilityText: "You are free then",
            canAnswer: true, answer: "", answerText: "", canPropose: true, cancelled: false,
            canRemove: false
        }, changes)
    }

    function invited(changes: var): var {
        return {
            sender: "Priya Raman", address: "priya.raman@example.com", initials: "PR", picturesFrom: "Priya",
            summary: "to you, Platform team · Today 09:58", bodyText: "", invitation: [meeting(changes)]
        }
    }

    function file(name: string, note: string, status: string, progress: real): var {
        return { name: name, note: note, status: status, progress: progress }
    }

    function fill(kind: string) {
        const review = "Design review notes"
        calls = []
        switch (kind) {
        case "none":
            clear()
            subject = ""
            countText = ""
            state = "none"
            break
        case "several":
            clear()
            subject = ""
            countText = "3 messages selected"
            unread = true
            state = "several"
            break
        case "loading": show(review, [{ bodyState: "loading", bodyText: "" }]); break
        case "offline": show(review, [{ bodyState: "offline", bodyText: "" }]); break
        case "error":
            show(review, [{
                bodyState: "error", bodyText: "",
                errorReason: "Microsoft didn't answer as expected. Trying again usually helps.",
                errorDetails: "GET message body: HTTP 503 (serviceNotAvailable)\n"
                              + "Request ID: 0000aaaa-11bb-cccc-dd22-eeeeee333333\nTime (UTC): 2026-12-15 15:07:05Z"
            }])
            break
        case "gone": show(review, [{ bodyState: "gone", bodyText: "" }]); break
        case "html":
            show("Winter sale", [{
                sender: "Example Shop", address: "news@shop.example.com", initials: "ES",
                summary: "to you · Today 07:30", picturesBlocked: true, picturesFrom: "Shop",
                bodyState: "html", bodyText: "", page: "page-1", paper: true
            }])
            break
        case "attachments":
            show(review, [{ attachments: [
                file("notes-tuesday.pdf", "212 KB", "ready", 0),
                file("site-photos.zip", "Downloading… 4.1 of 12 MB", "downloading", 0.34),
                file("budget-2027.xlsx", "Couldn't download.", "failed", 0),
                file("install.sh", "3 KB · my-mail doesn't open programs", "program", 0)] }])
            break
        case "conversation":
            show("Re: Release checklist for 2.4", [
                { sender: "Jonas Weber", address: "jonas.weber@example.com", initials: "JW", unread: true,
                  summary: "to you, Mara Lindqvist · Today 09:12", time: "09:12", picturesFrom: "Jonas",
                  spokenName: "Unread. Jonas Weber. Sounds good. 09:12.",
                  bodyText: "Sounds good. I moved the migration step before the smoke tests, so the order is now: "
                            + "back-up, migrate, smoke tests, release notes." },
                { open: false, sender: "Mara Lindqvist", address: "mara.lindqvist@example.com", initials: "ML",
                  time: "08:47", preview: "One more thing: the changelog still says 2.3 in the header.",
                  picturesFrom: "Mara",
                  spokenName: "Mara Lindqvist. One more thing: the changelog still says 2.3 in the header. 08:47.",
                  bodyText: "One more thing: the changelog still says 2.3 in the header." },
                { open: false, sender: "You", address: "you@example.com", initials: "YO", time: "Mon",
                  preview: "Here is the checklist for 2.4. Please add what I missed.", picturesFrom: "you",
                  spokenName: "You. Here is the checklist for 2.4. Please add what I missed. Mon.",
                  bodyText: "Here is the checklist for 2.4. Please add what I missed." }])
            break
        case "invitation":
            show("Invitation: Q1 planning", [Object.assign(invited({}), {
                picturesBlocked: true, attachments: [file("agenda-q1.pdf", "212 KB", "ready", 0)],
                bodyText: "Hi all,\n\nLet's settle the Q1 priorities before the break. Please bring your team's top "
                          + "three, with one line on why for each. The agenda is attached.\n\nPriya"
            })])
            break
        case "answered":
            show("Invitation: Q1 planning", [invited({ answer: "accepted", answerText: "You accepted" })])
            break
        case "cancelled":
            show("Invitation: Q1 planning", [invited({ cancelled: true, canRemove: true })])
            break
        case "mismatch":
            show("Your account will be closed", [{
                sender: "support@yourbank.example", address: "alerts@login-check.example", initials: "SU",
                summary: "to you · Today 06:12", nameMismatch: true, picturesFrom: "alerts@login-check.example",
                bodyText: "Please confirm your details today."
            }])
            break
        case "links": {
            const text = "Hello,\n\nThe plan is at https://example.com/plan for all to read.\n\n"
                         + "Can we meet on Monday?\nAt ten?\nOr on Tuesday?\n\nYes: https://example.org/room"
            const quote = text.indexOf("Can we")
            show("Re: The plan", [{
                bodyText: text,
                quotes: [{ start: quote, length: 30, depth: 1 }, { start: quote + 31, length: 14, depth: 2 }],
                links: ["https://example.com/plan", "https://example.org/room"].map(
                    url => ({ start: text.indexOf(url), length: url.length, url: url }))
            }])
            break
        }
        default: show(review, [{}])
        }
    }
}
