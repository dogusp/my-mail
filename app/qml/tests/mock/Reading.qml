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
    property string fileName
    property string fileText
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
    signal keyHelpRequested(string what, string address, string name)

    // An answer that would go readable: it waits for `settleAnswer`.
    signal answerAsked(string words)

    function settleAnswer(goes: bool) {
        record("settleAnswer " + goes)
    }

    function actOnProtection(row: int, part: string, action: string) {
        record("actOnProtection " + row + " \"" + part + "\" " + action)
    }

    function unlockKey(row: int, part: string, passphrase: string, kept: bool) {
        record("unlockKey " + row + " \"" + part + "\" " + passphrase + " " + kept)
    }

    function tryKey(row: int, part: string, choice: int) {
        record("tryKey " + row + " \"" + part + "\" " + choice)
    }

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

    function setDarkened(row: int, on: bool) {
        record("setDarkened " + row + " " + on)
        setProperty(row, "darkened", on)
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

    function accountOf(row: int): string {
        return "7"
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

    function sendAnswerAgain(row: int) {
        record("sendAnswerAgain " + row)
    }

    function removeFromCalendar(row: int) {
        record("removeFromCalendar " + row)
    }

    function takeIntoCalendar(row: int) {
        record("takeIntoCalendar " + row)
    }

    function tryCalendarAgain(row: int) {
        record("tryCalendarAgain " + row)
    }

    function showInCalendar(row: int) {
        record("showInCalendar " + row)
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
            invitationsText: "",
            bodyState: "text", bodyText: notes, quotes: [], links: [], page: "", paper: false, darkened: true,
            errorReason: "", errorDetails: "", picturesNever: false, protection: guarded({})
        }, changes)
    }

    // What is said of a message that is signed or encrypted; `changes` replaces parts.
    function guarded(changes: var): var {
        return Object.assign({ marks: [], title: "", lines: [], foot: "", links: [], otherSender: "", notices: [], frames: [] }, changes)
    }

    function mark(icon: string, text: string, tone: string, spoken: string): var {
        return { icon: icon, text: text, tone: tone, spoken: spoken.length > 0 ? spoken : text }
    }

    function line(icon: string, text: string, tone: string, actions: var): var {
        return { icon: icon, text: text, tone: tone, actions: actions }
    }

    function act(id: string, text: string): var {
        return { action: id, text: text, tip: "" }
    }

    function said(changes: var): var {
        return Object.assign({ icon: "info", tone: "", title: "", text: "", asks: false, busy: false, problem: "",
                               choices: [], chosen: 0, actions: [] }, changes)
    }

    // A message that stays closed behind this notice.
    function closed(changes: var): var {
        return { sender: "Mateo Ruiz", address: "mateo.ruiz@example.org", initials: "MR", picturesFrom: "Mateo",
                 summary: "to you · Today 08:05", bodyState: "closed", bodyText: "",
                 protection: guarded({ marks: [mark("lock", "Encrypted", "", "")], title: "Encrypted",
                                       lines: [line("lock", "Only you and Mateo can read the text and the files.", "", [])],
                                       foot: "OpenPGP", notices: [said(changes)] }) }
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
            canRemove: false, differences: "", doubt: "", doubtText: "", canSendAgain: false,
            stays: "", guest: "", guestText: "", calendarDone: "", calendarFailed: "", timeChanged: "", offer: "",
            show: "", canTryCalendar: false, calendarRefused: false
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
        case "not-told":
            show("Invitation: Q1 planning", [invited({
                answer: "accepted", canSendAgain: true,
                answerText: "You accepted, but Priya wasn't told: the mail couldn't be sent." })])
            break
        case "cancelled":
            show("Invitation: Q1 planning", [invited({ cancelled: true, canRemove: true })])
            break
        case "uncertain":
            show("Changed: Q1 planning", [invited({
                availability: "", availabilityText: "", canAnswer: false, canPropose: false,
                differences: "instead of Thursday 17 December, 13:00–14:00\nRoom 4 instead of Room 2", doubt: "info",
                doubtText: "my-mail can't tell whether this really came from Priya. Your calendar was not changed." })])
            break
        case "another-room":
            show("Changed: Q1 planning", [invited({
                availability: "", availabilityText: "", canAnswer: false, canPropose: false, answer: "accepted",
                differences: "Room 2 instead of Room 4", stays: "You accepted, and that stays", offer: "Update my calendar",
                doubt: "info", doubtText: "my-mail can't tell whether this really came from Priya, so your calendar still has "
                                          + "Room 4." })])
            break
        case "guest":
            show("Declined: Q1 planning", [invited({
                availability: "", availabilityText: "", canAnswer: false, canPropose: false, guest: "declined",
                guestText: "Lena declined: “I'm travelling, please send me the notes.”", offer: "Add to the guest list",
                doubt: "info", doubtText: "my-mail can't tell for certain that this came from Lena, so you add it to the "
                                          + "guest list yourself." })])
            break
        case "not-in-calendar":
            show("Invitation: Q1 planning", [invited({
                answer: "accepted", canTryCalendar: true, calendarRefused: true,
                answerText: "Priya gets your answer, but your calendar didn't take it." })])
            break
        case "not-the-organiser":
            show("Changed: Q1 planning", [invited({
                canAnswer: false, canPropose: false,
                differences: "In your calendar: Thursday 17 December, 13:00–14:00", show: "Show in calendar", doubt: "warning",
                doubtText: "Priya Raman organises this meeting, but this mail came from sam.lee@example.net. Your calendar "
                           + "was not changed. If in doubt, ask Priya." })])
            break
        case "signed":
            show("Contract, final version", [{
                sender: "Priya Raman", address: "priya.raman@example.com", initials: "PR", picturesFrom: "Priya",
                summary: "to you, Lena Fischer · Today 09:41",
                attachments: [file("contract.pdf", "48 KB · encrypted too", "ready", 0)],
                bodyText: "Hi both,\n\nHere is the version we sign on Thursday. Nothing changed but the date in section 4.\n\nPriya",
                protection: guarded({
                    marks: [mark("lock", "Encrypted", "", ""),
                            mark("check", "Signed by Priya Raman", "", "Signed by Priya Raman, in order")],
                    title: "Encrypted, and signed by Priya Raman",
                    lines: [line("lock", "Only you, Lena Fischer and Priya can read the text and the files.", "", []),
                            line("mail", "Who wrote to whom, and when, can still be seen by the mail servers.", "", []),
                            line("check", "It comes from priya.raman@example.com and wasn't changed on the way.", "", []),
                            line("info", "Whether the certificate was withdrawn wasn't looked up, because opening a message asks "
                                 + "nobody.", "", [{ action: "look-up", text: "Look it up",
                                                     tip: "Asks Example Ltd's authority over the internet." }])],
                    foot: "Certificate from Example Ltd, until 4 March 2028 · S/MIME",
                    links: [act("show-key", "Priya's certificate")]
                })
            }])
            break
        case "untrusted":
            show("Minutes", [{
                sender: "Mateo Ortiz", address: "mateo.ortiz@example.com", initials: "MO", picturesFrom: "Mateo",
                bodyText: "The minutes are final.",
                protection: guarded({
                    marks: [mark("key", "Signed, certificate not checked", "", "")],
                    title: "Signed, certificate not checked",
                    lines: [line("info", "Nobody known vouches for this certificate.", "",
                                 [{ action: "trust-company", text: "Trust your company's certificate…", tip: "" }])],
                    foot: "Certificate from Example Ltd, until 4 March 2028 · S/MIME",
                    links: [act("show-key", "Mateo's certificate")]
                })
            }])
            break
        case "somebody-else":
            show("Invoice 2041", [{
                sender: "Priya Raman", address: "priya.raman@example.com", initials: "PR", picturesFrom: "Priya",
                bodyText: "Please pay the attached invoice today.",
                protection: guarded({
                    marks: [mark("warning", "Signed by somebody else", "negative", "")],
                    title: "Signed by somebody else", foot: "OpenPGP",
                    lines: [line("warning", "It says it is from Priya Raman, but the signature belongs to p.raman@example.net.",
                                 "negative", [])],
                    notices: [said({ icon: "warning", tone: "negative", title: "The sender and the signature don't match",
                                     text: "It says it is from Priya Raman, but the signature belongs to p.raman@example.net. "
                                           + "Don't answer, pay or open files before you have asked Priya.",
                                     actions: [act("junk", "Move to Junk"), act("show-key", "Show the certificate")] })]
                })
            }])
            break
        case "changed":
            show("Minutes of the club", [{
                sender: "Nadia Haddad", address: "nadia.haddad@example.org", initials: "NH", picturesFrom: "Nadia",
                protection: guarded({
                    marks: [mark("warning", "Signature doesn't match", "warning", "")],
                    title: "Signature doesn't match", foot: "OpenPGP",
                    lines: [line("warning", "The message was changed after Nadia signed it.", "warning", [])],
                    notices: [said({ icon: "warning", tone: "warning", title: "This is not exactly what was signed",
                                     text: "The message was changed after Nadia signed it. A mailing list that adds a footer "
                                           + "does that, and so does somebody who tampers with it.",
                                     actions: [act("explain", "What does this mean?")] })]
                })
            }])
            break
        case "locked-key":
            show("Dinner on Saturday", [closed({ icon: "lock", title: "Unlock your key to read this", asks: true })])
            break
        case "no-key":
            show("Dinner on Saturday", [closed({
                title: "This message can't be read here",
                text: "It was encrypted for a key that isn't on this computer. If you used encryption on another computer or in "
                      + "another program, bring the key here from its backup.",
                actions: [act("bring-in", "Bring in a key…"), act("ask-again", "Ask Mateo to send it again")]
            })])
            break
        case "which-key":
            show("Dinner on Saturday", [closed({
                icon: "key",
                text: "This message doesn't say which of your keys it is for. Which one should my-mail try?",
                choices: [{ name: "Club · alex@example.net", note: "Made on 3 December 2026", groups: "" },
                          { name: "Club · alex@example.net", note: "Older key, until 1 May 2026", groups: "9A7E 41C0" },
                          { name: "Work · alex@example.com", note: "Made on 3 December 2026", groups: "" }]
            })])
            break
        case "partly":
            show("Two things", [{
                bodyText: "Hi,\n\nthe second one is only for you:",
                protection: guarded({
                    marks: [mark("lock", "Partly encrypted", "", "")], title: "Partly encrypted", foot: "OpenPGP",
                    frames: [{ part: "1", heading: "Encrypted part · not signed", quotes: [],
                               text: "The door code is with Sam.\nSee https://example.com/doors",
                               links: [{ start: 31, length: 25, url: "https://example.com/doors" }],
                               actions: [], notices: [] },
                             { part: "2", heading: "Encrypted part", text: "", quotes: [], links: [],
                               actions: [act("open-part", "Open it")], notices: [] }]
                })
            }])
            break
        case "never-pictures":
            show("Holiday", [{
                picturesNever: true, bodyState: "text",
                protection: guarded({ marks: [mark("lock", "Encrypted", "", "")], title: "Encrypted", foot: "OpenPGP" })
            }])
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
