import QtQml

// A stand-in for the core's `KeyPage` (ARCHITECTURE §9.18) in the QML tests: three accounts, one with a certificate, one with a
// key and one with none, and the steps over the page.
QtObject {
    property var rows: [
        { name: "Work", address: "alex.morgan@example.com", icon: "lock", warning: "", action: "Manage",
          text: "Certificate from Example Ltd, until 4 March 2028" },
        { name: "Personal", address: "alex@example.org", icon: "key", warning: "", action: "Manage",
          text: "Your own key, made on 3 December 2026 · backup saved" },
        { name: "Club", address: "alex@example.net", icon: "minus", warning: "", action: "Set up…",
          text: "No key yet: encrypted mail can't be written or read" }
    ]
    property int askWhen: 0
    property string people: "6 people"
    property int damagedFiles: 0
    property bool canWork: true
    property var inside: outside("")
    property bool signs: false
    property bool offers: true
    property string failure
    property string failureDetails
    property string step
    property int piece: 0
    property int turns: 0
    property string title
    property string message
    property bool busy: false
    property string busyText
    property string problem
    property string passphraseProblem
    property string notice
    property string fileName
    property string fileNote
    property bool needsPassword: false
    property var lines: []
    property bool firstKey: false
    property bool sendAlong: true
    property bool canPublish: false

    property var calls: []
    property var groups: [["7C41", "09AE", "D2F8", "55B3", "E610"], ["2B9D", "84CA", "F137", "60DE", "A952"]]

    function record(call: string) {
        calls = calls.concat([call])
    }

    function line(lineId: string, name: string, text: string, action: string): var {
        return { lineId: lineId, name: name, text: text, action: action, groups: [], spoken: [] }
    }

    // A step as the board has it.
    function show(next: string) {
        piece += 1
        turns += 1
        busy = false
        busyText = problem = passphraseProblem = notice = fileName = fileNote = message = ""
        needsPassword = firstKey = canPublish = false
        lines = []
        if (next === "limits") {
            title = "What it can't do"
        } else if (next === "start") {
            title = "Encryption for Club"
            message = "How do you want to start?"
        } else if (next === "passphrase") {
            title = "Encryption for Club"
        } else if (next === "backup") {
            title = "Save the backup"
            firstKey = true
            message = "Your key is ready. Save it now, on something other than this computer."
            notice = "If this computer breaks and there is no backup, nobody can open your encrypted mail again."
        } else if (next === "file") {
            title = "Bring in a certificate"
            fileName = "alex-morgan.p12"
            fileNote = "Certificate with its key"
            needsPassword = true
            message = "Your company, or the program that made the file, gave you the password."
        } else if (next === "ready") {
            title = "Club can use encryption"
            fileName = "Backup saved as alex-club-key.asc"
            canPublish = true
            message = "Others need your public key to write to you encrypted. It is no secret."
        } else if (next === "manage") {
            title = "Key for Personal"
            lines = [line("made", "Made", "3 December 2026", "Show the key"),
                     line("backup", "Backup", "Saved on 3 December 2026", "Save again…"),
                     line("ends", "Ends", "3 December 2028. my-mail renews it before.", "Change"),
                     line("older", "Older keys", "1, for reading old mail", "Show")]
        } else if (next === "remove") {
            title = "Remove the key for Personal?"
            message = "Without its backup, encrypted mail stays closed, for my-mail too."
            notice = "A backup was saved on 3 December. my-mail can't see whether you still have it."
        } else if (next === "remove-anyway") {
            title = "Remove this key?"
            message = "2 drafts and messages waiting to be sent are encrypted for this key alone. Without it nobody can open them again, "
                + "not even you."
        } else if (next === "blocked") {
            title = "The key can't be removed yet"
            message = "It may also be in a damaged file that my-mail keeps. Delete that file first, then remove the key."
        } else if (next === "damaged") {
            title = damagedFiles > 1 ? "Delete the " + damagedFiles + " damaged files?" : "Delete the damaged file?"
            message = "If a key was only in this file, nobody can bring it back, and mail for it stays closed. Look first whether all "
                + "your keys are here."
        } else if (next === "unlock") {
            title = "Key for Personal"
        }
        step = next
    }

    // The core has counted the messages that need the key (`needed_by_messages`): the question says it from then on.
    function counted(count: int) {
        if (step !== "remove")
            return
        message = count === 0
            ? "my-mail found no message that needs this key, but there may be some that you haven't opened here."
            : "At least " + count + " encrypted messages can be read only with this key. There may be more that you haven't opened here. "
              + "Without it they stay closed, on this computer and everywhere else."
    }

    function outside(problem: string): var {
        return { on: false, ready: true, problem: problem,
                 text: "Off: search finds encrypted messages by sender, date and subject." }
    }
    function found(problem: string): var {
        return { on: true, ready: true, problem: problem,
                 text: "On: it finds them by their words too. Whoever can open your files on this computer could then read them. "
                     + "Only messages you have opened since then are found by their words. Switching it off deletes the kept text at "
                     + "once." }
    }
    function findInside(on: bool) {
        // As the core does: one after the other.
        if (!inside.ready)
            return
        record("findInside " + on)
        inside = on ? found("") : { on: false, ready: false, text: "Deleting the kept text…", problem: "" }
    }

    function open() {
        record("open")
    }
    function leave() {
        record("leave")
    }
    function act(row: int) {
        record("act " + row)
        show(rows[row].action === "Manage" ? "manage" : "limits")
    }
    function setAskWhen(index: int) {
        record("setAskWhen " + index)
        askWhen = index
    }
    function setSignsAll(on: bool) {
        record("setSignsAll " + on)
        signs = on
    }
    function setOffersEncryption(on: bool) {
        record("setOffersEncryption " + on)
        offers = on
    }
    function copyDetails() {
        record("copyDetails")
    }
    function goOn() {
        record("goOn")
        show("start")
    }
    function begin(makes: bool) {
        record("begin " + makes)
        busy = makes
        busyText = makes ? "Making your key…" : ""
    }
    function lookAtPassphrase(passphrase: string) {
        record("lookAtPassphrase")
        passphraseProblem = passphrase === "123456789012"
            ? "A plain run is easy to guess. Use four or five words that don't belong together." : ""
    }
    function passphraseChanges(passphrase: string) {
        if (passphraseProblem.length > 0)
            lookAtPassphrase(passphrase)
    }
    function takePassphrase(passphrase: string, again: string): bool {
        lookAtPassphrase(passphrase)
        record("takePassphrase " + (passphrase === again))
        if (passphraseProblem.length === 0 && passphrase === again)
            piece += 1
        return passphraseProblem.length === 0
    }
    function later() {
        record("later")
        show("ready")
    }
    function chooseFile() {
        record("chooseFile")
    }
    function openFile(password: string) {
        record("openFile")
        piece += 1
        passphraseProblem = password === "right" ? "" : "That isn't the password of this file."
        if (password === "right")
            show("ready")
    }
    function setGoesAlong(on: bool) {
        record("setGoesAlong " + on)
        sendAlong = on
    }
    function finish(publishes: bool) {
        record("finish " + publishes)
        step = ""
    }
    function press(line: string) {
        record("press " + line)
        if (line !== "made")
            return
        const shown = lines.slice()
        const open = shown[0].groups.length > 0
        shown[0] = Object.assign({}, shown[0], {
            groups: open ? [] : groups,
            spoken: open ? [] : ["Line 1 of 2: 7, C, 4, 1.", "Line 2 of 2: 2, B, 9, D."]
        })
        lines = shown
    }
    function askToRemove() {
        record("askToRemove")
        show(damagedFiles > 0 ? "blocked" : "remove")
    }
    function remove() {
        record("remove")
        step = ""
    }
    function showDamaged() {
        record("showDamaged")
    }
    function askToDeleteDamaged() {
        record("askToDeleteDamaged")
        show("damaged")
    }
    function deleteDamaged() {
        record("deleteDamaged")
        piece += 1
        busy = true
        problem = ""
    }
    function saveFirst() {
        record("saveFirst")
        show("backup")
    }
    function unlock(passphrase: string, untilClosed: bool) {
        record("unlock " + untilClosed)
        piece += 1
        problem = passphrase === "right" ? "" : "That isn't the passphrase of this key."
        if (passphrase === "right")
            step = ""
    }
    function close() {
        record("close")
        piece += 1
        turns += 1
        step = ""
    }
}
